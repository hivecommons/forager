//! Background service runtime.

use super::{
    ServiceCommand,
    client::{self, ServiceClient},
    relay,
    socket::{self, ServiceSocket, SocketConfig},
    state_machine::{
        NextCopy, ServiceStateMachine, StartPlan, log_start_refused, log_stop_asked, named_start_refusal, of_relay,
        start_relay_watched, unix_now,
    },
};
use crate::{
    hive::{HiveError, hivectl::HivectlClient},
    protocol::{AuthToken, Command, Event},
    settings::{copy_of, hivectl_path, settings_path, shown_name},
    reason::Reason,
    state::{ForagerState, KnownBadRelease, Mode, StartingRelay},
};
use anyhow::Result;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, Notify, broadcast, mpsc, watch};
use tokio::task::JoinHandle;
use tracing::{debug, error, info, warn};

/// A relay start under way.
#[derive(Clone)]
struct RunningStart {
    relay: String,
    /// Whether it takes longer than usual.
    slow: bool,
    /// Whether it is a named relay, not the joined hive's own.
    named: bool,
    watch: relay::StartWatch,
    /// Closed once the outcome of the start is recorded.
    done: watch::Receiver<()>,
}

impl RunningStart {
    /// The relay this is a copy of. The hive's own is none, whatever its name.
    fn copy_of(&self) -> Option<&str> {
        copy_of(&self.relay).filter(|_| self.named).map(|(relay, _)| relay)
    }

    /// The name of the relay for people.
    fn shown(&self) -> String {
        self.copy_of().map_or_else(|| self.relay.clone(), |_| shown_name(&self.relay))
    }

    /// Whether `cmd` stops the relay that starts. A copy does not come up after
    /// its relay was stopped.
    fn is_stopped_by(&self, cmd: &ServiceCommand) -> bool {
        match cmd {
            ServiceCommand::QuitNamed { name, .. } => {
                let of = self.copy_of();
                *name == self.relay || of.is_some_and(|of| of.eq_ignore_ascii_case(name))
            }
            cmd => stops_all(cmd),
        }
    }
}

/// Whether `cmd` stops every relay.
fn stops_all(cmd: &ServiceCommand) -> bool {
    matches!(
        cmd,
        ServiceCommand::Quit { .. } | ServiceCommand::Exit { .. } | ServiceCommand::StopForShutdown
    )
}

/// The mode and reason code of the joined hive's own relay, under `None`,
/// and of each named relay, under its name.
type Logged = BTreeMap<Option<String>, (Mode, &'static str)>;

fn lending(state: &ForagerState) -> Logged {
    let code = |reason: &Option<Reason>| reason.as_ref().map_or("none", Reason::code);
    // The list's first row repeats the single fields when the hive's own
    // relay runs.
    let own_rows = usize::from(state.hive.is_some() && state.relay.is_some());
    let named = state.relays.iter().skip(own_rows);
    std::iter::once((None, (state.mode, code(&state.reason))))
        .chain(named.map(|row| (Some(row.name.clone()), (row.mode, code(&row.reason)))))
        .collect()
}

/// How long a command waits for the service's startup work: shorter than the
/// 5 s a window waits for an ordinary reply.
const STARTUP_WAIT: Duration = Duration::from_secs(3);

/// The place of a command among the others.
pub(super) struct Turn<'a> {
    /// Its number, by the time it was asked for.
    asked: u64,
    /// Held by one that waited for the startup work, while it is handled.
    _starts: Option<tokio::sync::MutexGuard<'a, ()>>,
}

/// What the service shares with the handlers of its client connections.
pub struct Shared {
    state_machine: Mutex<ServiceStateMachine>,
    /// Observer events, in the order the commands were handled.
    events: broadcast::Sender<Event>,
    /// What the log last said each relay was doing, and why.
    logged: std::sync::Mutex<Logged>,
    /// What stops the service: Ctrl-C's signal, or a newer Forager window
    /// taking the socket over.
    shutdown_tx: broadcast::Sender<()>,
    /// Notified once the service has stopped itself, so the process
    /// running it (`--service` mode) can end.
    stopped: Notify,
    /// Held while hivectl joins a hive, so joins run one at a time without
    /// holding the state lock.
    joining: Mutex<()>,
    /// Held while hivectl starts a relay, so starts run one at a time
    /// without holding the state lock. The service's startup work holds it
    /// first, until it has looked for a relay that is already running.
    starting: Arc<Mutex<()>>,
    /// Closed once the startup work has ended, whichever way.
    startup: watch::Receiver<()>,
    /// The start that holds `starting`. Set and cleared under the state lock.
    running_start: std::sync::Mutex<Option<RunningStart>>,
    /// How many commands were asked for so far: each has the next number.
    asked: AtomicU64,
    /// The number of the last command that stopped every relay. A start with a
    /// lower one was asked for before it and is given up when its turn comes.
    last_stop: AtomicU64,
    /// Held while copies are started, so that one command at a time does that.
    copies: Mutex<()>,
    /// Held while a relay poll has the relay out of the state machine, so
    /// every command (a join's recording step included) waits for it, and
    /// windows that only connect do not.
    polling: Mutex<()>,
    /// Set once the service has begun to end for a quit of Forager.
    leaving: AtomicBool,
}

impl Shared {
    /// The service's current state.
    pub async fn current_state(&self) -> ForagerState {
        self.state_machine.lock().await.current_state().clone()
    }

    /// Handle a command, publishing observer events and returning only the
    /// requester's terminal reply. Hold the lock through publication to keep
    /// observers in command order.
    pub async fn handle(self: &Arc<Self>, cmd: ServiceCommand) -> Event {
        match self.turn_after_startup(&cmd, self.next_number()).await {
            Ok(turn) => self.handle_in_turn(cmd, turn).await,
            Err(refusal) => refusal,
        }
    }

    /// The number of a command that is asked for now.
    pub(super) fn next_number(&self) -> u64 {
        self.asked.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Whether `cmd` has to wait for the startup work, because what it does
    /// depends on the relay that work may find, or on a start that waits for
    /// it too. The rest is handled at once: a start waits by itself, and
    /// nothing holds up the end of the service, whose startup work then stops
    /// what it finds.
    pub(super) fn waits_for_startup(&self, cmd: &ServiceCommand) -> bool {
        let needs_the_relay = matches!(
            cmd,
            ServiceCommand::JoinHive { .. }
                | ServiceCommand::Pause
                | ServiceCommand::Resume
                | ServiceCommand::PauseNamed { .. }
                | ServiceCommand::ResumeNamed { .. }
                | ServiceCommand::SetNoNewTasks { .. }
                | ServiceCommand::SetNoNewTasksNamed { .. }
                | ServiceCommand::Quit { .. }
                | ServiceCommand::QuitNamed { .. }
                | ServiceCommand::KeepContributing
                | ServiceCommand::KeepContributingNamed { .. }
                | ServiceCommand::Exit { finish_first: true, anyway: false }
                | ServiceCommand::AddRelay { .. }
                | ServiceCommand::EditRelay { .. }
                | ServiceCommand::RemoveRelay { .. }
                | ServiceCommand::SetTool { .. }
        );
        needs_the_relay && self.startup.has_changed().is_ok()
    }

    /// Wait for the startup work if `cmd` has to, in the order the commands
    /// came, starts included. Returns the turn, to be held while the command
    /// is handled, or the refusal when the work takes too long or the service
    /// ends. `asked` is the command's number. Dropping this future gives the
    /// command up.
    pub(super) async fn turn_after_startup(
        &self,
        cmd: &ServiceCommand,
        asked: u64,
    ) -> Result<Turn<'_>, Event> {
        if !self.waits_for_startup(cmd) {
            return Ok(Turn { asked, _starts: None });
        }
        let turn = tokio::select! {
            biased;
            () = self.ending() => None,
            turn = tokio::time::timeout(STARTUP_WAIT, self.starting.lock()) => Some(turn),
        };
        match turn {
            Some(Ok(turn)) if !self.leaving.load(Ordering::Relaxed) => {
                Ok(Turn { asked, _starts: Some(turn) })
            }
            Some(Err(_)) if self.waits_for_startup(cmd) => {
                Err(ServiceStateMachine::still_starting_up())
            }
            // The startup work is done and a command that came earlier holds
            // the lock: this one is handled as it is at any other time.
            Some(Err(_)) => Ok(Turn { asked, _starts: None }),
            _ => Err(Event::Error {
                code: "QUITTING".into(),
                text: "Forager is quitting".into(),
            }),
        }
    }

    /// Wait until the service begins to end.
    async fn ending(&self) {
        let mut shutdown = self.shutdown_tx.subscribe();
        let mut events = self.events.subscribe();
        while !self.leaving.load(Ordering::Relaxed) {
            tokio::select! {
                _ = shutdown.recv() => return,
                _ = events.recv() => {}
            }
        }
    }

    /// [`Self::handle`] for a command that has waited for the startup work.
    /// The socket dispatches here without going through [`Self::handle`], so
    /// it is the one path every command takes.
    pub(super) async fn handle_in_turn(
        self: &Arc<Self>,
        cmd: ServiceCommand,
        turn: Turn<'_>,
    ) -> Event {
        let asked = turn.asked;
        // The arrival line. Only the variant name and its number: the payload
        // can hold keys. The number ties this line to the failure line of the
        // same command.
        // State polls are too frequent to log.
        if !matches!(cmd, ServiceCommand::GetState) {
            info!(asked, "command {}", cmd.name());
        }
        if stops_all(&cmd) {
            self.last_stop.fetch_max(asked, Ordering::Relaxed);
            self.state_machine.lock().await.give_up_all_copies();
        }
        let cmd = match cmd {
            ServiceCommand::JoinHive { hub, address, hive } => {
                // It can be another hive than the chosen one, so that one has to
                // be known.
                let mut starts = turn._starts;
                if self.state_machine.lock().await.hives_unread() {
                    if starts.is_none() {
                        starts = Some(self.starting.lock().await);
                    }
                    self.ask_again_for_hives().await;
                }
                let joined = self.join(hub, address, hive).await;
                drop(starts);
                return joined;
            }
            ServiceCommand::Start => {
                let reply = self.start(None, asked).await;
                let own = self.state_machine.lock().await.joined_hive_name();
                self.start_all_copies(&reply, own.into_iter().collect(), true, asked).await;
                return reply;
            }
            ServiceCommand::StartNamed { name } => {
                let reply = self.start(Some(name.clone()), asked).await;
                self.start_all_copies(&reply, vec![name], true, asked).await;
                return reply;
            }
            ServiceCommand::EditRelay { ref name, .. } => {
                let name = name.clone();
                let before = self.state_machine.lock().await.copies(&name);
                let reply = self.handle_now(cmd, Some(asked)).await;
                // Only a higher number brings back a copy that was stopped or
                // took its tasks. One that is missing by itself still waits.
                if self.state_machine.lock().await.copies(&name) > before {
                    self.start_all_copies(&reply, vec![name], false, asked).await;
                } else {
                    self.start_copies(&reply, vec![name], false, asked);
                }
                return reply;
            }
            ServiceCommand::SetToolKey { tool, name, key } => {
                return self.change_tool_key(tool, name, Some(key)).await;
            }
            ServiceCommand::ResumeLending => return self.resume_lending(asked).await,
            ServiceCommand::RemoveToolKey { tool, name } => {
                return self.change_tool_key(tool, name, None).await;
            }
            ServiceCommand::SetToolAddress { tool, address } => {
                let keys = self.state_machine.lock().await.tool_keys();
                let changed = super::state_machine::change_tool_address(keys, tool, address).await;
                return self.finish_tool_key(changed).await;
            }
            ServiceCommand::QuitNamed { ref name, .. } => {
                // Before its start is cancelled, so that it does not come back.
                self.state_machine.lock().await.give_up_copies(name);
                cmd
            }
            other => other,
        };
        let reply = self.handle_now(cmd, Some(asked)).await;
        self.follow_no_new_tasks(&reply, asked).await;
        reply
    }

    /// Handle a command that the state machine answers by itself. `asked` is
    /// the number of the command that was asked for, or `None` for one the
    /// service made up itself, which has no number of its own.
    async fn handle_now(self: &Arc<Self>, cmd: ServiceCommand, asked: Option<u64>) -> Event {
        let (_not_while_polling, mut sm) = loop {
            if let Some(answer) = self.cancel_start(&cmd).await {
                return answer;
            }
            let not_while_polling = self.polling.lock().await;
            let sm = self.state_machine.lock().await;
            // The next start may have had its turn meanwhile.
            if !self.running_start().is_some_and(|start| start.is_stopped_by(&cmd)) {
                break (not_while_polling, sm);
            }
        };
        let name = cmd.name();
        let events = match sm.handle_command(cmd).await {
            Ok(events) => events,
            Err(e) => {
                error!(asked, "Command {name} failed: {e}");
                return Event::Error {
                    code: "command_failed".into(),
                    text: e.to_string(),
                };
            }
        };
        let reply = self.publish(&sm, events);
        if sm.leaving() {
            self.leave();
        }
        reply
    }

    /// Change an API key or an address without the state lock: the desktop may be asking the
    /// contributor to unlock its password store, and other windows keep their
    /// answers meanwhile.
    async fn change_tool_key(
        &self,
        tool: String,
        name: String,
        key: Option<crate::keys::EnteredKey>,
    ) -> Event {
        let (client, keys) = {
            let sm = self.state_machine.lock().await;
            (sm.hive_client(), sm.tool_keys())
        };
        let changed =
            super::state_machine::change_tool_key(client, keys, tool, name, key).await;
        self.finish_tool_key(changed).await
    }

    async fn finish_tool_key(&self, changed: Result<(), crate::keys::KeyError>) -> Event {
        let mut sm = self.state_machine.lock().await;
        let events = sm.finish_tool_key(changed).await;
        self.publish(&sm, events)
    }

    /// The start under way, if there is one.
    fn running_start(&self) -> Option<RunningStart> {
        self.running_start.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set_running_start(&self, start: Option<RunningStart>) {
        *self.running_start.lock().unwrap_or_else(|e| e.into_inner()) = start;
    }

    /// The start that takes longer than usual, if there is one.
    fn slow_start(&self) -> Option<RunningStart> {
        self.running_start().filter(|start| start.slow)
    }

    /// Before a command that stops the relay a start is for: cancel that
    /// start, and wait until its relay is stopped and the outcome recorded, so
    /// the command finds nothing left to stop. A relay that did not stop is
    /// supervised by then, and a command that stops more than that one goes on
    /// with it as with any other. A stop of it alone is answered here.
    async fn cancel_start(&self, cmd: &ServiceCommand) -> Option<Event> {
        let mut start = self.running_start().filter(|start| start.is_stopped_by(cmd))?;
        if !start.watch.cancelled() {
            let ending = matches!(cmd, ServiceCommand::StopForShutdown);
            log_stop_asked(
                start.named.then_some(start.relay.as_str()),
                ending.then_some("its service is ending"),
                "its start is cancelled",
            );
        }
        start.watch.cancel();
        while start.done.changed().await.is_ok() {}
        // A start that left no relay was all there was to stop. The hive's
        // own relay is named here too: `Quit` without a name would stop the
        // other relays as well.
        if matches!(cmd, ServiceCommand::QuitNamed { name, .. } if *name == start.relay) {
            if start.watch.unstopped().is_some() {
                return Some(Event::Error {
                    code: "RELAY_STOP_FAILED".into(),
                    text: format!("The relay {} could not be stopped.", start.shown()),
                });
            }
            let mut sm = self.state_machine.lock().await;
            // The start finished before it saw the cancel: the quit stops
            // the relay as it does any other.
            if sm.supervises_started(&start.relay, start.named) {
                return None;
            }
            // A named quit of the hive's own relay cancelled the start, and
            // nothing else runs: the contributor is no longer lending, and a
            // later service must not ask to resume. A shutdown, which cancels
            // starts as well, keeps `lending_for`.
            if !start.named {
                sm.quit_cancelled_own_start();
            }
            return Some(Event::Reply(sm.current_state().clone()));
        }
        None
    }

    /// Start work. Starting a relay runs hivectl — two capabilities reads, a
    /// container launch, the relay's first status — which outlasts the 5 s a
    /// window waits for an ordinary reply, so it runs without the state
    /// lock, the way joins do: other windows keep their answers, and the
    /// outcome is recorded when hivectl is done. `asked` is the number of the
    /// command that asked for it.
    async fn start(self: &Arc<Self>, named: Option<String>, asked: u64) -> Event {
        // Another start would wait for a download that can take hours.
        if let Some(slow) = self.slow_start() {
            log_start_refused(named.as_deref(), "START_IN_PROGRESS");
            return Event::Error {
                code: "START_IN_PROGRESS".into(),
                text: format!("Forager is still starting the relay {}.", slow.shown()),
            };
        }
        // A window may disappear while hivectl is running. The service must
        // still record the launch and clear the starting marker even if the caller
        // drops its request future.
        let shared = Arc::clone(self);
        match tokio::spawn(async move { shared.start_and_publish(named, asked).await }).await {
            Ok(event) => event,
            Err(e) => Event::Error {
                code: "RELAY_START_FAILED".into(),
                text: e.to_string(),
            },
        }
    }

    /// [`Self::start_copies`] for every copy that does not run.
    async fn start_all_copies(
        self: &Arc<Self>,
        reply: &Event,
        relays: Vec<String>,
        just_started: bool,
        asked: u64,
    ) {
        if matches!(reply, Event::Error { .. }) || self.is_given_up(asked) {
            return;
        }
        let mut sm = self.state_machine.lock().await;
        for relay in &relays {
            sm.want_all_copies(relay);
        }
        drop(sm);
        self.start_copies(reply, relays, just_started, asked);
    }

    /// Start the copies of `relays` that wait for it, one after another, once the
    /// command answered with `reply` was done. Nobody waits for them: a container
    /// can take minutes. The first one of a relay that does not start ends it for
    /// that relay, and the state says why. One that was stopped while it started
    /// does not end it: the others were asked for too.
    ///
    /// How much memory is free is read once, before the first copy: a container
    /// that has just started uses little of what it may use. Each copy takes its
    /// share of that, and so do the relays themselves when they were `just_started`.
    /// `asked` is the number of the command.
    fn start_copies(
        self: &Arc<Self>,
        reply: &Event,
        relays: Vec<String>,
        just_started: bool,
        asked: u64,
    ) {
        if matches!(reply, Event::Error { .. }) {
            return;
        }
        let shared = Arc::clone(self);
        tokio::spawn(async move {
            // A second command starts what the first one has left.
            let _one_at_a_time = shared.copies.lock().await;
            let mut room: Option<Option<u64>> = None;
            for relay in &relays {
                let (mut last, mut short) = (1, None);
                loop {
                    let mut sm = shared.state_machine.lock().await;
                    let next = sm.next_copy(relay, last);
                    let client = sm.hive_client();
                    let fresh = relays.iter().filter(|_| just_started);
                    let taken: u64 = fresh.map(|relay| sm.memory_of(relay)).sum();
                    drop(sm);
                    let Some(NextCopy { name, number, memory, held }) = next else { break };
                    let before = std::mem::replace(&mut last, number);
                    let shown = shown_name(&name);
                    // The window says why a copy is missing; a report from a
                    // contributor carries only the log, so it says so too.
                    if held {
                        info!("relay start of {name}: not started, No new tasks");
                        short = Some(format!("{shown} did not start: No new tasks."));
                        break;
                    }
                    if room.is_none() {
                        let free =
                            tokio::task::spawn_blocking(move || client?.free_memory_gb()).await;
                        room = Some(free.ok().flatten().map(|free| free.saturating_sub(taken)));
                    }
                    if let Some(Some(room)) = &mut room {
                        if *room < memory {
                            info!("relay start of {name}: not started, it may use {memory} GB of memory and there is room for {room} GB");
                            short = Some(format!(
                                "{shown} did not start: it may use {memory} GB of memory, and this computer has room for {room} GB."
                            ));
                            break;
                        }
                        *room -= memory;
                    }
                    match shared.start(Some(name.clone()), asked).await {
                        Event::Error { code, .. } if code == "START_CANCELLED" => {
                            if shared.is_given_up(asked) {
                                break;
                            }
                            // It alone was stopped and waits no more, or
                            // "No new tasks" of its relay holds it back.
                            last = before;
                            if let Some(Some(room)) = &mut room {
                                *room += memory;
                            }
                        }
                        Event::Error { text, .. } => {
                            short = Some(format!("{shown} did not start: {text}"));
                            break;
                        }
                        _ => {
                            // "No new tasks" can come when it is already up.
                            let held = shared.state_machine.lock().await.takes_no_new_tasks(relay);
                            if held {
                                last = before;
                                let stop = ServiceCommand::QuitNamed { name, finish_first: true };
                                shared.handle_now(stop, None).await;
                                shared.state_machine.lock().await.want_copy(relay, number);
                            }
                        }
                    }
                }
                // Without a copy to start there was nothing to be short of.
                if last > 1 {
                    let mut sm = shared.state_machine.lock().await;
                    let events = sm.copies_started(relay, last, short).await;
                    shared.publish(&sm, events);
                }
            }
        });
    }

    /// "No new tasks" holds for the copies of a relay that have not started yet:
    /// end the start of one, and start them once it is taken back. `asked` is
    /// the number of the command that was answered with `reply`.
    async fn follow_no_new_tasks(self: &Arc<Self>, reply: &Event, asked: u64) {
        let sm = self.state_machine.lock().await;
        if let Some(start) = self.running_start().filter(|start| !start.watch.cancelled()) {
            let of = start.copy_of();
            if of.is_some_and(|relay| sm.takes_no_new_tasks(relay)) {
                let why = Some("its relay takes no new tasks");
                log_stop_asked(Some(&start.relay), why, "its start is cancelled");
                start.watch.cancel();
            }
        }
        let freed = sm.freed_copies();
        drop(sm);
        if !freed.is_empty() {
            self.start_copies(reply, freed, false, asked);
        }
    }

    /// Whether every relay was stopped after the command with the number
    /// `asked` was asked for.
    fn is_given_up(&self, asked: u64) -> bool {
        asked < self.last_stop.load(Ordering::Relaxed)
    }

    /// Read the joined hive's address from hivectl, so that a start is held to
    /// the address the relay will use. Outside the state lock, as hivectl can
    /// take a while. A list that cannot be read is the start's to report.
    async fn follow_address(&self) {
        let Some(client) = self.state_machine.lock().await.hive_client() else { return };
        if let Ok(Ok(profiles)) = tokio::task::spawn_blocking(move || client.joined_hives()).await {
            self.state_machine.lock().await.follow_address(&profiles);
        }
    }

    /// [`Self::start`] for one whose turn may still have to come.
    async fn start_and_publish(&self, named: Option<String>, asked: u64) -> Event {
        let _one_at_a_time = self.starting.lock().await;
        self.follow_address().await;
        // Closes when this start has ended, whichever way.
        let (_ended, done) = watch::channel(());
        let (progress, mut slow) = mpsc::unbounded_channel();
        let watch = relay::StartWatch::new(progress);
        let (plan, hive) = {
            let _not_while_polling = self.polling.lock().await;
            let mut sm = self.state_machine.lock().await;
            if self.is_given_up(asked) {
                return Event::Error {
                    code: "START_CANCELLED".into(),
                    text: "The start was cancelled.".into(),
                };
            }
            let plan = match named.as_deref() {
                Some(name) => sm.begin_start_named(name).await,
                None => sm.begin_start().await,
            };
            if let StartPlan::Relay { profile, .. } = &plan {
                self.set_running_start(Some(RunningStart {
                    relay: profile.clone(),
                    slow: false,
                    named: named.is_some(),
                    watch: watch.clone(),
                    done,
                }));
            }
            (plan, sm.joined_hive_name())
        };
        let started = match plan {
            StartPlan::Done(events) => {
                let sm = self.state_machine.lock().await;
                return self.publish(&sm, events);
            }
            StartPlan::Relay {
                client,
                profile,
                reserve,
                role,
                tool,
                model,
                max_new_tasks,
            } => {
                // A named start must not reach another hive's profile.
                let refusal = match (named.as_ref(), hive) {
                    (Some(_), Some(hive)) => {
                        let check = client.clone();
                        let name = profile.clone();
                        tokio::task::spawn_blocking(move || {
                            named_start_refusal(check.as_ref(), &hive, &name)
                        })
                        .await
                        .unwrap_or_else(|e| Some(e.to_string()))
                    }
                    _ => None,
                };
                if let Some(text) = refusal {
                    let _not_while_polling = self.polling.lock().await;
                    let mut sm = self.state_machine.lock().await;
                    let events = sm.abort_start("NOT_A_RELAY", text);
                    self.set_running_start(None);
                    return self.publish(&sm, events);
                }
                let relay = profile.clone();
                let since = unix_now();
                let watched = Some(watch.clone());
                let start = start_relay_watched(
                    client, profile, reserve, role, tool, model, max_new_tasks, watched,
                );
                tokio::pin!(start);
                let started = loop {
                    tokio::select! {
                        started = &mut start => break started,
                        Some((downloading, pull)) = slow.recv() => {
                            let mut sm = self.state_machine.lock().await;
                            let start = self.running_start();
                            self.set_running_start(start.map(|start| RunningStart { slow: true, ..start }));
                            let relay = relay.clone();
                            let events = sm
                                .show_slow_start(StartingRelay { relay, downloading, since, pull })
                                .await;
                            if !events.is_empty() {
                                self.publish(&sm, events);
                            }
                        }
                    }
                };
                (started, relay)
            }
        };
        let (started, relay) = started;
        let _not_while_polling = self.polling.lock().await;
        let mut sm = self.state_machine.lock().await;
        let failed = matches!(started, Ok(Err(_)));
        let of = of_relay(named.as_ref().map(|_| relay.as_str()));
        if started.is_err() {
            info!("relay start{of}: failed, RELAY_START_FAILED");
        }
        let unstopped = watch.unstopped();
        let mut events = if failed && watch.cancelled() && unstopped.is_none() {
            info!("relay stop{of}: done");
            sm.finish_cancelled_start().await
        } else {
            sm.finish_start(started).await
        };
        if let Some(unstopped) = unstopped {
            // The next service stops it, if this one does not.
            sm.leave_running(vec![relay]);
            events.extend(sm.keep_unstopped(unstopped, named.is_some()).await);
        }
        self.set_running_start(None);
        self.publish(&sm, events)
    }

    /// Join a hive. hivectl may take a while, partly over the network, so
    /// it runs without the state lock: other windows keep their answers, and
    /// the state machine re-checks the join when it is recorded.
    async fn join(&self, hub: String, address: Option<String>, hive: String) -> Event {
        let _one_at_a_time = self.joining.lock().await;
        let client = {
            let sm = self.state_machine.lock().await;
            let refusal = sm.join_refusal(&hive);
            if let Some(refusal) = refusal.or_else(|| sm.address_refusal(&hub, address.as_deref(), &hive)) {
                return refusal;
            }
            sm.hive_client()
        };
        let result = match client {
            Some(client) => {
                let hive = hive.clone();
                match tokio::task::spawn_blocking(move || {
                    crate::join::join_hive_at(client.as_ref(), &hub, address.as_deref(), &hive)
                })
                .await
                {
                    Ok(result) => Some(result),
                    Err(e) => {
                        // No hive name in the line: a join that dies this
                        // early never reaches the state, so the Feedback
                        // report would not know the name to take out.
                        warn!("Command JoinHive failed: the join task did not finish: {e}");
                        return Event::Error {
                            code: "command_failed".into(),
                            text: e.to_string(),
                        };
                    }
                }
            }
            None => None,
        };
        // Recording a join may stop the old hive's relay, so it must not
        // run while a poll has the relay out of the state machine.
        let _not_while_polling = self.polling.lock().await;
        let mut sm = self.state_machine.lock().await;
        let events = sm.finish_join(hive, result).await;
        self.publish(&sm, events)
    }

    /// Adopt a relay hivectl already runs for one of the contributor's
    /// profiles, so a relay that outlived a previous service instance — its
    /// detached supervisor kept it taking tasks — is supervised again
    /// instead of consuming quota unsupervised. Runs when the service starts,
    /// and again while hivectl gave no answer about that relay. It only reads
    /// hivectl: nothing is started. The caller holds
    /// `starting`, so a Start that arrives meanwhile sees the adopted relay
    /// instead of starting beside it.
    async fn adopt_orphaned_relay(self: &Arc<Self>) {
        let ((client, reserve, tool), preferred, left, hives_unread) = {
            let mut sm = self.state_machine.lock().await;
            let Some(taken) = sm.begin_adopt() else {
                return;
            };
            // The hive the window shows — the one the restore picked, or
            // one joined while hivectl was read — is the one whose relay
            // the adoption prefers over hivectl's list order.
            (taken, sm.joined_hive_name(), sm.left_running(), sm.hives_unread())
        };
        // A relay the contributor quit is stopped, not adopted.
        if !left.is_empty() {
            let own = preferred.clone();
            let (client, names) = (client.clone(), left.clone());
            let stopping =
                tokio::task::spawn_blocking(move || relay::stop_left_running(client.as_ref(), names));
            let still = stopping.await.unwrap_or_else(|_| left.clone());
            for name in left.iter().filter(|name| !still.contains(name)) {
                let of = of_relay((own.as_ref() != Some(name)).then_some(name));
                info!("relay stop{of}: done by Forager, it was left running when Forager was quit");
            }
            self.state_machine.lock().await.set_left_running(still);
        }
        // Without the hive it is not known which relay to look for, and which AI
        // tool it runs. The next check looks for it.
        let found = if hives_unread {
            Ok(Ok(None))
        } else {
            tokio::task::spawn_blocking(move || {
                relay::adopt_running(client.as_ref(), reserve, preferred.as_deref(), &tool)
            })
            .await
        };
        let _not_while_polling = self.polling.lock().await;
        let mut sm = self.state_machine.lock().await;
        let events = sm.finish_adopt(found).await;
        if !events.is_empty() {
            self.publish(&sm, events);
        }
    }

    /// Supervise the named relays again that ran when an earlier service was
    /// lost. A named relay the contributor started in a terminal is not one of
    /// them, so it is left alone.
    async fn adopt_named_relays(self: &Arc<Self>) {
        let Some((client, reserve, relays)) = self.state_machine.lock().await.begin_adopt_named()
        else {
            return;
        };
        let found =
            tokio::task::spawn_blocking(move || relay::adopt_named(client.as_ref(), reserve, relays))
                .await
                .unwrap_or_default();
        let _not_while_polling = self.polling.lock().await;
        let mut sm = self.state_machine.lock().await;
        let events = sm.finish_adopt_named(found).await;
        self.publish(&sm, events);
    }

    /// Start the relays again that ran until a restart, one after another. The
    /// answer is that of the first one that did not start, if any. `asked` is the
    /// number of the command.
    async fn resume_lending(self: &Arc<Self>, asked: u64) -> Event {
        // The startup work finds out first which of them still run.
        drop(self.starting.lock().await);
        let shared = Arc::clone(self);
        let resumed = tokio::spawn(async move {
            let (names, own) = {
                let mut sm = shared.state_machine.lock().await;
                sm.set_resuming(true);
                (sm.offered(), sm.joined_hive_name())
            };
            let (mut failed, mut started) = (None, Vec::new());
            // The copies of a relay follow it, as after any other start.
            for name in names {
                // One that was started or removed meanwhile is left alone.
                if !shared.state_machine.lock().await.to_resume().contains(&name) {
                    continue;
                }
                let named = (own.as_ref() != Some(&name)).then(|| name.clone());
                let answer = shared.start(named, asked).await;
                if matches!(answer, Event::Error { .. }) {
                    failed.get_or_insert(answer);
                } else {
                    started.push(name);
                }
            }
            let reply = {
                let mut sm = shared.state_machine.lock().await;
                // The end of the service leaves the rest for the next one, which
                // offers them again.
                if !shared.is_given_up(asked) {
                    sm.set_resuming(false);
                }
                Event::Reply(sm.current_state().clone())
            };
            shared.start_all_copies(&reply, started, true, asked).await;
            failed.unwrap_or(reply)
        });
        resumed.await.unwrap_or_else(|e| Event::Error {
            code: "RELAY_START_FAILED".into(),
            text: e.to_string(),
        })
    }

    /// Restore the hive and find its relay, when hivectl did not list the hives
    /// before. The caller holds `starting`.
    async fn ask_again_for_hives(self: &Arc<Self>) {
        if !self.state_machine.lock().await.hives_unread() {
            return;
        }
        self.restore_joined_hive().await;
        if !self.state_machine.lock().await.hives_unread() {
            self.adopt_orphaned_relay().await;
        }
    }

    /// Ask again for the hives, and look again for the relays of a lost service,
    /// when hivectl gave no answer about them. Not beside a start: that would
    /// supervise one relay twice.
    async fn adopt_unanswered_relays(self: &Arc<Self>) {
        let Ok(_not_while_starting) = self.starting.clone().try_lock_owned() else {
            return;
        };
        let (hives_unread, own) = {
            let sm = self.state_machine.lock().await;
            (sm.hives_unread(), sm.own_unanswered())
        };
        if hives_unread {
            self.ask_again_for_hives().await;
        } else if let Some((client, name)) = own {
            let runs = tokio::task::spawn_blocking(move || relay::runs(client.as_ref(), &name)).await;
            match runs {
                Ok(Some(true)) => self.adopt_orphaned_relay().await,
                Ok(Some(false)) => self.state_machine.lock().await.own_has_ended(),
                _ => {}
            }
        }
        self.adopt_named_relays().await;
    }

    /// Send a command's observer events and pick out its terminal reply.
    fn publish(&self, sm: &ServiceStateMachine, events: Vec<Event>) -> Event {
        let mut snapshot = None;
        let mut reply = None;
        for event in events {
            match event {
                // The first error is the requester's reply. The states and
                // notices after it are still published: a command that fails
                // part of the way (a drain or a stop hivectl refused) changes
                // the state too, and observers must see that.
                error @ (Event::Error { .. } | Event::VersionMismatch { .. }) => {
                    reply.get_or_insert(error);
                }
                Event::State(state) => {
                    self.log_changes(&state);
                    if self.events.receiver_count() != 0 {
                        let _ = self.events.send(Event::State(state.clone()));
                    }
                    snapshot = Some(state);
                }
                notice @ (Event::Notice { .. } | Event::Exiting) => {
                    let _ = self.events.send(notice);
                }
                answer @ Event::Reply(_) => {
                    reply.get_or_insert(answer);
                }
            }
        }
        reply
            .unwrap_or_else(|| Event::Reply(snapshot.unwrap_or_else(|| sm.current_state().clone())))
    }

    /// Log each relay whose mode or reason code is not what the log last
    /// said, so it shows when and why lending changed.
    fn log_changes(&self, state: &ForagerState) {
        let now = lending(state);
        let mut logged = self.logged.lock().unwrap_or_else(|e| e.into_inner());
        for (relay, (mode, reason)) in &now {
            if logged.get(relay) == Some(&(*mode, *reason)) {
                continue;
            }
            let of = match relay {
                Some(name) => format!(" of {name}"),
                None => String::new(),
            };
            info!("lending{of}: mode {mode:?}, reason {reason}");
        }
        *logged = now;
    }

    /// Check on the supervised relay and publish what changed.
    /// The status read runs without the state lock, so windows can connect
    /// meanwhile; stopping or handing back a relay afterwards still holds it.
    pub async fn poll_relay(self: &Arc<Self>) {
        let _one_at_a_time = self.polling.lock().await;
        let plan = self.state_machine.lock().await.begin_poll();
        let Some(plan) = plan else {
            return;
        };
        let polled = plan.run().await;
        let mut sm = self.state_machine.lock().await;
        let events = sm.finish_poll(polled).await;
        if !events.is_empty() {
            self.publish(&sm, events);
        }
        if sm.leaving() {
            self.leave();
        }
    }

    /// Record how a check for a newer Forager release went, and publish
    /// what changed.
    pub async fn record_update_check(
        &self,
        checked: Result<Option<String>, crate::hive::HiveError>,
    ) {
        let mut sm = self.state_machine.lock().await;
        let events = sm.record_update_check(checked).await;
        if !events.is_empty() {
            self.publish(&sm, events);
        }
    }

    /// Show that the running Forager version was withdrawn as faulty, and
    /// which version to install instead, or with `None` stop showing it.
    pub async fn set_known_bad(&self, known_bad: Option<KnownBadRelease>) {
        let mut sm = self.state_machine.lock().await;
        let events = sm.set_known_bad(known_bad).await;
        if !events.is_empty() {
            self.publish(&sm, events);
        }
    }

    /// Take a snapshot and subscribe to changes after it, under the same lock.
    pub async fn observe(&self) -> (ForagerState, broadcast::Receiver<Event>) {
        let sm = self.state_machine.lock().await;
        (sm.current_state().clone(), self.events.subscribe())
    }

    /// Read the hives hivectl has profiles for and restore what a previous
    /// run left, so a restarted service does not forget the joined hive.
    /// hivectl may take a while, so the read runs without the state lock,
    /// the way joins do: windows connecting meanwhile see the initial
    /// state, and the restore reaches them as an event.
    async fn restore_joined_hive(&self) {
        let client = self.state_machine.lock().await.hive_client();
        let Some(client) = client else {
            return;
        };
        let joined = tokio::task::spawn_blocking(move || client.joined_hives()).await;
        let joined = joined
            .unwrap_or_else(|e| Err(HiveError::Other(format!("reading the joined hives failed: {e}"))));
        let mut sm = self.state_machine.lock().await;
        let events = sm.finish_restore(joined).await;
        if !events.is_empty() {
            self.publish(&sm, events);
        }
    }

    /// A newer Forager window is taking over: hand the current task back
    /// and stop the relay, as a quit the contributor chose does, so the
    /// relay does not keep running without supervision.
    pub async fn hand_back_for_takeover(self: &Arc<Self>) {
        self.handle(ServiceCommand::StopForShutdown).await;
    }

    /// End the service because the contributor quit Forager. Every window is
    /// told first: one that only lost its connection would start the service
    /// again. Runs beside the command that asked, so its reply is sent.
    fn leave(self: &Arc<Self>) {
        if self.leaving.swap(true, Ordering::Relaxed) {
            return;
        }
        let shared = Arc::clone(self);
        tokio::spawn(async move {
            info!("Forager was quit; ending the service");
            let _ = shared.events.send(Event::Exiting);
            // Each connection ends once it has passed the event on.
            let told = async {
                while shared.events.receiver_count() > 0 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            };
            if tokio::time::timeout(TELL_WINDOWS_WAIT, told).await.is_err() {
                warn!("A window did not take the news that Forager is quitting");
            }
            shared.stop();
        });
    }

    /// Let go of the socket so a newer Forager window can start its own
    /// service: stop accepting clients and remove the socket, the way
    /// Ctrl-C's shutdown does, minus the signal.
    pub fn stop(&self) {
        let _ = self.shutdown_tx.send(());
        self.stopped.notify_one();
    }
}

/// What the service works through. The default joins nothing through
/// hivectl and keeps settings in memory, as tests want.
#[derive(Default)]
pub struct ServiceOptions {
    /// The way to hivectl, for joining hives.
    pub hive: Option<Arc<dyn crate::hive::Hive>>,
    /// Where Forager's settings, consent records among them, are saved.
    pub settings_file: Option<PathBuf>,
}

impl ServiceOptions {
    /// Use the same hivectl path as the window and resolve it when commands run.
    pub fn production() -> Self {
        let keys = Arc::new(crate::keys::ToolKeys::production());
        Self {
            hive: Some(Arc::new(
                HivectlClient::lazy(hivectl_path()).with_tool_keys(keys),
            )),
            settings_file: Some(settings_path()),
        }
    }
}

/// How long an ending service waits until its windows know.
const TELL_WINDOWS_WAIT: Duration = Duration::from_secs(2);

/// How often the service reads the relay's status.
const RELAY_POLL_INTERVAL: Duration = Duration::from_secs(15);

/// How often the service looks for a newer Forager release.
const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// How soon the service looks again after a check that failed.
const UPDATE_CHECK_RETRY: Duration = Duration::from_secs(60 * 60);

/// How long to wait before looking for a newer Forager release and a
/// withdrawn running one again, after the newer-release check (`newer`) and
/// the withdrawn-release check (`withdrawn`) ran. The two use different
/// hosts, so one can answer while the other fails; either failure alone
/// waits an hour, so a network that is down at startup does not leave the
/// contributor uninformed for a day.
fn next_update_check(
    newer: &Result<Option<String>, HiveError>,
    withdrawn: &Result<Option<KnownBadRelease>, HiveError>,
) -> Duration {
    if newer.is_err() || withdrawn.is_err() {
        UPDATE_CHECK_RETRY
    } else {
        UPDATE_CHECK_INTERVAL
    }
}

/// Run `tick` every `period`, from now, until the service shuts down.
fn every<F, Fut>(period: Duration, mut shutdown: broadcast::Receiver<()>, mut tick: F)
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send,
{
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = interval.tick() => tick().await,
            }
        }
    });
}

/// The background service: owns the state and the socket windows connect to.
pub struct ForagerService {
    shared: Arc<Shared>,
    config: SocketConfig,
    shutdown_tx: broadcast::Sender<()>,
    listener: Mutex<Option<JoinHandle<Result<()>>>>,
    /// The startup work — the joined-hive restore, then the relay
    /// adoption — kept as a task so shutdown can wait it out instead of
    /// letting it record state into a service that is already gone.
    startup: Mutex<Option<JoinHandle<()>>>,
}

impl ForagerService {
    /// Start the background service on the default socket, and look for a
    /// newer Forager release and a withdrawn running one now and daily, or
    /// again in an hour after a check that failed.
    pub async fn new() -> Result<Self> {
        let service = Self::start_with(
            SocketConfig::new(AuthToken::new())?,
            ServiceOptions::production(),
        )
        .await?;
        let shared = service.shared.clone();
        let mut shutdown = service.shutdown_tx.subscribe();
        tokio::spawn(async move {
            loop {
                // The shutdown signal ends the task while a check is in
                // flight as well as between checks. Any answer from
                // `recv`, an error included, ends it, as in `every`.
                let checked = tokio::select! {
                    _ = shutdown.recv() => break,
                    checked = super::update_check::check() => checked,
                };
                if let Err(e) = &checked {
                    warn!("Cannot check for a newer Forager release: {}", e);
                }
                let known_bad = super::update_check::check_known_bad().await;
                let wait = next_update_check(&checked, &known_bad);
                shared.record_update_check(checked).await;
                match known_bad {
                    Ok(withdrawn) => shared.set_known_bad(withdrawn).await,
                    Err(e) => warn!("Cannot check for withdrawn Forager releases: {}", e),
                }
                tokio::select! {
                    _ = shutdown.recv() => break,
                    _ = tokio::time::sleep(wait) => {}
                }
            }
        });
        Ok(service)
    }

    /// Start the background service on `config`'s socket. Fails with
    /// [`socket::AlreadyRunning`], leaving the running service's socket and token
    /// alone, when another service owns it.
    pub async fn start(config: SocketConfig) -> Result<Self> {
        Self::start_with(config, ServiceOptions::default()).await
    }

    /// Start the background service on `config`'s socket, working through
    /// `options`.
    pub async fn start_with(config: SocketConfig, options: ServiceOptions) -> Result<Self> {
        let socket = ServiceSocket::new(config.clone()).await?;

        let (shutdown_tx, _) = broadcast::channel::<()>(16);
        let (events, _) = broadcast::channel(256);
        let mut machine =
            ServiceStateMachine::new(config.auth_token().clone(), shutdown_tx.clone());
        if let Some(hive) = options.hive {
            machine = machine.with_hive(hive);
        }
        if let Some(path) = options.settings_file {
            machine = machine.with_settings_file(path);
        }
        let (starting_up, startup) = watch::channel(());
        let shared = Arc::new(Shared {
            state_machine: Mutex::new(machine),
            events,
            logged: Default::default(),
            shutdown_tx: shutdown_tx.clone(),
            stopped: Notify::new(),
            joining: Mutex::new(()),
            starting: Default::default(),
            startup,
            running_start: Default::default(),
            asked: Default::default(),
            last_stop: Default::default(),
            copies: Default::default(),
            polling: Mutex::new(()),
            leaving: AtomicBool::new(false),
        });
        // Taken before the first command can come.
        let first_turn = shared.starting.clone().lock_owned().await;

        let supervised = shared.clone();
        every(RELAY_POLL_INTERVAL, shutdown_tx.subscribe(), move || {
            let shared = supervised.clone();
            async move {
                shared.adopt_unanswered_relays().await;
                shared.poll_relay().await
            }
        });

        // The listener task owns the socket outright: nothing else locks it.
        let listener = tokio::spawn(socket::run_listener(
            socket,
            shared.clone(),
            shutdown_tx.subscribe(),
        ));

        // A restart must not forget the joined hive: read hivectl's profiles
        // and restore the view, so a contributor whose machine rebooted is
        // asked to resume rather than left silently idle. Runs off the state
        // lock; windows connecting meanwhile see the initial state and then
        // the restore as an event.
        // A relay that outlived a previous service instance keeps taking
        // tasks with nobody supervising it; adopt it, so no relay Forager
        // can find runs unsupervised. Adoption follows the restore: while it
        // reads hivectl it marks a relay as starting, which would make the
        // restore stand down and leave the joined hive forgotten.
        let restorer = shared.clone();
        let startup = tokio::spawn(async move {
            restorer.restore_joined_hive().await;
            restorer.adopt_orphaned_relay().await;
            restorer.adopt_named_relays().await;
            // The commands that wait go first, in their order.
            drop(first_turn);
            drop(starting_up);
        });

        info!(
            "Forager service started on {}",
            config.socket_path().display()
        );

        Ok(Self {
            shared,
            config,
            shutdown_tx,
            listener: Mutex::new(Some(listener)),
            startup: Mutex::new(Some(startup)),
        })
    }

    /// Subscribe to the events the service publishes.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.shared.events.subscribe()
    }

    /// Get the auth token for client connections.
    pub fn auth_token(&self) -> &AuthToken {
        self.config.auth_token()
    }

    /// Get the socket path for client connections.
    pub fn socket_path(&self) -> PathBuf {
        self.config.socket_path().clone()
    }

    /// Send a command to the service from inside its own process.
    pub async fn send_command(&self, cmd: ServiceCommand) -> Result<()> {
        match self.shared.handle(cmd).await {
            Event::Error { text, code } => {
                Err(anyhow::anyhow!("{}", client::refusal_string(&text, &code)))
            }
            _ => Ok(()),
        }
    }

    /// Get current state.
    pub async fn get_state(&self) -> ForagerState {
        self.shared.current_state().await
    }

    /// Stop accepting clients, remove the socket and token, and release the
    /// socket for the next service.
    pub async fn shutdown(&self) -> Result<()> {
        self.shutdown_tx.send(()).ok();
        // The startup work runs detached and listens to no shutdown signal;
        // wait for it here, so a restore or an adoption still in flight
        // cannot record state or publish events into a service whose socket
        // is already gone.
        if let Some(startup) = self.startup.lock().await.take() {
            let _ = startup.await;
        }
        if let Some(listener) = self.listener.lock().await.take() {
            listener.await??;
        }
        Ok(())
    }

    /// The path a termination signal takes: stop the relay — hivectl hands
    /// the task it holds back first — then release the socket. A service
    /// killed by a signal without this leaves its relay running
    /// unsupervised, so neither the quota holds nor the isolation stops
    /// the poll enforces keep being enforced. A relay that cannot be
    /// stopped is reported, not fatal: the socket is still released.
    pub async fn shutdown_gracefully(&self) -> Result<()> {
        // A quit of Forager has seen to every relay already, or the startup
        // work stops the one it finds.
        if self.shared.leaving.load(Ordering::Relaxed) {
            return self.shutdown().await;
        }
        if let Err(e) = self
            .send_command(ServiceCommand::StopForShutdown)
            .await
        {
            warn!("Cannot stop the relay before shutting down: {}", e);
        }
        self.shutdown().await
    }

    /// Wait until the service stopped itself: the contributor quit Forager,
    /// or a newer Forager window has taken the socket over. Ctrl-C stops it
    /// from outside instead.
    pub async fn stopped(&self) {
        self.shared.stopped.notified().await;
    }
}

/// Read the running service's state over its socket (window mode).
pub async fn get_service_state() -> Result<ForagerState, String> {
    ServiceClient::connect(&socket::default_dir())
        .await
        .map(|client| client.state().clone())
        .map_err(|e| e.to_string())
}

/// Send a command to the running service over its socket (window mode).
/// Returns the service's state after the command.
pub async fn send_command(cmd: Command) -> Result<ForagerState, String> {
    // The variant name only: the payload can hold keys.
    let name = ServiceCommand::from(cmd.clone()).name();
    client::send_command_in(&socket::default_dir(), cmd)
        .await
        .map_err(|e| {
            warn!("Command {name} sent to the service failed: {e}");
            e.to_string()
        })
}

/// How long to wait for a replaced service to let go of its socket after
/// it answered: it stops its listener and removes its files, which is
/// quick.
const RELEASE_WAIT: Duration = Duration::from_secs(2);

/// How long to wait for a service given its shutdown signal to let go.
const STOP_WAIT: Duration = Duration::from_secs(5);

/// Held while this window starts or replaces the service.
static STARTUP: Mutex<()> = Mutex::const_new(());

/// Replace a service that another build of Forager left running: after an
/// update it would go on without the fixes and commands of this build. A
/// window calls this once, when it starts, and never again: two windows of
/// different builds would replace each other's service without end.
///
/// The service hands its task back and stops its relay first. The next one
/// says that lending is paused, as after a restart.
pub async fn replace_other_build() -> Result<()> {
    let _starting = STARTUP.lock().await;
    let own_build = crate::version::build_id();
    replace_other_build_in(&socket::default_dir(), &settings_path(), own_build).await
}

/// [`replace_other_build`] with its folder, settings file and build given.
pub async fn replace_other_build_in(
    dir: &std::path::Path,
    settings_file: &std::path::Path,
    own_build: Option<&str>,
) -> Result<()> {
    let Some(other) = client::other_build(dir, own_build).await else {
        return Ok(());
    };
    info!("The running service is from another build of Forager");
    match client::retire(dir, &other).await {
        client::HelloOutcome::Older { pid, uid } => {
            let config = SocketConfig::in_dir(dir, AuthToken::new());
            replace_older_service(&config, pid, uid).await?;
        }
        client::HelloOutcome::NotRunning => {}
        client::HelloOutcome::Running => anyhow::bail!("it did not take the request to end"),
        client::HelloOutcome::Unusable(reason) => anyhow::bail!(reason),
    }
    // An older build does not save which relays ran, or gives the hive's own for
    // any of them. One that knows `named_running` has saved both.
    if other.lending_for.is_some() || !other.named.is_empty() {
        let mut settings: crate::settings::Settings =
            serde_json::from_str(&std::fs::read_to_string(settings_file)?)?;
        if settings.named_running.is_empty() {
            for name in other.named {
                let tool = settings.relay_tools.get(&name.to_lowercase()).cloned();
                let tool = tool.unwrap_or_else(|| crate::join::DEFAULT_TOOL.to_string());
                settings.named_running.insert(name, tool);
            }
            settings.lending_for = other.lending_for;
            let text = serde_json::to_string_pretty(&settings)?;
            crate::settings::write_atomically(settings_file, &text)?;
        }
    }
    Ok(())
}

/// Ensure the background service is running (window mode). The calling
/// executable must support starting the service with `--service`.
///
/// A service this window cannot talk to — one from an older Forager — is
/// replaced: it hands its task back and lets go of the socket, and this
/// window starts the current service in its place.
pub async fn ensure_service_running() -> Result<()> {
    let _starting = STARTUP.lock().await;
    let config = SocketConfig::new(AuthToken::new())?;
    let socket_path = config.socket_path();

    // Say Hello rather than just connecting: an older service accepts the
    // connection and then refuses this window, so a bare connect cannot
    // tell a usable service from one that has to be replaced.
    match client::say_hello(&socket::default_dir()).await {
        client::HelloOutcome::Running => {
            // Every check of the setup comes through here.
            debug!("Service already running");
            return Ok(());
        }
        client::HelloOutcome::NotRunning => {}
        client::HelloOutcome::Older { pid, uid } => {
            replace_older_service(&config, pid, uid).await?;
        }
        client::HelloOutcome::Unusable(reason) => {
            return Err(anyhow::anyhow!(
                "The Forager service is running but cannot be used: {reason}"
            ));
        }
    }

    info!("Starting background service");
    let exe = std::env::current_exe()?;
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("--service")
        .stdin(std::process::Stdio::null())
        // Not piped: nothing reads the pipes, and the service would die on its
        // first log line once they close.
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;

    for _ in 0..50 {
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        if tokio::net::UnixStream::connect(socket_path).await.is_ok() {
            info!("Service started successfully");
            return Ok(());
        }
    }

    Err(anyhow::anyhow!("Service failed to start within timeout"))
}

/// Replace the older service the window's Hello found. A service from this
/// build or later retires on its own once a newer window has said Hello —
/// it answered only after handing its task back — so waiting briefly is
/// enough. An older build never lets go by itself: it needs its shutdown
/// signal, which every build takes the way Ctrl-C does.
async fn replace_older_service(
    config: &SocketConfig,
    pid: Option<i32>,
    uid: Option<u32>,
) -> Result<()> {
    info!("Replacing an older Forager service");
    if socket::wait_until_free(config, RELEASE_WAIT).await {
        return Ok(());
    }

    // Only the process the socket itself named, and only this user's: the
    // kernel reported both, and a signal is the one thing that cannot be
    // taken back.
    let Some(pid) = pid else {
        return Err(anyhow::anyhow!(
            "An older Forager service is running and cannot be replaced automatically; \
             stop it (logging out ends it) and start Forager again"
        ));
    };
    if uid != Some(unsafe { libc::getuid() }) {
        return Err(anyhow::anyhow!(
            "An older Forager service is running as another user and cannot be replaced"
        ));
    }
    if unsafe { libc::kill(pid, libc::SIGINT) } != 0 {
        return Err(anyhow::anyhow!(
            "Cannot stop the older Forager service: {}",
            std::io::Error::last_os_error()
        ));
    }
    if socket::wait_until_free(config, STOP_WAIT).await {
        return Ok(());
    }
    Err(anyhow::anyhow!(
        "The older Forager service did not stop; start Forager again"
    ))
}

/// How long a service ended by a signal may take: it stops its relays first,
/// for which hivectl gets up to 60 s, after ending a relay start that is
/// under way, which takes up to 20 s.
const SIGNAL_WAIT: Duration = Duration::from_secs(85);

/// Wait until the service that answered an `Exit` has let go of its socket.
/// False when it still holds it after `STOP_WAIT`.
pub async fn wait_for_service_end() -> bool {
    match SocketConfig::new(AuthToken::new()) {
        Ok(config) => socket::wait_until_free(&config, STOP_WAIT).await,
        Err(_) => false,
    }
}

/// End a service that does not take an `Exit`, because it is older or does
/// not answer, with the signal a logout sends it: it stops its relays, lets
/// go of the socket and ends. Without a service there is nothing to do.
pub async fn end_service() -> Result<()> {
    let config = SocketConfig::new(AuthToken::new())?;
    let Ok(stream) = tokio::net::UnixStream::connect(config.socket_path()).await else {
        return Ok(());
    };
    // The kernel reports both. A process id of 0 is one in another sandbox.
    let Some((pid, uid)) = socket::peer_credentials(&stream).filter(|(pid, _)| *pid > 0) else {
        anyhow::bail!("the background service's process is not known");
    };
    if uid != unsafe { libc::getuid() } {
        anyhow::bail!("the background service runs as another user");
    }
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    if !socket::wait_until_free(&config, SIGNAL_WAIT).await {
        anyhow::bail!("the background service did not end");
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::state::{CheckResult, SetupPrerequisites};
    use tempfile::tempdir;
    use tokio::time::{Duration, timeout};

    /// Wait until the startup work a starting service runs in the background
    /// has finished: the joined-hive restore, then the relay adoption. The
    /// adoption holds the relay start back, so a join or start sent while it
    /// runs is answered "still starting" — which these tests, that send them
    /// right away, must not race with. Waiting for the relay-start lock
    /// alone no longer covers it: the adoption takes that lock only after
    /// the restore has finished, so the lock can look free while the
    /// adoption has yet to run.
    pub(in crate::service) async fn settle_startup_adoption(service: &ForagerService) {
        if let Some(startup) = service.startup.lock().await.take() {
            let _ = timeout(Duration::from_secs(30), startup)
                .await
                .expect("the service's startup work did not finish");
        }
    }

    #[test]
    fn command_conversion() {
        let cmd = Command::Hello {
            version: 1,
            token: "test".into(),
        };
        let svc_cmd: ServiceCommand = cmd.into();
        assert!(matches!(svc_cmd, ServiceCommand::Hello { version: 1, .. }));
    }

    /// A check whose host could not be reached.
    fn failed_check<T>() -> Result<Option<T>, HiveError> {
        Err(HiveError::HttpFailed("error sending request".into()))
    }

    #[test]
    fn a_failed_update_check_is_tried_again_in_an_hour() {
        // A round in which both checks got an answer is repeated daily.
        assert_eq!(
            next_update_check(&Ok(None), &Ok(None)),
            Duration::from_secs(24 * 60 * 60)
        );
        // A newer-release check that failed is tried again much sooner, so
        // a network that is down at startup does not leave the contributor
        // uninformed for a day, and failed checks add up within one run of
        // the service.
        assert_eq!(
            next_update_check(&failed_check(), &Ok(None)),
            Duration::from_secs(60 * 60),
            "a failed update check must be tried again in an hour"
        );
    }

    #[test]
    fn a_failed_withdrawn_release_check_is_tried_again_in_an_hour() {
        // The two checks use different hosts, so the newer-release check
        // can answer while the withdrawn-release check fails. The known-bad
        // list is the only channel that tells a contributor running a
        // faulty version to roll back, so that failure alone must not put
        // the next attempt a day away.
        assert_eq!(
            next_update_check(&Ok(Some("0.2.0".into())), &failed_check()),
            Duration::from_secs(60 * 60),
            "a failed withdrawn-release check must be tried again in an hour"
        );
    }

    async fn start_in(dir: &std::path::Path) -> Result<ForagerService> {
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir, AuthToken::new()),
            ServiceOptions {
                hive: Some(Arc::new(crate::hive::fake::FakeHiveClient::new())),
                ..ServiceOptions::default()
            },
        )
        .await?;
        settle_startup_adoption(&service).await;
        Ok(service)
    }

    fn join(hive: &str) -> Command {
        Command::JoinHive {
            hub: "https://hub.example.com".into(),
            address: None,
            hive: hive.into(),
        }
    }

    /// A hive whose join takes `delay`, as a join over a slow network does.
    struct SlowJoin {
        inner: crate::hive::fake::FakeHiveClient,
        delay: std::time::Duration,
    }

    impl crate::hive::Hive for SlowJoin {
        fn capabilities(&self) -> Result<crate::state::Capabilities, crate::hive::HiveError> {
            self.inner.capabilities()
        }
        fn hubs_hives(
            &self,
            hub: &str,
        ) -> Result<Vec<crate::hive::HiveListing>, crate::hive::HiveError> {
            self.inner.hubs_hives(hub)
        }
        fn check_model(
            &self,
            hive: &str,
            tool: &str,
            model: &str,
            effort: &str,
        ) -> Result<crate::hive::Admission, crate::hive::HiveError> {
            self.inner.check_model(hive, tool, model, effort)
        }
        fn join(
            &self,
            hub: &str,
            hive: &str,
        ) -> Result<crate::state::HiveRef, crate::hive::HiveError> {
            std::thread::sleep(self.delay);
            self.inner.join(hub, hive)
        }
        fn joined_hives(&self) -> Result<Vec<crate::hive::JoinedHive>, crate::hive::HiveError> {
            self.inner.joined_hives()
        }
        fn hive_version(&self, hive: &str) -> Result<Option<String>, crate::hive::HiveError> {
            self.inner.hive_version(hive)
        }
        fn relay_start(
            &self,
            profile: &str,
            reserve: u8,
            role: Option<&str>,
            model: Option<crate::hive::RelayModel<'_>>,
        ) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_start(profile, reserve, role, model)
        }
        fn relay_status(
            &self,
            name: &str,
        ) -> Result<crate::hive::RelayStatus, crate::hive::HiveError> {
            self.inner.relay_status(name)
        }
        fn relay_pause(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_pause(name)
        }
        fn relay_resume(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_resume(name)
        }
        fn relay_drain(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_drain(name)
        }
        fn relay_hand_back(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_hand_back(name)
        }
        fn relay_stop(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_stop(name)
        }
        fn github_sign_in(&self, token: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.github_sign_in(token)
        }
    }

    #[tokio::test]
    async fn a_slow_join_succeeds_and_does_not_block_other_windows() {
        let dir = tempdir().unwrap();
        let hive = SlowJoin {
            inner: crate::hive::fake::FakeHiveClient::new(),
            delay: std::time::Duration::from_secs(6),
        };
        let options = ServiceOptions {
            hive: Some(Arc::new(hive)),
            settings_file: None,
        };
        let service =
            ForagerService::start_with(SocketConfig::in_dir(dir.path(), AuthToken::new()), options)
                .await
                .unwrap();
        settle_startup_adoption(&service).await;

        let path = dir.path().to_path_buf();
        let joining =
            tokio::spawn(async move { client::send_command_in(&path, join("test-hive")).await });

        // While hivectl runs, another window connects and is answered.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let other = timeout(Duration::from_secs(2), ServiceClient::connect(dir.path()))
            .await
            .expect("another window could not connect during a join")
            .unwrap();
        assert!(other.state().hive.is_none());

        // The join takes longer than an ordinary reply may, and still succeeds.
        let reply = joining
            .await
            .unwrap()
            .expect("the slow join was reported as failed");
        assert_eq!(
            reply.hive.map(|h| h.hive_name),
            Some("test-hive".to_string())
        );
        service.shutdown().await.unwrap();
    }

    /// A hive whose relay start path (the capabilities reads before it) takes
    /// `delay`, as launching the relay's container does.
    struct SlowStart {
        inner: crate::hive::fake::FakeHiveClient,
        delay: std::time::Duration,
    }

    impl crate::hive::Hive for SlowStart {
        fn capabilities(&self) -> Result<crate::state::Capabilities, crate::hive::HiveError> {
            std::thread::sleep(self.delay);
            self.inner.capabilities()
        }
        fn hubs_hives(
            &self,
            hub: &str,
        ) -> Result<Vec<crate::hive::HiveListing>, crate::hive::HiveError> {
            self.inner.hubs_hives(hub)
        }
        fn check_model(
            &self,
            hive: &str,
            tool: &str,
            model: &str,
            effort: &str,
        ) -> Result<crate::hive::Admission, crate::hive::HiveError> {
            self.inner.check_model(hive, tool, model, effort)
        }
        fn join(
            &self,
            hub: &str,
            hive: &str,
        ) -> Result<crate::state::HiveRef, crate::hive::HiveError> {
            self.inner.join(hub, hive)
        }
        fn joined_hives(&self) -> Result<Vec<crate::hive::JoinedHive>, crate::hive::HiveError> {
            self.inner.joined_hives()
        }
        fn hive_version(&self, hive: &str) -> Result<Option<String>, crate::hive::HiveError> {
            self.inner.hive_version(hive)
        }
        fn relay_start(
            &self,
            profile: &str,
            reserve: u8,
            role: Option<&str>,
            model: Option<crate::hive::RelayModel<'_>>,
        ) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_start(profile, reserve, role, model)
        }
        fn relay_status(
            &self,
            name: &str,
        ) -> Result<crate::hive::RelayStatus, crate::hive::HiveError> {
            self.inner.relay_status(name)
        }
        fn relay_pause(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_pause(name)
        }
        fn relay_resume(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_resume(name)
        }
        fn relay_drain(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_drain(name)
        }
        fn relay_hand_back(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_hand_back(name)
        }
        fn relay_stop(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_stop(name)
        }
        fn github_sign_in(&self, token: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.github_sign_in(token)
        }
    }

    /// A hive whose relay start answers, the way hivectl does while the
    /// relay's container image is downloaded, that its supervisor is still
    /// starting it: the start that takes longer than usual, and that the
    /// contributor can cancel from its card. Every other answer is the
    /// wrapped fake's.
    struct StillStarting {
        inner: crate::hive::fake::FakeHiveClient,
        /// Once set, hivectl's next answer is that the relay started.
        downloaded: AtomicBool,
    }

    impl StillStarting {
        /// What hivectl prints while the relay's container image downloads:
        /// `still_starting` reads the last line to tell a download from
        /// another slow step.
        const STILL_STARTING: &str =
            "Error: its supervisor is still starting it\nPulling the relay's container image";
    }

    impl crate::hive::Hive for StillStarting {
        fn capabilities(&self) -> Result<crate::state::Capabilities, crate::hive::HiveError> {
            self.inner.capabilities()
        }
        fn hubs_hives(
            &self,
            hub: &str,
        ) -> Result<Vec<crate::hive::HiveListing>, crate::hive::HiveError> {
            self.inner.hubs_hives(hub)
        }
        fn check_model(
            &self,
            hive: &str,
            tool: &str,
            model: &str,
            effort: &str,
        ) -> Result<crate::hive::Admission, crate::hive::HiveError> {
            self.inner.check_model(hive, tool, model, effort)
        }
        fn join(
            &self,
            hub: &str,
            hive: &str,
        ) -> Result<crate::state::HiveRef, crate::hive::HiveError> {
            self.inner.join(hub, hive)
        }
        fn joined_hives(&self) -> Result<Vec<crate::hive::JoinedHive>, crate::hive::HiveError> {
            self.inner.joined_hives()
        }
        fn hive_version(&self, hive: &str) -> Result<Option<String>, crate::hive::HiveError> {
            self.inner.hive_version(hive)
        }
        fn relay_start(
            &self,
            profile: &str,
            reserve: u8,
            role: Option<&str>,
            model: Option<crate::hive::RelayModel<'_>>,
        ) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_start(profile, reserve, role, model)
        }
        fn relay_start_step(
            &self,
            profile: &str,
            reserve_percent: u8,
            role: Option<&str>,
            tool: &str,
            model: Option<crate::hive::RelayModel<'_>>,
            max_new_tasks: Option<u32>,
        ) -> Result<(), crate::hive::HiveError> {
            if self.downloaded.load(Ordering::Relaxed) {
                return self
                    .inner
                    .relay_start_step(profile, reserve_percent, role, tool, model, max_new_tasks);
            }
            // hivectl waits for the relay between its answers; the fake does
            // too, so the start stays slow until the contributor cancels it.
            std::thread::sleep(Duration::from_millis(20));
            Err(crate::hive::HiveError::HivectlFailed {
                command: "relay start".to_string(),
                code: 1,
                stderr: Self::STILL_STARTING.to_string(),
            })
        }
        fn relay_status(
            &self,
            name: &str,
        ) -> Result<crate::hive::RelayStatus, crate::hive::HiveError> {
            self.inner.relay_status(name)
        }
        fn relay_pause(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_pause(name)
        }
        fn relay_resume(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_resume(name)
        }
        fn relay_drain(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_drain(name)
        }
        fn relay_hand_back(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_hand_back(name)
        }
        fn relay_stop(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_stop(name)
        }
        fn github_sign_in(&self, token: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.github_sign_in(token)
        }
    }

    #[tokio::test]
    async fn a_slow_relay_start_succeeds_and_does_not_block_other_windows() {
        let dir = tempdir().unwrap();
        let hive = SlowStart {
            inner: crate::hive::fake::FakeHiveClient::new(),
            delay: std::time::Duration::from_secs(6),
        };
        let options = ServiceOptions {
            hive: Some(Arc::new(hive)),
            settings_file: None,
        };
        let service =
            ForagerService::start_with(SocketConfig::in_dir(dir.path(), AuthToken::new()), options)
                .await
                .unwrap();
        settle_startup_adoption(&service).await;

        // Joined, consenting and set up, so Start runs hivectl for a relay.
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        service
            .shared
            .handle(ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            })
            .await;
        service
            .shared
            .handle(ServiceCommand::GiveConsent {
                statement: crate::join::CONSENT_STATEMENT_NUMBER,
            })
            .await;

        let shared = service.shared.clone();
        let starting = tokio::spawn(async move { shared.handle(ServiceCommand::Start).await });

        // While hivectl runs, another window connects and is answered.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let other = timeout(Duration::from_secs(2), ServiceClient::connect(dir.path()))
            .await
            .expect("another window could not connect during a relay start")
            .unwrap();
        assert!(other.state().hive.is_some());

        // The start takes longer than an ordinary reply may, and still works.
        let reply = starting.await.unwrap();
        assert!(
            matches!(&reply, Event::Reply(state) if state.relay.is_some()),
            "unexpected reply: {reply:?}"
        );
        assert!(service.get_state().await.relay.is_some());
        service.shutdown().await.unwrap();
    }

    /// A service whose hive has joined, consented and started a relay, with
    /// the hive's status reads still quick. Set a delay on the returned
    /// fake to make the next relay poll slow.
    async fn service_with_relay(
        dir: &std::path::Path,
    ) -> (ForagerService, Arc<crate::hive::fake::FakeHiveClient>) {
        let hive = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let options = ServiceOptions {
            hive: Some(hive.clone()),
            settings_file: None,
        };
        let service =
            ForagerService::start_with(SocketConfig::in_dir(dir, AuthToken::new()), options)
                .await
                .unwrap();
        settle_startup_adoption(&service).await;
        client::send_command_in(
            dir,
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        for cmd in [
            ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            },
            ServiceCommand::GiveConsent {
                statement: crate::join::CONSENT_STATEMENT_NUMBER,
            },
            ServiceCommand::Start,
        ] {
            service.shared.handle(cmd).await;
        }
        assert!(service.get_state().await.relay.is_some());
        (service, hive)
    }

    #[tokio::test]
    async fn an_address_changed_with_hivectl_is_asked_about_before_a_start() {
        let dir = tempdir().unwrap();
        let (service, hive) = service_with_relay(dir.path()).await;
        service.shared.handle(ServiceCommand::Quit { finish_first: false }).await;
        let starts = hive.relay_starts().len();

        let mut moved = crate::hive::Hive::joined_hives(hive.as_ref()).unwrap();
        moved[0].hub = "http://hive.home.example:3001/contribute".into();
        hive.set_joined(moved);
        for start in [ServiceCommand::Start, ServiceCommand::StartNamed { name: "second".into() }] {
            let answer = service.shared.handle(start).await;
            assert!(matches!(&answer, Event::Error { code, .. } if code == "HTTP_NOT_ACCEPTED"), "{answer:?}");
        }
        assert_eq!(hive.relay_starts().len(), starts);
        assert!(service.get_state().await.http_unaccepted);
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_slow_relay_poll_does_not_block_other_windows() {
        let dir = tempdir().unwrap();
        let (service, hive) = service_with_relay(dir.path()).await;

        hive.set_delay("relay_status", Duration::from_secs(6));
        let shared = service.shared.clone();
        let polling = tokio::spawn(async move { shared.poll_relay().await });

        // While hivectl runs, another window connects and is answered.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let other = timeout(Duration::from_secs(2), ServiceClient::connect(dir.path()))
            .await
            .expect("another window could not connect during a relay poll")
            .unwrap();
        assert!(other.state().relay.is_some());

        polling.await.unwrap();
        // The poll gave the relay back: commands that use it still work.
        assert!(service.get_state().await.relay.is_some());
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn joining_another_hive_during_a_poll_still_stops_the_old_relay() {
        let dir = tempdir().unwrap();
        let (service, hive) = service_with_relay(dir.path()).await;

        hive.set_delay("relay_status", Duration::from_secs(2));
        let shared = service.shared.clone();
        let polling = tokio::spawn(async move { shared.poll_relay().await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        service
            .shared
            .handle(ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "other-hive".into(),
            })
            .await;
        polling.await.unwrap();

        let state = service.get_state().await;
        assert_eq!(
            state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("other-hive")
        );
        assert!(
            state
                .relay
                .as_ref()
                .is_none_or(|r| r.status == crate::state::RelayStatus::Stopped),
            "the old hive's relay outlived the switch"
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_cancelled_start_request_still_records_the_relay() {
        let dir = tempdir().unwrap();
        let hive = SlowStart {
            inner: crate::hive::fake::FakeHiveClient::new(),
            delay: Duration::from_millis(500),
        };
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(Arc::new(hive)),
                settings_file: None,
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        service
            .shared
            .handle(ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            })
            .await;
        service
            .shared
            .handle(ServiceCommand::GiveConsent {
                statement: crate::join::CONSENT_STATEMENT_NUMBER,
            })
            .await;

        let shared = service.shared.clone();
        let starting = tokio::spawn(async move { shared.handle(ServiceCommand::Start).await });
        timeout(Duration::from_secs(2), async {
            loop {
                let refusal = service
                    .shared
                    .state_machine
                    .lock()
                    .await
                    .join_refusal("test-hive");
                if matches!(refusal, Some(Event::Error { code, .. }) if code == "START_IN_PROGRESS") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("relay start did not begin");
        starting.abort();
        assert!(starting.await.unwrap_err().is_cancelled());
        timeout(Duration::from_secs(3), async {
            while service.get_state().await.relay.is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("cancelled request left the relay start unrecorded");
        assert!(
            service
                .shared
                .state_machine
                .lock()
                .await
                .join_refusal("test-hive")
                .is_none()
        );
        service.shutdown().await.unwrap();
    }

    /// A named quit that cancels the slow start of the hive's own relay is a
    /// stop of it, chosen by the contributor: the lending the restart asked
    /// to resume ends there, and a later service must not ask again.
    #[tokio::test]
    async fn cancelling_a_slow_start_records_that_forager_stopped_lending() {
        let dir = tempdir().unwrap();
        // Forager was lending when its service ended, as after a restart:
        // the next one asks to resume, and the contributor's Start is slow.
        let settings_file = dir.path().join("settings.json");
        std::fs::write(
            &settings_file,
            serde_json::json!({
                "start_at_login": false,
                "quota_reserve_percent": 20,
                "lending_for": "test-hive",
            })
            .to_string(),
        )
        .unwrap();
        let hive = StillStarting {
            inner: crate::hive::fake::FakeHiveClient::new(),
            downloaded: AtomicBool::new(false),
        };
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(Arc::new(hive)),
                settings_file: Some(settings_file.clone()),
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        service
            .shared
            .handle(ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            })
            .await;
        service
            .shared
            .handle(ServiceCommand::GiveConsent {
                statement: crate::join::CONSENT_STATEMENT_NUMBER,
            })
            .await;
        let saved: crate::settings::Settings =
            serde_json::from_str(&std::fs::read_to_string(&settings_file).unwrap()).unwrap();
        assert_eq!(saved.lending_for, Some("test-hive".into()));

        let shared = service.shared.clone();
        let starting = tokio::spawn(async move { shared.handle(ServiceCommand::Start).await });
        timeout(Duration::from_secs(5), async {
            while service.shared.slow_start().is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the relay start did not become slow");

        // Cancel it the way the slow-start card does: a quit of the relay
        // the start was for.
        let reply = service
            .shared
            .handle(ServiceCommand::QuitNamed {
                name: "test-hive".into(),
                finish_first: false,
            })
            .await;
        assert!(
            matches!(reply, Event::Reply(_)),
            "unexpected reply to the cancel: {reply:?}"
        );
        let reply = starting.await.unwrap();
        assert!(
            matches!(&reply, Event::Error { code, .. } if code == "START_CANCELLED"),
            "unexpected reply to the start: {reply:?}"
        );
        let state = service.get_state().await;
        assert_eq!(state.mode, Mode::Idle);
        assert!(state.starting.is_none());

        // Nothing runs and the contributor stopped it: a later service does
        // not ask to resume lending.
        let saved: crate::settings::Settings =
            serde_json::from_str(&std::fs::read_to_string(&settings_file).unwrap()).unwrap();
        assert_eq!(saved.lending_for, None);
        service.shutdown().await.unwrap();
    }

    /// A cancel that arrives after the slow start last looked for one, and
    /// before its outcome is recorded, finds the relay started: the quit has
    /// to stop it.
    #[tokio::test]
    async fn cancelling_a_slow_start_that_has_just_finished_stops_the_relay() {
        let dir = tempdir().unwrap();
        let settings_file = dir.path().join("settings.json");
        let hive = Arc::new(StillStarting {
            inner: crate::hive::fake::FakeHiveClient::new(),
            downloaded: AtomicBool::new(false),
        });
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(hive.clone()),
                settings_file: Some(settings_file.clone()),
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        for cmd in [
            ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            },
            ServiceCommand::GiveConsent {
                statement: crate::join::CONSENT_STATEMENT_NUMBER,
            },
        ] {
            service.shared.handle(cmd).await;
        }

        // The running start holds one more reference to the hive.
        let idle_references = Arc::strong_count(&hive);
        let shared = service.shared.clone();
        let starting = tokio::spawn(async move { shared.handle(ServiceCommand::Start).await });
        timeout(Duration::from_secs(5), async {
            while service.shared.slow_start().is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the relay start did not become slow");

        // Keep the outcome from being recorded, as a poll does, and let
        // hivectl finish the start.
        let poll = service.shared.polling.lock().await;
        hive.downloaded.store(true, Ordering::Relaxed);
        timeout(Duration::from_secs(5), async {
            while Arc::strong_count(&hive) > idle_references {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the relay start did not finish");
        assert!(hive.inner.is_relay_started(), "the relay did not start");

        let shared = service.shared.clone();
        let cancelling = tokio::spawn(async move {
            shared
                .handle(ServiceCommand::QuitNamed {
                    name: "test-hive".into(),
                    finish_first: false,
                })
                .await
        });
        timeout(Duration::from_secs(5), async {
            while !service
                .shared
                .slow_start()
                .is_some_and(|slow| slow.watch.cancelled())
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the start was not cancelled");
        drop(poll);

        starting.await.unwrap();
        let reply = cancelling.await.unwrap();
        assert!(
            matches!(reply, Event::Reply(_)),
            "unexpected reply to the cancel: {reply:?}"
        );
        assert_eq!(
            hive.inner.get_relay_status().status,
            "stopped",
            "the relay still runs"
        );
        assert_eq!(service.get_state().await.mode, Mode::Idle);
        let saved: crate::settings::Settings =
            serde_json::from_str(&std::fs::read_to_string(&settings_file).unwrap()).unwrap();
        assert_eq!(saved.lending_for, None);
        service.shutdown().await.unwrap();
    }

    fn passed_checks() -> SetupPrerequisites {
        SetupPrerequisites {
            container_runtime: CheckResult::Ok,
            hivectl: CheckResult::Ok,
            github_signin: CheckResult::Ok,
            claude_signin: CheckResult::Ok,
        }
    }

    #[tokio::test]
    async fn a_restarted_service_adopts_the_relay_that_outlived_it() {
        let dir = tempdir().unwrap();
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let options = ServiceOptions {
            hive: Some(fake.clone()),
            settings_file: None,
        };
        let service =
            ForagerService::start_with(SocketConfig::in_dir(dir.path(), AuthToken::new()), options)
                .await
                .unwrap();
        settle_startup_adoption(&service).await;
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        for cmd in [
            ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            },
            ServiceCommand::GiveConsent {
                statement: crate::join::CONSENT_STATEMENT_NUMBER,
            },
            ServiceCommand::Start,
        ] {
            service.shared.handle(cmd).await;
        }
        assert!(service.get_state().await.relay.is_some());
        service.shutdown().await.unwrap();

        // The service is gone; the relay it started keeps running under
        // hivectl's detached supervisor, taking tasks with nobody
        // supervising it.
        assert!(fake.is_relay_started());
        assert_eq!(
            crate::hive::Hive::relay_status(fake.as_ref(), "test-hive")
                .unwrap()
                .status,
            "ready"
        );

        // A new service instance adopts it instead of showing an empty
        // state, and starts no second relay beside it.
        let dir = tempdir().unwrap();
        let options = ServiceOptions {
            hive: Some(fake.clone()),
            settings_file: None,
        };
        let restarted =
            ForagerService::start_with(SocketConfig::in_dir(dir.path(), AuthToken::new()), options)
                .await
                .unwrap();
        settle_startup_adoption(&restarted).await;
        timeout(Duration::from_secs(5), async {
            while restarted.get_state().await.relay.is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the running relay was not adopted");
        let state = restarted.get_state().await;
        assert_eq!(
            state.relay.as_ref().map(|r| r.isolation.as_str()),
            Some("podman")
        );
        assert_eq!(fake.relay_start_calls(), 1, "a second relay was started");
        restarted.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn window_setup_allows_start_to_reach_the_relay() {
        use crate::hive::fake::FakeHiveClient;

        let dir = tempdir().unwrap();
        let hive = Arc::new(FakeHiveClient::new());
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(hive.clone()),
                settings_file: None,
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;

        client::send_command_in(dir.path(), join("test-hive"))
            .await
            .unwrap();
        let ready = Command::UpdateSetup {
            checks: passed_checks(),
        };
        let state = client::send_command_in(dir.path(), ready.clone())
            .await
            .unwrap();
        assert_eq!(state.setup.prerequisites, passed_checks());

        let error = client::send_command_in(dir.path(), Command::Start { relay: None })
            .await
            .unwrap_err();
        assert!(error.to_string().contains("CONSENT_NEEDED"));
        assert!(!hive.is_relay_started());

        client::send_command_in(
            dir.path(),
            Command::GiveConsent {
                statement: crate::join::CONSENT_STATEMENT_NUMBER,
            },
        )
        .await
        .unwrap();
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: SetupPrerequisites {
                    claude_signin: CheckResult::Missing {
                        fix: "Sign in again.".into(),
                    },
                    ..passed_checks()
                },
            },
        )
        .await
        .unwrap();

        let error = client::send_command_in(dir.path(), Command::Start { relay: None })
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Claude Code sign-in: Sign in again. (SETUP_INCOMPLETE)"
        );
        assert!(!hive.is_relay_started());

        let state = client::send_command_in(dir.path(), ready).await.unwrap();
        assert_eq!(state.setup.consent, CheckResult::Ok);
        let started = client::send_command_in(dir.path(), Command::Start { relay: None })
            .await
            .unwrap();
        assert!(started.relay.is_some());
        assert!(hive.is_relay_started());
        service.shutdown().await.unwrap();
    }

    /// The Start a window sends takes the service's own start path, not
    /// the state machine's: the model and effort a window saved with
    /// `SetModel` reach the relay's launch that way too.
    #[tokio::test]
    async fn a_start_from_a_window_gives_the_relay_the_saved_model_and_effort() {
        use crate::hive::fake::FakeHiveClient;

        let dir = tempdir().unwrap();
        let hive = Arc::new(FakeHiveClient::new());
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(hive.clone()),
                settings_file: None,
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;
        for command in [
            join("test-hive"),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
            Command::GiveConsent {
                statement: crate::join::CONSENT_STATEMENT_NUMBER,
            },
            Command::SetModel {
                hive: "test-hive".into(),
                model: "claude-opus-5-5".into(),
                effort: "high".into(),
            },
            Command::Start { relay: None },
        ] {
            client::send_command_in(dir.path(), command).await.unwrap();
        }
        assert_eq!(
            hive.relay_start_models(),
            [Some(("claude-opus-5-5".to_string(), "high".to_string()))]
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_signal_shutdown_stops_the_relay_and_releases_the_socket() {
        use crate::hive::fake::FakeHiveClient;

        let dir = tempdir().unwrap();
        let hive = Arc::new(FakeHiveClient::new());
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(hive.clone()),
                settings_file: None,
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;

        client::send_command_in(dir.path(), join("test-hive"))
            .await
            .unwrap();
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        client::send_command_in(
            dir.path(),
            Command::GiveConsent {
                statement: crate::join::CONSENT_STATEMENT_NUMBER,
            },
        )
        .await
        .unwrap();
        client::send_command_in(dir.path(), Command::Start { relay: None })
            .await
            .unwrap();
        assert!(hive.is_relay_started());

        // A termination signal (SIGINT or SIGTERM) must not kill the
        // service with the relay still running: the relay is stopped —
        // hivectl hands the task it holds back first — before the socket
        // is released.
        service.shutdown_gracefully().await.unwrap();

        assert_eq!(hive.get_relay_status().status, "stopped");
        assert!(!dir.path().join("socket").exists());
    }

    #[tokio::test]
    async fn an_accept_error_leaves_the_listener_serving() {
        let dir = tempdir().unwrap();
        let config = SocketConfig::in_dir(dir.path(), AuthToken::new());
        let socket = ServiceSocket::new(config.clone()).await.unwrap();
        let (shutdown_tx, _) = broadcast::channel::<()>(16);
        let (events, _) = broadcast::channel(256);
        let shared = Arc::new(Shared {
            state_machine: Mutex::new(ServiceStateMachine::new(
                config.auth_token().clone(),
                shutdown_tx.clone(),
            )),
            events,
            logged: Default::default(),
            shutdown_tx: shutdown_tx.clone(),
            stopped: Notify::new(),
            joining: Mutex::new(()),
            starting: Default::default(),
            startup: watch::channel(()).1,
            running_start: Default::default(),
            asked: Default::default(),
            last_stop: Default::default(),
            copies: Default::default(),
            polling: Mutex::new(()),
            leaving: AtomicBool::new(false),
        });

        // The first accept fails the way a passing EMFILE or
        // ECONNABORTED does; every later one goes to the real socket. A
        // listener that returned on that first error left the service
        // running but unreachable, so the client below met nobody.
        let accepting = Arc::new(socket);
        let mut failing = true;
        let listener = tokio::spawn(socket::accept_clients(
            config.clone(),
            shared,
            shutdown_tx.subscribe(),
            move || {
                let fail = failing;
                failing = false;
                let socket = accepting.clone();
                async move {
                    if fail {
                        Err(std::io::Error::new(
                            std::io::ErrorKind::ConnectionAborted,
                            "simulated aborted connection",
                        ))
                    } else {
                        socket.accept().await
                    }
                }
            },
        ));

        // The client after the error is still served: Hello is answered.
        ServiceClient::connect(dir.path()).await.unwrap();

        shutdown_tx.send(()).unwrap();
        timeout(Duration::from_secs(2), listener)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(!dir.path().join("socket").exists());
    }

    /// A run of accept failures says one line, not one a retry: the log is
    /// what a contributor's report carries, and a persistent failure — out
    /// of file descriptors, say — would otherwise crowd it with the noise
    /// of its own symptom at ten lines a second. The run's count is said
    /// once, when an accept works again.
    #[tokio::test]
    async fn a_run_of_accept_failures_logs_one_line_then_the_count() {
        crate::captured_log::start();
        let dir = tempdir().unwrap();
        let config = SocketConfig::in_dir(dir.path(), AuthToken::new());
        let socket = ServiceSocket::new(config.clone()).await.unwrap();
        let (shutdown_tx, _) = broadcast::channel::<()>(16);
        let (events, _) = broadcast::channel(256);
        let shared = Arc::new(Shared {
            state_machine: Mutex::new(ServiceStateMachine::new(
                config.auth_token().clone(),
                shutdown_tx.clone(),
            )),
            events,
            logged: Default::default(),
            shutdown_tx: shutdown_tx.clone(),
            stopped: Notify::new(),
            joining: Mutex::new(()),
            starting: Default::default(),
            startup: watch::channel(()).1,
            running_start: Default::default(),
            asked: Default::default(),
            last_stop: Default::default(),
            copies: Default::default(),
            polling: Mutex::new(()),
            leaving: AtomicBool::new(false),
        });

        // Three accepts fail the way a passing EMFILE or ECONNABORTED
        // does; every later one goes to the real socket. The first failure
        // says the line, the two after it are held quiet, and the accept
        // that works ends the run by saying their count.
        let failures = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = failures.clone();
        let accepting = Arc::new(socket);
        let listener = tokio::spawn(socket::accept_clients(
            config.clone(),
            shared,
            shutdown_tx.subscribe(),
            move || {
                let fail = counted.fetch_add(1, Ordering::SeqCst) < 3;
                let socket = accepting.clone();
                async move {
                    if fail {
                        Err(std::io::Error::new(
                            std::io::ErrorKind::ConnectionAborted,
                            "simulated aborted connection",
                        ))
                    } else {
                        socket.accept().await
                    }
                }
            },
        ));

        // Wait for the run of failures before the client ends it, so the
        // shutdown below cannot cut the run short.
        while failures.load(Ordering::SeqCst) < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        // The client's accept ends the run of failures: Hello is answered.
        ServiceClient::connect(dir.path()).await.unwrap();

        shutdown_tx.send(()).unwrap();
        timeout(Duration::from_secs(2), listener)
            .await
            .unwrap()
            .unwrap()
            .unwrap();

        let lines = crate::captured_log::take(&["Socket accept"]);
        assert_eq!(
            lines,
            [
                "ERROR Socket accept error: simulated aborted connection",
                "INFO Socket accepts work again; 2 failures were held quiet",
            ],
            "one line for the run, one for its count"
        );
    }

    #[tokio::test]
    async fn window_command_changes_the_running_service() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();

        // Sent the way the window's commands send it.
        let reply = client::send_command_in(dir.path(), join("bees"))
            .await
            .unwrap();

        assert_eq!(
            reply.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("bees")
        );
        let state = service.get_state().await;
        assert_eq!(
            state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("bees")
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn reopened_window_sees_the_current_state() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();

        let first = ServiceClient::connect(dir.path()).await.unwrap();
        first.send(join("bees")).await.unwrap();

        let reopened = ServiceClient::connect(dir.path()).await.unwrap();
        assert_eq!(
            reopened.state().hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("bees")
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn changes_reach_every_connected_window() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();

        let mut watcher = ServiceClient::connect(dir.path()).await.unwrap();
        let sender = ServiceClient::connect(dir.path()).await.unwrap();
        sender.send(join("bees")).await.unwrap();

        let event = timeout(Duration::from_secs(5), watcher.next_event())
            .await
            .expect("no event reached the other window")
            .unwrap();
        match event {
            Some(Event::State(state)) => {
                assert_eq!(state.hive.map(|h| h.hive_name), Some("bees".to_string()))
            }
            other => panic!("expected a state event, got {other:?}"),
        }
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn second_service_leaves_the_first_alone() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();
        let client = ServiceClient::connect(dir.path()).await.unwrap();

        let second = start_in(dir.path()).await;
        let err = second.err().expect("a second service started");
        assert!(
            err.is::<socket::AlreadyRunning>(),
            "unexpected error: {err}"
        );

        // The first service's token and socket are untouched.
        let token = tokio::fs::read_to_string(dir.path().join("token"))
            .await
            .unwrap();
        assert_eq!(token, service.auth_token().to_string());
        let reply = client.send(join("bees")).await.unwrap();
        assert!(reply.hive.is_some());
        let fresh = ServiceClient::connect(dir.path()).await.unwrap();
        assert!(fresh.state().hive.is_some());
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn service_can_start_again_after_shutdown() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();
        service.shutdown().await.unwrap();
        assert!(!dir.path().join("socket").exists());
        assert!(!dir.path().join("token").exists());

        let again = start_in(dir.path()).await.unwrap();
        ServiceClient::connect(dir.path()).await.unwrap();
        again.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_restarted_service_restores_the_joined_hive_and_asks_to_resume() {
        let dir = tempdir().unwrap();
        let settings = dir.path().join("settings.json");
        let hive = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let options = || ServiceOptions {
            hive: Some(hive.clone()),
            settings_file: Some(settings.clone()),
        };

        // The run before the restart: joined, consented and started, the
        // consent saved to the settings file, the profile kept by hivectl.
        {
            let service = ForagerService::start_with(
                SocketConfig::in_dir(dir.path(), AuthToken::new()),
                options(),
            )
            .await
            .unwrap();
            settle_startup_adoption(&service).await;
            client::send_command_in(
                dir.path(),
                Command::UpdateSetup {
                    checks: passed_checks(),
                },
            )
            .await
            .unwrap();
            service
                .shared
                .handle(ServiceCommand::JoinHive {
                    hub: "https://hub.example.com".into(),
                    address: None,
                    hive: "test-hive".into(),
                })
                .await;
            service
                .shared
                .handle(ServiceCommand::GiveConsent {
                    statement: crate::join::CONSENT_STATEMENT_NUMBER,
                })
                .await;
            service.shared.handle(ServiceCommand::Start).await;
            assert!(settings.exists());
            // As at a logout: the relay is stopped, and nobody asked for it.
            service.shutdown_gracefully().await.unwrap();
        }

        // The service starts again: the hive it worked for comes back, and
        // it says lending is paused instead of reporting a healthy Idle.
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            options(),
        )
        .await
        .unwrap();
        let state = timeout(Duration::from_secs(5), async {
            loop {
                let state = service.get_state().await;
                if state.hive.is_some() {
                    return state;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the restarted service forgot its joined hive");
        assert_eq!(
            state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("test-hive")
        );
        assert_eq!(state.setup.consent, CheckResult::Ok);
        assert_eq!(state.mode, crate::state::Mode::NeedsAttention);
        assert_eq!(
            state.reason,
            Some(crate::reason::Reason::lending_paused_after_restart())
        );

        // One action resumes: Start needs no join and no new consent.
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        let started = client::send_command_in(dir.path(), Command::Start { relay: None })
            .await
            .unwrap();
        assert!(started.relay.is_some());
        // The relay is up and waiting for work: no longer paused after the
        // restart, and Idle until a task arrives.
        let state = service.get_state().await;
        assert_eq!(state.mode, crate::state::Mode::Idle);
        assert_ne!(
            state.reason,
            Some(crate::reason::Reason::lending_paused_after_restart())
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn window_without_a_service_gets_an_error() {
        let dir = tempdir().unwrap();
        assert!(ServiceClient::connect(dir.path()).await.is_err());
    }

    #[tokio::test]
    async fn observers_see_the_state_a_failed_command_leaves() {
        use crate::hive::fake::FakeHiveClient;
        let dir = tempdir().unwrap();
        let fake = Arc::new(FakeHiveClient::new());
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(fake.clone()),
                settings_file: None,
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        service
            .shared
            .handle(ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            })
            .await;
        service
            .shared
            .handle(ServiceCommand::GiveConsent {
                statement: crate::join::CONSENT_STATEMENT_NUMBER,
            })
            .await;
        service.shared.handle(ServiceCommand::Start).await;
        fake.set_fail(
            "relay_drain",
            crate::hive::HiveError::Other("hivectl refused".into()),
        );

        let mut events = service.subscribe();
        let reply = service
            .shared
            .handle(ServiceCommand::SetNoNewTasks { enabled: true })
            .await;
        assert!(
            matches!(&reply, Event::Error { code, .. } if code == "RELAY_DRAIN_FAILED"),
            "{reply:?}"
        );
        let mut last = None;
        while let Ok(event) = events.try_recv() {
            if let Event::State(state) = event {
                last = Some(state.mode);
            }
        }
        assert_eq!(last, Some(crate::state::Mode::NeedsAttention));
        assert_eq!(
            service.get_state().await.mode,
            crate::state::Mode::NeedsAttention
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_newer_window_hello_hands_back_and_retires_the_service() {
        use crate::protocol::{CommandExt, EventExt, PROTOCOL_VERSION};
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let dir = tempdir().unwrap();
        let (service, _hive) = service_with_relay(dir.path()).await;

        // A newer window says Hello, the way its startup check does.
        let stream = tokio::net::UnixStream::connect(service.socket_path())
            .await
            .unwrap();
        let (rd, mut wr) = stream.into_split();
        let hello = Command::Hello {
            version: PROTOCOL_VERSION + 1,
            token: service.auth_token().to_string(),
        };
        wr.write_all(hello.to_line().unwrap().as_bytes())
            .await
            .unwrap();
        let line = timeout(Duration::from_secs(5), BufReader::new(rd).lines().next_line())
            .await
            .expect("the service did not answer the newer window")
            .unwrap()
            .unwrap();
        assert!(matches!(
            Event::from_line(&line).unwrap(),
            Event::VersionMismatch { .. }
        ));

        // The task was handed back before the answer...
        let state = service.get_state().await;
        assert_eq!(state.mode, crate::state::Mode::Idle);
        assert!(
            state
                .relay
                .as_ref()
                .is_none_or(|r| r.status == crate::state::RelayStatus::Stopped),
            "the retired service's relay outlived the takeover"
        );
        // ...and the socket is free for the new window's own service.
        let replaced = timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(service) = start_in(dir.path()).await {
                    return service;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the retired service kept the socket");
        replaced.shutdown().await.unwrap();
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_hello_from_an_older_window_is_refused_without_retiring() {
        use crate::protocol::{CommandExt, EventExt, PROTOCOL_VERSION};
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();

        let stream = tokio::net::UnixStream::connect(service.socket_path())
            .await
            .unwrap();
        let (rd, mut wr) = stream.into_split();
        let hello = Command::Hello {
            version: PROTOCOL_VERSION - 1,
            token: service.auth_token().to_string(),
        };
        wr.write_all(hello.to_line().unwrap().as_bytes())
            .await
            .unwrap();
        let line = timeout(Duration::from_secs(5), BufReader::new(rd).lines().next_line())
            .await
            .expect("the service did not answer the older window")
            .unwrap()
            .unwrap();
        assert!(matches!(
            Event::from_line(&line).unwrap(),
            Event::VersionMismatch { .. }
        ));

        // The service is still the one on the socket: a second service is
        // refused, and the window's own connection still works.
        assert!(start_in(dir.path())
            .await
            .is_err_and(|e| e.is::<socket::AlreadyRunning>()));
        ServiceClient::connect(dir.path()).await.unwrap();
        service.shutdown().await.unwrap();
    }

    /// A service whose window has started a relay, and a window watching it.
    async fn contributing(
        dir: &std::path::Path,
    ) -> (
        ForagerService,
        Arc<crate::hive::fake::FakeHiveClient>,
        ServiceClient,
    ) {
        let hive = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir, AuthToken::new()),
            ServiceOptions {
                hive: Some(hive.clone()),
                settings_file: None,
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;
        for command in [
            join("test-hive"),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
            Command::GiveConsent {
                statement: crate::join::CONSENT_STATEMENT_NUMBER,
            },
            Command::Start { relay: None },
        ] {
            client::send_command_in(dir, command).await.unwrap();
        }
        assert!(hive.is_relay_started());
        let watcher = ServiceClient::connect(dir).await.unwrap();
        (service, hive, watcher)
    }

    /// Wait until the service has told `watcher` that Forager is quitting and
    /// closed its connection, and has ended itself.
    async fn expect_exit(service: &ForagerService, mut watcher: ServiceClient) {
        timeout(Duration::from_secs(5), async {
            loop {
                match watcher.next_event().await.unwrap() {
                    Some(Event::Exiting) => break,
                    Some(_) => {}
                    None => panic!("the connection closed before the window was told"),
                }
            }
            assert!(watcher.next_event().await.unwrap().is_none());
            service.stopped().await;
        })
        .await
        .expect("the service did not end");
        service.shutdown_gracefully().await.unwrap();
    }

    fn exit(finish_first: bool, anyway: bool) -> Command {
        Command::Exit {
            finish_first,
            anyway,
        }
    }

    #[tokio::test]
    async fn quitting_forager_stops_the_relay_tells_the_window_and_ends_the_service() {
        let dir = tempdir().unwrap();
        let (service, hive, watcher) = contributing(dir.path()).await;

        let state = client::send_command_in(dir.path(), exit(false, false))
            .await
            .unwrap();
        assert_eq!(state.after_task, None);
        assert_eq!(hive.get_relay_status().status, "stopped");
        expect_exit(&service, watcher).await;
        assert!(!dir.path().join("socket").exists());
        assert!(!dir.path().join("token").exists());

        // Forager opened again starts a service of its own.
        let again = start_in(dir.path()).await.unwrap();
        ServiceClient::connect(dir.path()).await.unwrap();
        again.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn quitting_forager_is_refused_while_the_relay_does_not_stop() {
        let dir = tempdir().unwrap();
        let (service, hive, watcher) = contributing(dir.path()).await;
        hive.set_fail(
            "relay_stop",
            crate::hive::HiveError::Other("hivectl refused".into()),
        );

        let error = client::send_command_in(dir.path(), exit(false, false))
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "The relay could not be stopped; it may still take work (RELAY_STOP_FAILED)"
        );
        // The service, and its watch over the relay, go on.
        assert!(!service.shared.leaving.load(Ordering::Relaxed));
        ServiceClient::connect(dir.path()).await.unwrap();

        // The contributor quits anyway.
        client::send_command_in(dir.path(), exit(false, true))
            .await
            .unwrap();
        expect_exit(&service, watcher).await;
    }

    #[tokio::test]
    async fn quitting_forager_after_the_task_ends_the_service_without_a_window() {
        let dir = tempdir().unwrap();
        let (service, hive, watcher) = contributing(dir.path()).await;
        let mut status = hive.get_relay_status();
        status.status = "working".into();
        status.current_task = Some(crate::hive::RelayTask {
            repository: "hivecommons/forager".into(),
            issue_or_pr: "#70".into(),
            started_at: "2026-12-17T10:00:00Z".into(),
            hold_deadline: None,
        });
        hive.set_relay_status(status);
        service.shared.poll_relay().await;

        let state = client::send_command_in(dir.path(), exit(true, false))
            .await
            .unwrap();
        assert_eq!(state.after_task, Some(crate::state::AfterTask::Quit));
        service.shared.poll_relay().await;
        assert!(!service.shared.leaving.load(Ordering::Relaxed));

        // The window is closed, and the task ends.
        drop(watcher);
        let mut status = hive.get_relay_status();
        status.current_task = None;
        hive.set_relay_status(status);
        service.shared.poll_relay().await;
        timeout(Duration::from_secs(5), service.stopped())
            .await
            .expect("the service did not end");
        assert_eq!(hive.get_relay_status().status, "stopped");
        service.shutdown_gracefully().await.unwrap();
    }

    /// "Quit anyway" ends Forager under relays that did not stop. The next
    /// service stops them. It does not go on contributing with them, although
    /// it takes over a relay that outlived a crash.
    #[tokio::test]
    async fn a_relay_that_was_quit_anyway_is_stopped_at_the_next_start() {
        let refused = || crate::hive::HiveError::Other("hivectl refused".into());
        for stops in [true, false] {
            let dir = tempdir().unwrap();
            let hive = Arc::new(crate::hive::fake::FakeHiveClient::new());
            let start = || async {
                let options = ServiceOptions {
                    hive: Some(hive.clone()),
                    settings_file: Some(dir.path().join("settings.json")),
                };
                let config = SocketConfig::in_dir(dir.path(), AuthToken::new());
                let service = ForagerService::start_with(config, options).await.unwrap();
                let events = service.subscribe();
                settle_startup_adoption(&service).await;
                (service, events)
            };
            let runs = |name: &str| {
                crate::hive::Hive::relay_status(hive.as_ref(), name).unwrap().status != "stopped"
            };

            let (service, _) = start().await;
            for cmd in [
                ServiceCommand::UpdateSetup {
                    checks: passed_checks(),
                },
                ServiceCommand::JoinHive {
                    hub: "https://hub.example.com".into(),
                    address: None,
                    hive: "test-hive".into(),
                },
                ServiceCommand::GiveConsent {
                    statement: crate::join::CONSENT_STATEMENT_NUMBER,
                },
                ServiceCommand::Start,
                ServiceCommand::AddRelay {
                    name: "test-hive-review".into(),
                    role: None,
                    model: "claude-opus-5-5".into(),
                    effort: "high".into(),
                    tool: None,
                },
                ServiceCommand::StartNamed {
                    name: "test-hive-review".into(),
                },
            ] {
                service.shared.handle(cmd).await;
            }
            hive.set_named_relay_status("test-hive-review", hive.get_relay_status());
            hive.set_fail("relay_stop", refused());
            service
                .shared
                .handle(ServiceCommand::Exit {
                    finish_first: false,
                    anyway: true,
                })
                .await;
            timeout(Duration::from_secs(5), service.stopped())
                .await
                .expect("the service did not end");
            service.shutdown_gracefully().await.unwrap();
            assert!(runs("test-hive") && runs("test-hive-review"));

            if stops {
                hive.clear_fail("relay_stop");
            }
            let (again, mut events) = start().await;
            // The first poll can come before the state below is read.
            again.shared.poll_relay().await;
            let state = again.get_state().await;
            if stops {
                assert!(!runs("test-hive") && !runs("test-hive-review"));
                assert_eq!((state.mode, state.relay), (crate::state::Mode::Idle, None));
                assert_eq!(state.reason, None);
            } else {
                // Its quota has to be watched, and it is not shown as work the
                // contributor asked for.
                assert!(state.relay.is_some());
                // Read from what the service published: the poll has replaced
                // that state with what the relay does.
                let shown = std::iter::from_fn(|| events.try_recv().ok()).any(|event| {
                    matches!(event, Event::State(state) if state.relay.is_some()
                        && state.mode == crate::state::Mode::NeedsAttention)
                });
                assert!(shown, "no window was told that the relay needs attention");

                // The named one is stopped by the first service that can.
                hive.clear_fail("relay_stop");
                again.shutdown_gracefully().await.unwrap();
                assert!(runs("test-hive-review"));
                let (last, _) = start().await;
                assert!(!runs("test-hive-review"));
                // Nor is that logout an interruption of anything.
                assert_eq!(last.get_state().await.reason, None);
                last.shutdown_gracefully().await.unwrap();
            }
        }
    }

    /// A process standing in for an older service. SIGINT is reset in case
    /// the test run itself ignores it.
    fn older_process() -> tokio::process::Child {
        let mut command = tokio::process::Command::new("sleep");
        command.arg("30").kill_on_drop(true);
        unsafe {
            command.pre_exec(|| {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                Ok(())
            });
        }
        command.spawn().unwrap()
    }

    /// The socket in `dir`, owned as a running older service owns it, and
    /// the configuration a new window would replace it through.
    async fn older_service(dir: &std::path::Path) -> (socket::ServiceSocket, SocketConfig) {
        let owner = socket::ServiceSocket::new(SocketConfig::in_dir(dir, AuthToken::new()))
            .await
            .unwrap();
        (owner, SocketConfig::in_dir(dir, AuthToken::new()))
    }

    #[tokio::test]
    async fn an_older_service_that_retires_by_itself_is_not_signalled() {
        let dir = tempdir().unwrap();
        let (owner, config) = older_service(dir.path()).await;
        let mut child = older_process();
        let pid = child.id().map(|pid| pid as i32);

        let retires = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            drop(owner);
        };
        let uid = Some(unsafe { libc::getuid() });
        let (replaced, ()) = tokio::join!(replace_older_service(&config, pid, uid), retires);

        replaced.unwrap();
        assert!(child.try_wait().unwrap().is_none());
    }

    #[tokio::test]
    async fn an_older_service_that_stays_is_stopped_with_sigint() {
        use std::os::unix::process::ExitStatusExt;

        let dir = tempdir().unwrap();
        let (owner, config) = older_service(dir.path()).await;
        let mut child = older_process();
        let pid = child.id().map(|pid| pid as i32);

        // Its socket is free once its process has ended.
        let ends = async {
            let status = timeout(Duration::from_secs(10), child.wait())
                .await
                .expect("the older service was not signalled")
                .unwrap();
            drop(owner);
            status
        };
        let uid = Some(unsafe { libc::getuid() });
        let (replaced, status) = tokio::join!(replace_older_service(&config, pid, uid), ends);

        replaced.unwrap();
        assert_eq!(status.signal(), Some(libc::SIGINT));
    }

    #[tokio::test]
    async fn an_older_service_of_another_user_is_not_signalled() {
        let dir = tempdir().unwrap();
        let (_owner, config) = older_service(dir.path()).await;
        let mut child = older_process();
        let pid = child.id().map(|pid| pid as i32);
        let other = Some(unsafe { libc::getuid() } + 1);

        let error = replace_older_service(&config, pid, other)
            .await
            .unwrap_err();

        assert!(error.to_string().contains("another user"), "{error}");
        assert!(child.try_wait().unwrap().is_none());
    }

    #[tokio::test]
    async fn an_older_service_that_cannot_be_signalled_is_reported() {
        let dir = tempdir().unwrap();
        let (_owner, config) = older_service(dir.path()).await;
        let uid = Some(unsafe { libc::getuid() });

        // The socket did not name a process.
        let unnamed = replace_older_service(&config, None, uid)
            .await
            .unwrap_err();
        // No process has this id, so the signal cannot be sent.
        let gone = replace_older_service(&config, Some(i32::MAX), uid)
            .await
            .unwrap_err();

        assert!(
            unnamed.to_string().contains("cannot be replaced automatically"),
            "{unnamed}"
        );
        assert!(gone.to_string().contains("Cannot stop"), "{gone}");
    }
}
