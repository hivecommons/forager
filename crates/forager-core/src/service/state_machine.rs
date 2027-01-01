//! Service state machine - manages Forager state and handles commands.

mod saved_hive_tool;

use crate::{
    protocol::{Command, Event, EventExt, PROTOCOL_VERSION},
    reason::{LoginType, Reason},
    state::{
        AfterTask, Capabilities, CheckResult, ForagerState, HiveRef, KnownBadRelease, Mode,
        QuotaView, RelayStatus, RelaySummary, RelayView, SetupChecks, SetupPrerequisites,
        StartingRelay, TaskView,
    },
};
use crate::hive::address::HiveAddress;
use crate::hive::openrouter::{self, KeyCredit};
use crate::hive::{Hive, HiveError};
use crate::join::{self, DEFAULT_TOOL};
use crate::tools;
use crate::keys::{EnteredKey, KeyError, ToolKeys};
use crate::service::notify::{self, LoginExpiryNotifier};
use crate::service::relay::{self, AdoptedRelay, HandBack, Observation, Poll, Relay, StartWatch};
use crate::settings::Settings;
use crate::service::ServiceCommand;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tracing::{debug, info, warn};

/// The clock the hold timer reads; tests swap in one they move by hand.
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// The wall clock the update check's last-answer time reads; tests swap
/// in one they control. Seconds since the Unix epoch, so the time travels
/// through the protocol and the settings file as one number.
pub type WallClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Seconds since the Unix epoch now, for the update check's last-answer
/// time. A clock before the epoch reads as zero: nothing claims a check
/// got an answer before it ran.
pub(super) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

/// How many consecutive relay polls may fail to read the status before the
/// service asks for attention. The poll runs every 15 s, so four failures is
/// about a minute of the display being unverifiable.
const POLL_FAILURES_BEFORE_ATTENTION: u32 = 4;

/// The answer to a command that needs what the startup work has not found yet.
const STILL_STARTING_UP: &str = "Forager is still starting up. Try again in a moment.";

/// Whether `cmd` changes something of the chosen hive or its relays. That has to
/// wait while hivectl has not listed the hives. A start has gates of its own.
fn needs_the_hive(cmd: &ServiceCommand) -> bool {
    matches!(
        cmd,
        ServiceCommand::SetRole { .. }
            | ServiceCommand::SetModel { .. }
            | ServiceCommand::SetTool { hive: Some(_), .. }
            | ServiceCommand::SetSavedHiveTool { .. }
            | ServiceCommand::SetLimits { hive: Some(_), .. }
            | ServiceCommand::AddRelay { .. }
            | ServiceCommand::EditRelay { .. }
            | ServiceCommand::RemoveRelay { .. }
    )
}

/// How many checks for a newer Forager release in a row may fail before the
/// state says that updates cannot be checked. One failed check is common (no
/// network at startup). A failed check is tried again in an hour, so three
/// in a row is about two hours without an answer: by then the contributor
/// would not hear of a newer release.
const UPDATE_CHECK_FAILURES_BEFORE_SHOWN: u32 = 3;

/// A relay taken out of the state machine to be polled: the joined hive's
/// own, when one is supervised, and every named relay beside it.
pub struct PollPlan {
    client: Arc<dyn Hive>,
    /// The joined hive's own relay, taken out of the machine.
    default: Option<Relay>,
    /// The named relays, cloned out of their entries.
    extras: Vec<(String, Relay)>,
}

/// Why starting the relay `name` for `hive` must be refused, if it must:
/// hivectl resolves a relay name across every hive's profiles, so a name
/// that is not a relay saved for `hive` could start another hive's relay
/// (or that hive's own), which the contributor has not agreed to lend
/// compute to through this hive. A name that is a joined hive's profile
/// is refused for the same reason: hivectl resolves the profiles first,
/// so it would command that hive, not the relay saved under the name —
/// even when the joined hive has a relay saved under it.
pub fn named_start_refusal(client: &dyn Hive, hive: &str, name: &str) -> Option<String> {
    let hives = match client.joined_hives() {
        Ok(hives) => hives,
        Err(e) => return Some(e.to_string()),
    };
    if let Some(profile) = hives
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case(name))
        .map(|h| h.name.as_str())
    {
        return Some(format!(
            "{name} is the profile of the joined hive {profile}, which hivectl commands instead of a relay"
        ));
    }
    // A copy is the hive's own when its relay is, or when it is one of the
    // hive's own relay.
    let relay = match crate::settings::copy_of(name) {
        Some((relay, _)) if relay.eq_ignore_ascii_case(hive) => return None,
        Some((relay, _)) => relay,
        None => name,
    };
    match hives
        .into_iter()
        .filter(|h| h.name.eq_ignore_ascii_case(hive))
        .flat_map(|h| h.relays)
        .find(|r| r.eq_ignore_ascii_case(relay))
    {
        Some(_) => None,
        None => Some(format!("{} is not one of {hive}'s saved relays", crate::settings::shown_name(name))),
    }
}

/// The spelling hivectl lists for the relay `name` saved for `hive`, or
/// `None` when it lists none.
fn saved_relay_name(client: &dyn Hive, hive: &str, name: &str) -> Result<Option<String>, HiveError> {
    Ok(client
        .joined_hives()?
        .into_iter()
        .filter(|h| h.name.eq_ignore_ascii_case(hive))
        .flat_map(|h| h.relays)
        .find(|r| r.eq_ignore_ascii_case(name)))
}

/// The joined hive whose profile is named `name`, if one is. hivectl
/// resolves a relay name against the hive profiles first, so a relay
/// named like a profile is commanded as that hive: `relay start` runs its
/// own relay under the joined hive's consent, and `hives remove` deletes
/// the profile with its registration token. A name that collides is
/// refused where a relay is saved, changed, started or removed — including
/// a relay saved with hivectl in a shell, which the guards on changing,
/// starting and removing still see.
fn colliding_profile(client: &dyn Hive, name: &str) -> Result<Option<String>, HiveError> {
    Ok(client
        .joined_hives()?
        .into_iter()
        .find(|hive| hive.name.eq_ignore_ascii_case(name))
        .map(|hive| hive.name))
}

/// What polling one relay found, and the relay it was asked about.
type PolledOne = (Relay, Result<Poll, HiveError>);

/// What polling the relays found.
pub struct PolledRelay {
    client: Arc<dyn Hive>,
    /// The joined hive's own relay's poll, when one was supervised.
    default: Option<Result<PolledOne, tokio::task::JoinError>>,
    /// The named relays' polls, by name.
    extras: Vec<(String, Result<PolledOne, tokio::task::JoinError>)>,
}

/// How many relays are asked for their status at the same time.
const POLLS_AT_ONCE: usize = 8;

impl PollPlan {
    /// Poll the relays through hivectl, off the async threads. Each relay
    /// gets a task of its own, so one whose read crashes does not stop the
    /// others being checked. The hive's own comes first, then the others, a few
    /// at the same time: a command waits until all of them have answered.
    pub async fn run(self) -> PolledRelay {
        let PollPlan {
            client,
            default,
            extras,
        } = self;
        let default = match default {
            Some(mut relay) => {
                let poll_client = client.clone();
                Some(
                    tokio::task::spawn_blocking(move || {
                        let poll = relay.poll(poll_client.as_ref());
                        (relay, poll)
                    })
                    .await,
                )
            }
            None => None,
        };
        let places = Arc::new(tokio::sync::Semaphore::new(POLLS_AT_ONCE));
        let mut polls = Vec::new();
        for (name, mut relay) in extras {
            let (poll_client, places) = (client.clone(), places.clone());
            let poll = tokio::spawn(async move {
                let _place = places.acquire().await;
                tokio::task::spawn_blocking(move || {
                    let poll = relay.poll(poll_client.as_ref());
                    (relay, poll)
                })
                .await
            });
            polls.push((name, poll));
        }
        let mut results = Vec::new();
        for (name, poll) in polls {
            results.push((name, poll.await.unwrap_or_else(Err)));
        }
        PolledRelay {
            client,
            default,
            extras: results,
        }
    }
}

/// A named relay supervised beside the joined hive's own: one saved with
/// `hivectl hives add <hive> --relay <name>` and started under that name,
/// running for the joined hive with its own role. Everything the machine
/// keeps for the hive's own relay — the poll's crash backup, the pause
/// timer, a quit that finishes first — is kept for this one too, on its
/// own.
struct NamedRelay {
    /// The hivectl relay name; also the key of its role in Settings.
    name: String,
    /// The supervised relay itself.
    relay: Relay,
    /// A copy for re-adopting the still-running relay after a poll crash,
    /// as `relay_backup` does for the hive's own relay.
    backup: Option<Relay>,
    /// When the contributor last paused this relay, for handing a paused
    /// task back before the hive's hold limit.
    paused_at: Option<Instant>,
    /// When the hive takes this relay's paused task back, when it reports
    /// one.
    hold_deadline: Option<Instant>,
    /// A quit that finishes first is draining this relay. Polls keep the
    /// Draining mode while its task runs, and stop the relay once the task
    /// is done.
    quitting: bool,
    /// Mode and reason from before "no new tasks" started a drain, restored
    /// when it is turned off. `None` when the drain did not come from it.
    before_no_new_tasks: Option<(Mode, Option<Reason>)>,
    /// How many polls in a row could not read this relay's status.
    poll_failures: u32,
    /// What the window shows for this relay.
    view: RelaySummary,
}

impl NamedRelay {
    /// Whether the contributor chose the mode shown — a pause, a "no new
    /// tasks" drain, a quit that finishes first — which a poll keeps, as
    /// `status_unreadable` and `apply_observation` keep it for the hive's
    /// own relay.
    fn chosen(&self) -> bool {
        self.before_no_new_tasks.is_some() || self.quitting || self.view.mode == Mode::Paused
    }

    /// Whether the warning is shown that this relay could not be stopped.
    fn stop_failed(&self) -> bool {
        stop_failed(self.view.mode, &self.view.reason)
    }

    /// Whether this relay does something that a stop could let finish.
    fn busy(&self) -> bool {
        busy(self.view.mode, self.view.works())
    }
}

/// Which relay a start that runs outside the state lock is for, fixed when
/// the start is begun so that [`ServiceStateMachine::finish_start`] does not
/// have to work it out from state that may have changed since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartKind {
    /// The joined hive's own relay.
    Own,
    /// A relay saved under another name.
    Named,
    /// None: the service looks for one that is already running.
    Adoption,
}

/// What Start must still do once its checks have run.
pub enum StartPlan {
    /// Nothing: a check refused the Start, or there is no relay to start.
    /// The command's events are returned with the plan.
    Done(Vec<Event>),
    /// hivectl must start the relay for this profile and reserve, asking
    /// the hive for `role` when the contributor set one; the outcome is
    /// recorded with
    /// [`ServiceStateMachine::finish_start`]. This part runs outside the
    /// state lock: it launches a container and reads the relay's first
    /// status, which outlasts a window's ordinary wait.
    Relay {
        client: Arc<dyn Hive>,
        profile: String,
        reserve: u8,
        role: Option<String>,
        /// The AI tool the relay runs.
        tool: String,
        /// The model and effort saved for the relay, if a choice is saved.
        model: Option<crate::settings::SavedModel>,
        /// After how many new tasks the relay ends, if it has a limit.
        max_new_tasks: Option<u32>,
    },
}

/// Save `key` for `tool` as the variable `name`, or forget the one saved when
/// there is none. The desktop may ask the contributor to unlock its password
/// store first, so the service does this outside the state lock.
pub(super) async fn change_tool_key(
    client: Option<Arc<dyn Hive>>,
    keys: Option<Arc<ToolKeys>>,
    tool: String,
    name: String,
    key: Option<EnteredKey>,
) -> std::result::Result<(), KeyError> {
    let Some(keys) = keys else {
        return Err(KeyError::Store("this service was started without one".into()));
    };
    tokio::task::spawn_blocking(move || match key {
        Some(new) => {
            keys.save_for(&tool, &name, &new.key, new.address.as_deref())?;
            if let Some(client) = client {
                read_key_credit(client.as_ref(), &tool);
            }
            Ok(())
        }
        None => keys.remove(&tool, &name),
    })
    .await
    .unwrap_or_else(|e| Err(KeyError::Store(e.to_string())))
}

/// Ask what is left of the limit of the key saved for `tool`, and keep the
/// answer for the window. `None` for a tool whose key has none to read. Blocks.
fn read_key_credit(client: &dyn Hive, tool: &str) -> Option<KeyCredit> {
    if tool != openrouter::TOOL {
        return None;
    }
    client
        .tool_keys()?
        .read_openrouter_credit(|| client.key_credit(tool))
}

/// Save the address of the server `tool` uses, or forget it when it is empty.
/// For another server the key saved for the last one is removed, so this can
/// take as long as [`change_tool_key`].
pub(super) async fn change_tool_address(
    keys: Option<Arc<ToolKeys>>,
    tool: String,
    address: String,
) -> std::result::Result<(), KeyError> {
    let Some(keys) = keys else {
        return Err(KeyError::Refused("This service keeps no addresses".into()));
    };
    tokio::task::spawn_blocking(move || keys.save_address(&tool, &address))
        .await
        .unwrap_or_else(|e| Err(KeyError::Store(e.to_string())))
}

/// [`start_relay_watched`] for a start that runs under the state lock, where
/// nobody can see or cancel it.
async fn start_relay(
    client: Arc<dyn Hive>,
    profile: String,
    reserve: u8,
    role: Option<String>,
    tool: String,
    model: Option<crate::settings::SavedModel>,
    max_new_tasks: Option<u32>,
) -> Result<Result<(Relay, Observation), Reason>, tokio::task::JoinError> {
    start_relay_watched(client, profile, reserve, role, tool, model, max_new_tasks, None).await
}

/// Run the blocking relay launch for a start plan.
#[allow(clippy::too_many_arguments)]
pub(super) async fn start_relay_watched(
    client: Arc<dyn Hive>,
    profile: String,
    reserve: u8,
    role: Option<String>,
    tool: String,
    model: Option<crate::settings::SavedModel>,
    max_new_tasks: Option<u32>,
    watch: Option<StartWatch>,
) -> Result<Result<(Relay, Observation), Reason>, tokio::task::JoinError> {
    tokio::task::spawn_blocking(move || {
        let capabilities = client.capabilities().map_err(|e| e.to_reason())?;
        // A relay hivectl already runs for the profile — one that outlived
        // the service that started it, or one started with hivectl by hand
        // — is adopted rather than doubled, so no second relay takes tasks
        // beside the first.
        let running = Relay::adopt(client.as_ref(), &capabilities, &profile, reserve, &tool)?;
        // Read for an adopted relay too, for the window; only a new relay is
        // refused.
        let credit = read_key_credit(client.as_ref(), &tool);
        if let Some(adopted) = running {
            return Ok(adopted);
        }
        if credit.is_some_and(KeyCredit::is_spent) {
            return Err(Reason::key_limit_reached());
        }
        let model = model.as_ref().map(|saved| crate::hive::RelayModel {
            model: &saved.model,
            effort: &saved.effort,
        });
        Relay::start_watched(
            client.as_ref(),
            &capabilities,
            &profile,
            reserve,
            role.as_deref(),
            &tool,
            model,
            max_new_tasks,
            watch.as_ref(),
        )
    })
    .await
}

/// The answer to a tool that is not in [`tools::TOOLS`].
fn unknown_tool(tool: &str) -> Event {
    Event::Error {
        code: "UNKNOWN_TOOL".to_string(),
        text: format!("Forager cannot lend {tool:?}. It can lend {}", tools::names()),
    }
}

/// Show a relay that goes back to work after a pause, a drain or a Start: at
/// work when it has a task. One that has none waits for the hive's next task;
/// if it was waiting already, it still waits for the same reason. The next
/// poll shows what the relay is really doing.
fn back_to_work(mode: &mut Mode, reason: &mut Option<Reason>, has_task: bool) {
    if !has_task && matches!(mode, Mode::Idle | Mode::NeedsAttention) {
        return;
    }
    *mode = if has_task { Mode::Working } else { Mode::Idle };
    *reason = None;
}

/// Whether the warning is shown that the relay could not be stopped. A poll
/// keeps it: the relay may still take work until it stops.
fn stop_failed(mode: Mode, reason: &Option<Reason>) -> bool {
    mode == Mode::NeedsAttention && matches!(reason, Some(Reason::RelayStopFailed { .. }))
}

/// Whether a relay shown so does something that a stop could let finish. It
/// goes on under a warning too, such as that the status cannot be read.
fn busy(mode: Mode, works: bool) -> bool {
    works || matches!(mode, Mode::Working | Mode::Paused | Mode::Draining)
}

/// The relay a log line is about, as the `lending` lines name it: nothing for
/// the joined hive's own relay, ` of <name>` for a named one.
pub(super) fn of_relay(name: Option<&str>) -> String {
    name.map_or_else(String::new, |name| format!(" of {name}"))
}

/// What becomes of the relay's task, for [`log_stop_asked`].
const FINISHES_FIRST: &str = "its task is finished first";
const HANDS_BACK: &str = "a task it holds is handed back";

/// Log that a relay is about to be stopped, and `how`. `forager` says why
/// Forager stops it by itself; without it the contributor asked.
pub(super) fn log_stop_asked(name: Option<&str>, forager: Option<&str>, how: &str) {
    let of = of_relay(name);
    let by = forager.map_or_else(String::new, |why| format!(" by Forager because {why}"));
    info!("relay stop{of}: asked for{by}, {how}");
}

/// Log that Forager's own check on a relay stopped it. Why it asked for the
/// stop is in the warning [`Relay`] writes at that moment.
fn log_stopped_by_check(name: Option<&str>, reason: &Reason) {
    let of = of_relay(name);
    if matches!(reason, Reason::RelayStopped { .. } | Reason::TasksTaken { .. }) {
        info!("relay stop{of}: done, it was no longer running");
    } else {
        info!("relay stop{of}: done by Forager, {}", reason.code());
    }
}

/// Log a start that was refused before any relay was asked for. `name` comes
/// from the window: one that is no relay name is left out.
pub(super) fn log_start_refused(name: Option<&str>, code: &str) {
    let name = name.and_then(|name| crate::settings::normalize_role(name).ok().flatten());
    info!("relay start{}: refused, {code}", of_relay(name.as_deref()));
}

/// Log what became of a contributor's Start: a relay is asked for, or the
/// Start is refused. A relay that goes back to work is not started, and a
/// resume that fails has its own warning.
fn log_start_plan(name: Option<&str>, plan: &StartPlan) {
    match plan {
        StartPlan::Relay { profile, model, .. } => {
            let of = of_relay(name.map(|_| profile.as_str()));
            let with = model.as_ref().map_or_else(String::new, |saved| {
                format!(", model {}, effort {}", saved.model, saved.effort)
            });
            info!("relay start{of}: asked for{with}");
        }
        StartPlan::Done(events) => {
            for event in events {
                if let Event::Error { code, .. } = event {
                    if code != "RELAY_RESUME_FAILED" {
                        log_start_refused(name, code);
                    }
                }
            }
        }
    }
}

/// The copies of a relay that should run and wait for their start. One that the
/// contributor stopped, or that took its new tasks, is none of them.
#[derive(Default)]
struct WaitingCopies {
    numbers: BTreeSet<u32>,
    /// Whether "No new tasks" of the relay holds them back.
    held: bool,
}

/// A copy to start.
pub(super) struct NextCopy {
    pub name: String,
    pub number: u32,
    /// The memory in GB that it needs.
    pub memory: u64,
    /// Whether "No new tasks" of its relay holds it back.
    pub held: bool,
}

/// Service state machine.
pub struct ServiceStateMachine {
    state: ForagerState,
    /// Mode and reason from before "no new tasks" started a drain, restored
    /// when it is turned off. `None` when the drain did not come from it.
    before_no_new_tasks: Option<(Mode, Option<Reason>)>,
    /// A quit that finishes first is draining the relay. Polls keep the
    /// Draining mode while its task runs, and stop the relay — hivectl
    /// hands a task it still holds back first — once the task is done.
    quitting: bool,
    /// The contributor quit Forager and every relay is finishing its task:
    /// once none is supervised any more, the service ends.
    exiting: bool,
    /// Every relay is stopped for a quit of Forager: the service ends now,
    /// and starts no relay any more.
    leaving: bool,
    /// The named relays an earlier service left running were looked for. Until
    /// then the saved list of them is not replaced.
    named_looked_for: bool,
    /// The named relays of a lost service that may run without supervision,
    /// each with its AI tool, because hivectl did not answer about them. The
    /// next check asks again.
    named_unanswered: BTreeMap<String, String>,
    /// The same for the hive's own relay, by its name.
    own_unanswered: Option<String>,
    /// The named relays that ran until the service or the computer was
    /// restarted, each with its AI tool, for "Start again".
    named_to_resume: BTreeMap<String, String>,
    /// "Start again" has not started all of them yet.
    resuming: bool,
    /// The named relay whose start is under way, with its AI tool. hivectl goes
    /// on with that start when the service is lost.
    named_starting: Option<(String, String)>,
    /// `lending_for` was saved before the start of the hive's own relay that is
    /// under way.
    lent_before: bool,
    /// The copies that wait for their start, by relay in lower case.
    waiting_copies: BTreeMap<String, WaitingCopies>,
    shutdown_tx: tokio::sync::broadcast::Sender<()>,
    /// Events produced by the command being handled. `handle_command` hands
    /// them to the caller, which separates replies from observer updates.
    outbox: Vec<Event>,
    /// The service's shutdown signal, subscribed at construction so the
    /// machine can ask — without holding the state — whether the service
    /// was asked to stop while it could not act on it.
    shutdown_rx: tokio::sync::broadcast::Receiver<()>,
    /// That signal has come. It is received only once.
    signalled: bool,
    /// The client used to join hives and start relays.
    hive_client: Option<Arc<dyn Hive>>,
    /// Forager's own settings, where consent is recorded.
    settings: Settings,
    /// Where `settings` is saved. Without one, settings live in memory only.
    settings_file: Option<PathBuf>,
    /// The relay Forager started through hivectl and supervises: the joined
    /// hive's own, named after its hivectl profile.
    relay: Option<Relay>,
    /// A copy of the relay the poll took out, so a poll whose task crashes
    /// with the relay inside it cannot orphan the still-running relay: the
    /// copy re-adopts it, and the next poll keeps supervising it.
    relay_backup: Option<Relay>,
    /// The API keys the hive client gives to the relays it starts.
    tool_keys: Option<Arc<ToolKeys>>,
    /// The named relays supervised beside the hive's own, keyed by name.
    named: Vec<NamedRelay>,
    /// Announces an expired login once.
    login_notifier: LoginExpiryNotifier,
    /// When the contributor last paused the relay, for handing a paused
    /// task back before the hive's hold limit.
    paused_at: Option<Instant>,
    /// The clock the hold timer reads.
    clock: Clock,
    /// The wall clock the update check's last-answer time reads.
    wall_clock: WallClock,
    /// A relay start runs outside the state lock (see
    /// [`StartPlan::Relay`]); set from [`Self::begin_start`] or
    /// [`Self::begin_start_named`] handing one out — to the profile or relay
    /// name being started — until [`Self::finish_start`] records it.
    starting: Option<StartKind>,
    /// How many relay polls in a row could not read the status. Reset by the
    /// first successful poll.
    poll_failures: u32,
    /// How many checks for a newer Forager release in a row have failed.
    /// Reset by the first check that gets an answer.
    update_check_failures: u32,
    /// How often in a row hivectl did not list the hives for the restore. Until
    /// it does, it is not known whether one is joined.
    lists_failed: u32,
}

impl ServiceStateMachine {
    pub fn new(
        _auth_token: crate::protocol::AuthToken,
        shutdown_tx: tokio::sync::broadcast::Sender<()>,
    ) -> Self {
        Self {
            state: Self::initial_state(),
            before_no_new_tasks: None,
            quitting: false,
            shutdown_rx: shutdown_tx.subscribe(),
            signalled: false,
            exiting: false,
            leaving: false,
            named_looked_for: false,
            named_unanswered: BTreeMap::new(),
            own_unanswered: None,
            named_to_resume: BTreeMap::new(),
            resuming: false,
            named_starting: None,
            lent_before: false,
            waiting_copies: BTreeMap::new(),
            shutdown_tx,
            outbox: Vec::new(),
            hive_client: None,
            settings: Settings::new(),
            settings_file: None,
            relay: None,
            relay_backup: None,
            tool_keys: None,
            named: Vec::new(),
            login_notifier: LoginExpiryNotifier::default(),
            paused_at: None,
            clock: Arc::new(Instant::now),
            wall_clock: Arc::new(unix_now),
            starting: None,
            poll_failures: 0,
            update_check_failures: 0,
            lists_failed: 0,
        }
    }

    /// Read time from `clock` for the hold timer, so a test can move it.
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// Read wall time from `clock` for the update check's last-answer
    /// time, so a test can name it.
    pub fn with_wall_clock(mut self, clock: WallClock) -> Self {
        self.wall_clock = clock;
        self
    }

    /// Join hives through `client`, so they are hivectl's profiles.
    pub fn with_hive(mut self, client: Arc<dyn Hive>) -> Self {
        self.tool_keys = client.tool_keys();
        self.show_tool_keys();
        self.hive_client = Some(client);
        self
    }

    /// Where AI tools' API keys are kept, for [`change_tool_key`]
    /// and [`change_tool_address`].
    pub(super) fn tool_keys(&self) -> Option<Arc<ToolKeys>> {
        self.tool_keys.clone()
    }

    fn show_tool_keys(&mut self) {
        if let Some(keys) = &self.tool_keys {
            self.state.tool_keys = keys.names();
            self.state.tool_addresses = keys.addresses();
            self.state.openrouter_credit = keys.openrouter_credit();
        }
    }

    /// What the contributor still has to give in Preferences before a relay
    /// of `tool` can start.
    fn missing_in_preferences(&self, tool: &str) -> Option<&'static str> {
        let saved = self.state.tool_keys.get(tool);
        if tools::asks_address(tool) && !self.state.tool_addresses.contains_key(tool) {
            Some("This AI tool needs the address of your server. Enter it in Preferences")
        } else if tools::required_key(tool).is_some_and(|key| !saved.is_some_and(|s| s.contains(key)))
        {
            Some("This AI tool needs an API key. Enter it in Preferences")
        } else {
            None
        }
    }

    /// Show what became of a change of an API key or an address.
    async fn tool_key_changed(&mut self, changed: std::result::Result<(), KeyError>) {
        self.show_tool_keys();
        if let Err(e) = changed {
            self.outbox.push(Event::Error {
                code: "TOOL_KEY".to_string(),
                text: e.to_string(),
            });
        }
        self.broadcast_state().await;
    }

    /// [`Self::tool_key_changed`] for a change made outside the state lock.
    pub(super) async fn finish_tool_key(
        &mut self,
        changed: std::result::Result<(), KeyError>,
    ) -> Vec<Event> {
        self.outbox.clear();
        self.tool_key_changed(changed).await;
        std::mem::take(&mut self.outbox)
    }

    /// Load and save settings, consent records among them, at `path`.
    pub fn with_settings_file(mut self, path: PathBuf) -> Self {
        self.settings = match std::fs::read_to_string(&path) {
            Ok(text) => crate::settings::parse_settings(&text).unwrap_or_else(|e| {
                // Kept aside, so the next save does not destroy what is left.
                let kept = crate::settings::with_suffix(&path, ".unreadable");
                warn!(
                    "Ignoring unreadable settings {}: {}; kept as {}",
                    path.display(),
                    e,
                    kept.display()
                );
                if let Err(e) = std::fs::rename(&path, &kept) {
                    warn!("Cannot keep the unreadable settings: {}", e);
                }
                Settings::new()
            }),
            // Only a missing file means there are no settings yet.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::new(),
            Err(e) => {
                // Kept aside, so the next save does not destroy what is left.
                let kept = crate::settings::with_suffix(&path, ".unreadable");
                warn!(
                    "Ignoring unreadable settings {}: {}; kept as {}",
                    path.display(),
                    e,
                    kept.display()
                );
                if let Err(e) = std::fs::rename(&path, &kept) {
                    warn!("Cannot keep the unreadable settings: {}", e);
                }
                Settings::new()
            }
        };
        self.state.consent_given_at = self.settings.consent_given_at();
        // A restart keeps when the update check last got an answer, so the
        // window says how stale that is once checks fail again, not how
        // long this run has been up.
        self.state.update_check_last_ok = self.settings.update_check_last_ok;
        self.state.relay_roles = self.settings.relay_roles.clone();
        self.state.default_limits = self.settings.default_limits;
        self.state.relay_limits = self.settings.relay_limits.clone();
        self.state.relay_copies = self.settings.relay_copies.clone();
        self.state.relay_tools = self.settings.relay_tools.clone();
        self.state.setup.consent = self.consent();
        self.sync_tool();
        // The window shows the saved reserve before a relay runs.
        self.state.quota_reserve_percent = Some(self.settings.quota_reserve_percent.min(100));
        self.state.skin = self.settings.skin.clone();
        self.settings_file = Some(path);
        self
    }

    /// The AI tool Forager lends to the joined hive, or without one the default.
    fn tool(&self) -> &str {
        match &self.state.hive {
            Some(hive) => self.settings.tool_for(&hive.hive_name),
            None => self.settings.tool(),
        }
    }

    /// Put the AI tool of the joined hive, what is chosen for it, and the
    /// defaults in the state.
    fn sync_tool(&mut self) {
        let tool = self.tool().to_string();
        let own = self.state.hive.as_ref().and_then(|h| self.settings.own_tool(&h.hive_name));
        self.state.hive_tool = own.map(str::to_string);
        self.state.hive_tools = self.settings.hive_tools.clone();
        self.state.task_limit = self.settings.task_limit(&tool);
        self.state.default_model = self.settings.default_model_for(&tool);
        self.state.tool = tool;
        let default = self.settings.tool();
        self.state.defaults = Some(crate::state::Defaults {
            tool: default.to_string(),
            model: self.settings.default_model(),
            task_limit: self.settings.task_limit(default),
        });
    }

    fn save_settings(&self) -> Result<()> {
        if let Some(path) = &self.settings_file {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            crate::settings::write_atomically(path, &serde_json::to_string_pretty(&self.settings)?)?;
        }
        Ok(())
    }

    /// Change the settings and save them. A change that cannot be saved is not
    /// used.
    fn save_change(&mut self, change: impl FnOnce(&mut Settings)) -> Result<()> {
        let before = self.settings.clone();
        change(&mut self.settings);
        self.save_settings().inspect_err(|_| self.settings = before)
    }

    pub fn initial_state() -> ForagerState {
        let checking = CheckResult::Missing {
            fix: "Checking…".into(),
        };
        ForagerState {
            consent_given_at: None,
            protocol: crate::protocol::PROTOCOL_VERSION,
            mode: Mode::Idle,
            hive: None,
            relay: None,
            task: None,
            reason: None,
            quota: None,
            update_available: None,
            known_bad: None,
            relay_role: None,
            relay_model: None,
            tool: DEFAULT_TOOL.to_string(),
            tool_keys: Default::default(),
            tool_addresses: Default::default(),
            relay_tools: Default::default(),
            quota_reserve_percent: Some(Settings::new().quota_reserve_percent),
            skin: None,
            task_limit: None,
            openrouter_credit: None,
            update_check_failing: false,
            update_check_last_ok: None,
            relays: Vec::new(),
            relay_roles: Default::default(),
            ended: Default::default(),
            relay_limits: Default::default(),
            started_limits: Default::default(),
            relay_copies: Default::default(),
            copies_short: Default::default(),
            not_started_again: Vec::new(),
            http_unaccepted: false,
            http_accepted: Default::default(),
            default_model: Default::default(),
            hive_model: Default::default(),
            default_limits: Default::default(),
            hive_limits: Default::default(),
            after_task: None,
            starting: None,
            hold_deadline: None,
            hive_tool: None,
            hive_tools: Default::default(),
            defaults: None,
            setup: SetupChecks {
                prerequisites: SetupPrerequisites {
                    container_runtime: checking.clone(),
                    hivectl: checking.clone(),
                    github_signin: checking.clone(),
                    claude_signin: checking.clone(),
                },
                consent: checking,
            },
            capabilities: Capabilities::default(),
        }
    }

    /// Get current state.
    pub fn current_state(&self) -> &ForagerState {
        &self.state
    }

    /// Handle a command from a client. Returns the events the command
    /// produced, in order.
    pub async fn handle_command(&mut self, cmd: ServiceCommand) -> Result<Vec<Event>> {
        // Only the variant name, like the arrival line: the payload can
        // hold addresses and names a contributor chose, and this line is
        // written to the shared log the Feedback page sends.
        debug!("Handling command: {}", cmd.name());
        self.outbox.clear();
        // A service that ends while the hive's own relay waits to be stopped
        // does not interrupt the contributor: they chose it.
        let interrupted = matches!(cmd, ServiceCommand::StopForShutdown) && !self.quitting;
        let quit = matches!(
            cmd,
            ServiceCommand::Quit { .. } | ServiceCommand::Exit { .. }
        );
        let lent = self.supervises_own();
        if self.hives_unread() && needs_the_hive(&cmd) {
            return Ok(vec![Self::still_starting_up()]);
        }

        match cmd {
            ServiceCommand::Hello { version, token: _ } => {
                self.handle_hello(version).await?;
            }
            ServiceCommand::GetState => {
                self.broadcast_state().await;
            }
            ServiceCommand::Start => {
                self.handle_start().await?;
            }
            ServiceCommand::Pause => {
                self.handle_pause().await?;
            }
            ServiceCommand::Resume => {
                self.handle_resume().await?;
            }
            ServiceCommand::SetNoNewTasks { enabled } => {
                self.handle_set_no_new_tasks(enabled).await?;
            }
            ServiceCommand::Quit { finish_first } => {
                self.handle_quit(finish_first, None).await?;
            }
            ServiceCommand::ResumeLending => {
                let mut events = Vec::new();
                for name in self.offered() {
                    let plan = if self.joined_hive_name().as_ref() == Some(&name) {
                        self.begin_start().await
                    } else {
                        self.begin_start_named(&name).await
                    };
                    self.run_start_plan(plan).await;
                    events.append(&mut self.outbox);
                }
                self.outbox = events;
            }
            ServiceCommand::StopForShutdown => {
                // What runs now is started again, and what "Start again" still
                // offers or could not offer yet.
                if self.supervises() {
                    let own = self.supervises_own() || self.own_unanswered.is_some();
                    let offered = self.offers_to_resume() || self.hives_unread();
                    if !own && !offered && !self.resuming {
                        self.record_lending(false);
                    }
                    let named = self.named.iter().filter(|entry| !entry.quitting);
                    self.named_to_resume.extend(
                        named.map(|entry| (entry.name.clone(), entry.relay.tool().to_string())),
                    );
                }
                self.handle_quit(false, Some("its service is ending")).await?;
            }
            ServiceCommand::Dismiss { name } => {
                self.forget_ended(&name);
                self.broadcast_state().await;
            }
            ServiceCommand::DismissNotStartedAgain => {
                self.named_to_resume.clear();
                if !self.supervises_own() {
                    self.record_lending(false);
                }
                self.renew_offer();
                self.broadcast_state().await;
            }
            ServiceCommand::KeepContributing => {
                self.handle_keep_contributing(None).await;
            }
            ServiceCommand::Exit {
                finish_first,
                anyway,
            } => {
                self.handle_exit(finish_first, anyway).await?;
            }
            ServiceCommand::UpdateSettings {
                quota_reserve_percent,
                start_at_login,
                skin,
            } => {
                self.handle_update_settings(quota_reserve_percent, start_at_login, skin)
                    .await?;
            }
            ServiceCommand::SetRole { role } => {
                self.handle_set_role(role).await?;
            }
            ServiceCommand::SetModel { hive, model, effort } => {
                self.handle_set_model(hive, model, effort).await?;
            }
            ServiceCommand::SetDefaultModel { model, effort } => {
                self.handle_set_default_model(model, effort).await?;
            }
            ServiceCommand::SetSavedHiveTool { hive, tool } => {
                self.handle_set_saved_hive_tool(hive, tool).await?;
            }
            ServiceCommand::SetTool { hive, tool } => {
                self.handle_set_tool(hive, tool).await?;
            }
            ServiceCommand::SetLimits { hive, limits } => {
                self.handle_set_limits(hive, limits).await?;
            }
            ServiceCommand::SetTaskLimit { tool, limit } => {
                self.handle_set_task_limit(&tool, limit).await?;
            }
            ServiceCommand::SetToolKey { tool, name, key } => {
                let client = self.hive_client();
                let changed =
                    change_tool_key(client, self.tool_keys(), tool, name, Some(key)).await;
                self.tool_key_changed(changed).await;
            }
            ServiceCommand::RemoveToolKey { tool, name } => {
                let changed = change_tool_key(None, self.tool_keys(), tool, name, None).await;
                self.tool_key_changed(changed).await;
            }
            ServiceCommand::SetToolAddress { tool, address } => {
                let changed = change_tool_address(self.tool_keys(), tool, address).await;
                self.tool_key_changed(changed).await;
            }
            ServiceCommand::JoinHive { hub, address, hive } => {
                self.handle_join_hive(hub, address, hive).await?;
            }
            ServiceCommand::AcceptHttp { hive, address } => {
                self.handle_accept_http(hive, address).await?;
            }
            ServiceCommand::GiveConsent { statement } => {
                self.handle_give_consent(statement).await?;
            }
            ServiceCommand::UpdateSetup { checks } => {
                self.state.setup.prerequisites = checks;
                self.broadcast_state().await;
            }
            ServiceCommand::StartNamed { name } => {
                let plan = self.begin_start_named(&name).await;
                self.run_start_plan(plan).await;
            }
            ServiceCommand::PauseNamed { name } => {
                self.handle_pause_named(&name).await?;
            }
            ServiceCommand::ResumeNamed { name } => {
                self.handle_resume_named(&name).await?;
            }
            ServiceCommand::SetNoNewTasksNamed { name, enabled } => {
                self.handle_set_no_new_tasks_named(&name, enabled).await?;
            }
            ServiceCommand::QuitNamed { name, finish_first } => {
                self.handle_quit_named(&name, finish_first).await?;
            }
            ServiceCommand::KeepContributingNamed { name } => {
                self.handle_keep_contributing(Some(&name)).await;
            }
            ServiceCommand::SetRoleNamed { name, role } => {
                self.handle_set_role_named(&name, role).await?;
            }
            ServiceCommand::AddRelay {
                name,
                role,
                model,
                effort,
                tool,
            } => {
                self.handle_add_relay(name, role, model, effort, tool).await?;
            }
            ServiceCommand::EditRelay {
                name,
                role,
                model,
                effort,
                limits,
                copies,
            } => {
                self.handle_edit_relay(name, role, model, effort, limits, copies).await?;
            }
            ServiceCommand::RemoveRelay { name } => {
                self.handle_remove_relay(name).await?;
            }
            ServiceCommand::Shutdown => {
                self.handle_shutdown().await?;
            }
        }
        self.continue_exit();
        // The contributor stopped the hive's own relay, or quits after it ended
        // by itself: a later service does not ask to resume it.
        if (lent || quit) && !interrupted && !self.supervises_own() {
            self.record_lending(false);
        }

        Ok(std::mem::take(&mut self.outbox))
    }

    async fn handle_hello(&mut self, version: u32) -> Result<()> {
        if version != PROTOCOL_VERSION {
            let evt = Event::VersionMismatch {
                min_version: PROTOCOL_VERSION,
                max_version: PROTOCOL_VERSION,
            };
            self.broadcast_event(&evt).await;
            return Ok(());
        }

        // Send hello response with current state
        let hello_event = Event::State(self.state.clone());
        self.broadcast_event(&hello_event).await;
        Ok(())
    }

    /// Whether a relay is supervised: the hive's own or a named one.
    fn supervises(&self) -> bool {
        self.supervises_own() || !self.named.is_empty()
    }

    /// Whether the hive's own relay is supervised. A poll leaves a copy behind.
    fn supervises_own(&self) -> bool {
        self.relay.is_some() || self.relay_backup.is_some()
    }

    /// The relays that ran until a restart, by name, the hive's own first:
    /// "Start again" starts them again.
    pub(super) fn to_resume(&self) -> Vec<String> {
        let own = self.settings.lending_for.clone().filter(|name| {
            !self.supervises_own() && self.joined_hive_name().as_ref() == Some(name)
        });
        own.into_iter().chain(self.named_to_resume.keys().cloned()).collect()
    }

    /// What "Start again" starts: while the window has another reason only the
    /// named ones, because that reason says how the hive's own relay is.
    pub(super) fn offered(&self) -> Vec<String> {
        if self.offers_to_resume() {
            return self.to_resume();
        }
        self.named_to_resume.keys().cloned().collect()
    }

    /// Each of `relays` with all its copies.
    fn with_copies(&self, relays: Vec<String>) -> Vec<String> {
        let with_copies = |relay: String| {
            let all = 1..=self.settings.copies(&relay);
            all.map(move |number| crate::settings::copy_name(&relay, number))
        };
        relays.into_iter().flat_map(with_copies).collect()
    }

    /// "Start again" begins to start [`Self::to_resume`], or has asked for the
    /// last of them. Until then a later service offers the rest again.
    pub(super) fn set_resuming(&mut self, resuming: bool) {
        self.resuming = resuming;
        self.save_named_running();
    }

    /// Why nothing runs after a restart, with what "Start again" starts:
    /// each relay with all its copies.
    fn lending_paused(&self) -> Reason {
        let names = self.with_copies(self.to_resume());
        if names.iter().all(|name| self.joined_hive_name().as_ref() == Some(name)) {
            return Reason::lending_paused_after_restart();
        }
        let own = self.joined_hive_name();
        let shown = |name: &String| crate::settings::shown_name_beside(name, own.as_deref());
        let shown: Vec<_> = names.iter().map(shown).collect();
        Reason::lending_paused_for(&shown)
    }

    /// Whether the window says that lending is paused, or that the agreement is
    /// needed before it can go on.
    fn offers_to_resume(&self) -> bool {
        matches!(
            self.state.reason,
            Some(Reason::LendingPausedAfterRestart { .. } | Reason::ConsentNeeded { .. })
        )
    }

    /// After a change of [`Self::to_resume`]: the window offers the ones that are
    /// left, or nothing any more.
    fn renew_offer(&mut self) {
        if !self.offers_to_resume() {
            return;
        }
        (self.state.mode, self.state.reason) = if self.to_resume().is_empty() {
            (Mode::Idle, None)
        } else if self.state.setup.consent == CheckResult::Ok {
            (Mode::NeedsAttention, Some(self.lending_paused()))
        } else {
            (Mode::NeedsAttention, Some(Reason::consent_needed()))
        };
    }

    /// Let go of the relays that did not stop, because the contributor quits
    /// anyway, and save their names, so the next service stops them instead
    /// of going on with them.
    fn leave_behind(&mut self) {
        let own = self.relay.take().map(|relay| relay.profile().to_string());
        let named = self.named.drain(..).map(|entry| entry.name);
        let left: Vec<String> = own.into_iter().chain(named).collect();
        if !left.is_empty() {
            warn!("Quitting although a relay could not be stopped; it may still take work");
            self.leave_running(left);
        }
    }

    /// The contributor stops every relay. One that hivectl did not answer about
    /// is stopped as soon as it is found, by this service or the next one.
    fn quit_unanswered(&mut self) {
        let named = self.named_unanswered.keys().cloned();
        let left: Vec<String> = named.chain(self.own_unanswered.clone()).collect();
        if !left.is_empty() {
            self.leave_running(left);
        }
    }

    /// Add `names` to the relays the contributor quit that still run.
    pub(super) fn leave_running(&mut self, names: Vec<String>) {
        let mut left = self.left_running();
        left.extend(names.into_iter().filter(|name| !self.settings.left_running.contains(name)));
        self.set_left_running(left);
    }

    /// The relay `name` stopped after all: the next service leaves it alone.
    fn no_longer_left_running(&mut self, name: &str) {
        let mut left = self.left_running();
        left.retain(|other| other != name);
        if left != self.settings.left_running {
            self.set_left_running(left);
        }
    }

    /// The hive's own relay of a lost service, when hivectl gave no answer
    /// about it yet.
    pub(super) fn own_unanswered(&self) -> Option<(Arc<dyn Hive>, String)> {
        let name = self.own_unanswered.clone().filter(|_| self.relay.is_none())?;
        Some((self.hive_client.clone()?, name))
    }

    /// The hive's own relay of a lost service does not run any more.
    pub(super) fn own_has_ended(&mut self) {
        self.own_unanswered = None;
    }

    /// The relays an earlier service left running when the contributor quit.
    pub fn left_running(&self) -> Vec<String> {
        self.settings.left_running.clone()
    }

    /// Save which relays the contributor quit are still running.
    pub fn set_left_running(&mut self, left: Vec<String>) {
        self.settings.left_running = left;
        if let Err(e) = self.save_settings() {
            warn!("Cannot save which relays are still running: {}", e);
        }
    }

    /// The named relays that ran when an earlier service was lost, each with
    /// its AI tool, and what supervising them again needs.
    pub(super) fn begin_adopt_named(&self) -> Option<(Arc<dyn Hive>, u8, BTreeMap<String, String>)> {
        let client = self.hive_client.clone()?;
        let running = if self.named_looked_for {
            self.named_unanswered.clone()
        } else {
            self.settings.named_running.clone()
        };
        if self.named_looked_for && running.is_empty() {
            return None;
        }
        Some((client, self.settings.quota_reserve_percent, running))
    }

    /// Supervise `found`, the named relays that still run. One found while the
    /// service ends is stopped, as [`Self::finish_adopt`] does, and so is one
    /// the contributor quit. A copy above the chosen number stops after its
    /// task. Returns the events to publish.
    pub(super) async fn finish_adopt_named(
        &mut self,
        (found, unanswered): (Vec<(Relay, Observation)>, BTreeMap<String, String>),
    ) -> Vec<Event> {
        self.outbox.clear();
        let mut ended = if self.named_looked_for {
            std::mem::take(&mut self.named_unanswered)
        } else {
            self.settings.named_running.clone()
        };
        self.named_looked_for = true;
        self.named_unanswered = unanswered;
        let ending = self.leaving || self.shutdown_signalled();
        for (relay, observation) in found {
            let name = relay.profile().to_string();
            info!("relay {name}: found running, supervised again");
            self.record_named_start(relay, observation).await;
            let quit = self.settings.left_running.contains(&name);
            if ending || quit {
                if let Some(client) = self.hive_client.clone() {
                    let why = if quit { "it was quit before" } else { "its service is ending" };
                    log_stop_asked(Some(&name), Some(why), HANDS_BACK);
                    self.finish_named_quit(self.named.len() - 1, &client).await;
                }
            } else if self.is_taken_away(&name) {
                // That it was drained for a smaller number is not saved.
                if let Err(e) = self.handle_quit_named(&name, true).await {
                    warn!("Cannot stop the relay {name} after its task: {}", e);
                }
            }
        }
        if self.leaving {
            self.quit_unanswered();
            self.leave_behind();
        } else {
            ended.retain(|name, _| {
                !self.named_unanswered.contains_key(name)
                    && !self.settings.left_running.contains(name)
                    && self.named.iter().all(|entry| entry.name != *name)
            });
            // A copy comes back with its relay. When that runs already, the page
            // says there that the copy ended.
            ended.retain(|name, _| {
                let Some((relay, _)) = crate::settings::copy_of(name) else { return true };
                if self.lends(relay) {
                    self.miss_copy(name, &Reason::relay_stopped());
                }
                false
            });
            self.named_to_resume.append(&mut ended);
        }
        let idle = self.state.mode == Mode::Idle && self.state.hive.is_some();
        if idle && !self.supervises_own() && !self.named_to_resume.is_empty() {
            self.state.reason = Some(Reason::lending_paused_after_restart());
        }
        self.renew_offer();
        self.broadcast_state().await;
        std::mem::take(&mut self.outbox)
    }

    /// Save which named relays run or start, for a service started after this one
    /// is lost. A quit empties the list, because it stops them. It also has the
    /// ones that "Start again" offers: a later service offers them too, until the
    /// contributor decides.
    fn save_named_running(&mut self) {
        // One the contributor quit is on the list of those to stop instead.
        let mut running = self.named_unanswered.clone();
        running.retain(|name, _| !self.settings.left_running.contains(name));
        let named = self.named.iter();
        running.extend(named.map(|entry| (entry.name.clone(), entry.relay.tool().to_string())));
        running.extend(self.named_to_resume.clone());
        running.extend(self.named_starting.clone());
        if !self.named_looked_for || running == self.settings.named_running {
            return;
        }
        self.settings.named_running = running;
        if let Err(e) = self.save_settings() {
            warn!("Cannot save which named relays run: {}", e);
        }
    }

    /// Save whether Forager lends to its hive, for a service started later. A
    /// relay it supervises is no longer one that was left running.
    fn record_lending(&mut self, lending: bool) {
        let hive = self.state.hive.as_ref().filter(|_| lending);
        let lending_for = hive.map(|hive| hive.hive_name.clone());
        let mut left = self.settings.left_running.clone();
        left.retain(|name| {
            self.relay.as_ref().is_none_or(|relay| relay.profile() != name)
                && self.named.iter().all(|entry| entry.name != *name)
        });
        if self.settings.lending_for == lending_for && self.settings.left_running == left {
            return;
        }
        self.settings.lending_for = lending_for;
        self.settings.left_running = left;
        if let Err(e) = self.save_settings() {
            warn!("Cannot save whether Forager is lending: {}", e);
        }
    }

    /// Save which hive the contributor chose, for a service started later.
    fn record_chosen_hive(&mut self, hive: &str) {
        if self.settings.chosen_hive.as_deref() == Some(hive) {
            return;
        }
        self.settings.chosen_hive = Some(hive.to_string());
        // Those are relays of the hive before.
        self.state.ended.clear();
        if let Err(e) = self.save_settings() {
            warn!("Cannot save which hive is chosen: {}", e);
        }
    }

    async fn handle_start(&mut self) -> Result<()> {
        let plan = self.begin_start().await;
        self.run_start_plan(plan).await;
        Ok(())
    }

    /// [`Self::gates`] for the hive's own relay, which may be running: then it
    /// goes back to work after a pause or a drain.
    fn start_gates(&self, tool: &str) -> Option<(&'static str, String)> {
        self.gates(tool, self.relay.is_some())
    }

    /// Why Start is refused before any relay is asked for: a missing
    /// prerequisite, no hive, or missing consent. `None` when starting may
    /// go ahead. The same gates hold for the hive's own relay and a named
    /// one: both run tasks under the contributor's login. `tool` is the AI
    /// tool that relay runs. One that `runs` shows that the setup works; a
    /// service that was started again has no checks of it yet. It goes on with
    /// the key it was started with.
    fn gates(&self, tool: &str, runs: bool) -> Option<(&'static str, String)> {
        // A relay started now would outlive the service.
        if self.leaving {
            return Some(("QUITTING", "Forager is quitting".into()));
        }
        let setup = &self.state.setup;
        let checks = &setup.prerequisites;
        let missing = [
            ("Container runtime", &checks.container_runtime),
            ("hivectl", &checks.hivectl),
            ("GitHub sign-in", &checks.github_signin),
            ("Claude Code sign-in", &checks.claude_signin),
        ]
        .into_iter()
        // Claude Code's sign-in is only asked for when it is the tool lent.
        .filter(|(name, _)| *name != "Claude Code sign-in" || tool == DEFAULT_TOOL)
        .find_map(|(name, result)| match result {
            CheckResult::Missing { fix } => Some(format!("{name}: {fix}")),
            CheckResult::Ok => None,
        });

        if let Some(text) = missing.filter(|_| !runs) {
            Some(("SETUP_INCOMPLETE", text))
        } else if self.hives_unread() {
            Some(("START_IN_PROGRESS", STILL_STARTING_UP.into()))
        } else if self.state.hive.is_none() {
            Some(("NO_HIVE", "No hive joined".into()))
        } else if let Some(refusal) = self.no_agreement() {
            Some(refusal)
        } else if let Some(text) = self.hive_on_this_computer(tool) {
            Some(("ADDRESS_REFUSED", text))
        } else {
            let hive = self.state.hive.as_ref()?;
            self.http_not_accepted(&hive.hive_name, &hive.hub_url)
                .or_else(|| {
                    let missing = self.missing_in_preferences(tool).filter(|_| !runs);
                    missing.map(|text| ("TOOL_KEY_NEEDED", text.into()))
                })
        }
    }

    /// The refusal to begin or continue work while the consent statement is not
    /// agreed to. A relay that is found running waits for it with a paused task.
    fn no_agreement(&self) -> Option<(&'static str, String)> {
        let missing = self.state.setup.consent != CheckResult::Ok;
        missing.then(|| ("CONSENT_NEEDED", "Consent required before starting work".into()))
    }

    /// What to say when hivectl has the joined hive at `localhost`. Its relay
    /// would run and never reach it. Only Pi's container has this computer's
    /// network.
    fn hive_on_this_computer(&self, tool: &str) -> Option<String> {
        let hive = self.state.hive.as_ref().filter(|_| tool != "pi")?;
        let e = HiveAddress::parse(&hive.hub_url).ok()?.refuse_this_computer().err()?;
        Some(format!(
            "{e} Run hivectl hives remove {} in a terminal, then join the hive by that address.",
            hive.hive_name
        ))
    }

    /// The refusal to connect to `hive` when its `address` is without
    /// encryption and the contributor has not accepted that.
    fn http_not_accepted(&self, hive: &str, address: &str) -> Option<(&'static str, String)> {
        (!self.settings.may_connect(hive, address)).then(|| {
            (
                "HTTP_NOT_ACCEPTED",
                format!("The address of {hive} starts with http://, so the connection is not encrypted. Accept that on the Hives page first"),
            )
        })
    }

    /// Why `hive` cannot be joined at its address, if it cannot: the relay
    /// could not reach it there, or it is without encryption and the
    /// contributor has not accepted that. Asked before the join sends anything.
    pub fn address_refusal(&self, hub: &str, address: Option<&str>, hive: &str) -> Option<Event> {
        let address = address.unwrap_or(hub);
        let (code, text) = match HiveAddress::parse(address) {
            // hivectl says what is wrong with an encrypted one.
            Err(_) if self.settings.may_connect(hive, address) => return None,
            Err(e) => ("ADDRESS_REFUSED", e.to_string()),
            Ok(read) => match read.refuse_this_computer() {
                Err(e) => ("ADDRESS_REFUSED", e.to_string()),
                Ok(()) => self.http_not_accepted(hive, address)?,
            },
        };
        Some(Event::Error {
            code: code.to_string(),
            text,
        })
    }

    /// Take over the address hivectl has for the joined hive now, which can
    /// be changed with hivectl while the service runs.
    pub fn follow_address(&mut self, profiles: &[crate::hive::JoinedHive]) {
        let Some(hive) = &mut self.state.hive else { return };
        let same = |p: &&crate::hive::JoinedHive| p.name.eq_ignore_ascii_case(&hive.hive_name);
        match profiles.iter().find(same) {
            Some(profile) if !profile.hub.is_empty() => hive.hub_url = profile.hub.clone(),
            _ => return,
        }
        self.show_http();
    }

    /// Put in the state whether the joined hive still needs its unencrypted
    /// address accepted, and which hives have it accepted.
    fn show_http(&mut self) {
        let hive = self.state.hive.as_ref();
        self.state.http_unaccepted =
            hive.is_some_and(|hive| !self.settings.may_connect(&hive.hive_name, &hive.hub_url));
        self.state.http_accepted = self.settings.http_accepted.clone();
    }

    /// Run Start's checks and say what is left to do. Refusals (no setup, no
    /// hive, no consent) are answered here; starting the relay is not.
    pub async fn begin_start(&mut self) -> StartPlan {
        let plan = self.plan_start().await;
        log_start_plan(None, &plan);
        plan
    }

    async fn plan_start(&mut self) -> StartPlan {
        self.outbox.clear();
        if let Some((code, text)) = self.start_gates(self.tool()) {
            self.outbox.push(Event::Error {
                code: code.into(),
                text,
            });
            return StartPlan::Done(std::mem::take(&mut self.outbox));
        }
        // Starting work takes back a quit of Forager that waits.
        self.exiting = false;
        if self.hive_client.is_some() && self.relay.is_none() {
            // A named relay's start may be in flight outside the lock: the
            // own relay's would take over its marker and the two starts'
            // outcomes would be recorded against the wrong relays.
            if let Some(error) = self.start_in_progress() {
                self.outbox.push(error);
                return StartPlan::Done(std::mem::take(&mut self.outbox));
            }
        }
        if let (Some(client), None) = (self.hive_client.clone(), self.relay.as_ref()) {
            let profile = self
                .state
                .hive
                .as_ref()
                .map(|h| h.hive_name.clone())
                .unwrap_or_default();
            self.starting = Some(StartKind::Own);
            // As for a named one: hivectl goes on when the service is lost.
            self.lent_before = self.settings.lending_for.is_some();
            self.record_lending(true);
            // The relay is saved under the hive's profile name, and so is
            // the role the contributor chose for it.
            let role = self.settings.relay_role(&profile).map(str::to_string);
            // Its model and effort go with it: the hive's own, or else the
            // defaults. Without a model the relay is given neither.
            let model = self.settings.model_for(&profile);
            return StartPlan::Relay {
                client: self.with_limits(client, &profile),
                profile,
                reserve: self.settings.quota_reserve_percent,
                role,
                tool: self.tool().to_string(),
                model,
                max_new_tasks: self.settings.max_new_tasks(self.tool()),
            };
        }
        // A relay Forager already supervises goes back to work: continue
        // the task a pause froze, release the contributor's drain, so it
        // takes tasks again.
        self.resume_relay().await;
        if !self.release_relay().await && self.state.mode == Mode::Draining {
            // The relay is still drained: the window keeps showing that,
            // and turning "no new tasks" off again tries the release again.
            return StartPlan::Done(std::mem::take(&mut self.outbox));
        }
        self.before_no_new_tasks = None;
        self.quitting = false;
        let has_task = self.relay.is_none() || self.state.works();
        back_to_work(&mut self.state.mode, &mut self.state.reason, has_task);
        self.state.hold_deadline = None;
        // A resume that failed leaves the task frozen: keep the hand-back
        // timer running, so the task still goes back before the hold limit.
        if !self.relay.as_ref().is_some_and(Relay::is_paused) {
            self.paused_at = None;
        }
        if self.relay.is_some() {
            self.record_lending(true);
        }
        self.broadcast_state().await;
        StartPlan::Done(std::mem::take(&mut self.outbox))
    }

    /// [`Self::begin_start`] for the relay saved as `name`: the same gates,
    /// then either a start plan for it or — when it is already supervised —
    /// the same going back to work the hive's own relay gets. A relay
    /// Forager does not know is started the way hivectl would, so a name
    /// that was never added says so when hivectl refuses it.
    pub async fn begin_start_named(&mut self, name: &str) -> StartPlan {
        let plan = self.plan_start_named(name).await;
        log_start_plan(Some(name), &plan);
        plan
    }

    async fn plan_start_named(&mut self, name: &str) -> StartPlan {
        self.outbox.clear();
        let tool = match self.named_relay_tool(name).await {
            Ok(tool) => tool,
            Err(error) => {
                self.outbox.push(error);
                return StartPlan::Done(std::mem::take(&mut self.outbox));
            }
        };
        if let Some((code, text)) = self.gates(&tool, false) {
            self.outbox.push(Event::Error {
                code: code.into(),
                text,
            });
            return StartPlan::Done(std::mem::take(&mut self.outbox));
        }
        if let Some(error) = self.start_in_progress() {
            self.outbox.push(error);
            return StartPlan::Done(std::mem::take(&mut self.outbox));
        }
        // The name travels to hivectl as an argument: it gets the same
        // rules a role name gets, as in AddRelay.
        let Some(name) = self.checked_relay_name(name) else {
            return StartPlan::Done(std::mem::take(&mut self.outbox));
        };
        let name = name.as_str();
        // The hive's own relay is started by `Start` without a name;
        // naming it here would start it a second time beside the
        // supervised one.
        if self
            .state
            .hive
            .as_ref()
            .is_some_and(|h| h.hive_name.eq_ignore_ascii_case(name))
        {
            self.outbox.push(Event::Error {
                code: "RELAY_EXISTS".to_string(),
                text: format!(
                    "The hive's own relay already runs under the name {name}; start it without naming a relay"
                ),
            });
            return StartPlan::Done(std::mem::take(&mut self.outbox));
        }
        // A copy runs beside its relay only: one that was asked for before a
        // stop must not come after it.
        let base = crate::settings::copy_of(name).map(|(relay, _)| relay.to_string());
        let supervised = self.named.iter().any(|entry| entry.name == name);
        if let Some(relay) = base.as_deref().filter(|relay| !supervised && !self.lends(relay)) {
            self.outbox.push(Self::no_relay_error(relay));
            return StartPlan::Done(std::mem::take(&mut self.outbox));
        }
        // Nor does one start that a smaller number has taken away since.
        if !supervised && self.is_taken_away(name) {
            self.outbox.push(Self::no_relay_error(name));
            return StartPlan::Done(std::mem::take(&mut self.outbox));
        }
        // As in `begin_start`. A start that is refused leaves the quit as it is.
        self.exiting = false;
        if let Some(position) = self.named.iter().position(|entry| entry.name == name) {
            // A relay Forager already supervises goes back to work: continue
            // the task a pause froze, release the contributor's drain, so it
            // takes tasks again.
            self.resume_named(position).await;
            if !self.release_named(position).await
                && self.named[position].view.mode == Mode::Draining
            {
                // The relay is still drained: the window keeps showing that,
                // and turning "no new tasks" off again tries the release
                // again.
                return StartPlan::Done(std::mem::take(&mut self.outbox));
            }
            let entry = &mut self.named[position];
            entry.quitting = false;
            entry.before_no_new_tasks = None;
            let has_task = entry.view.works();
            back_to_work(&mut entry.view.mode, &mut entry.view.reason, has_task);
            // A resume that failed leaves the task frozen: keep the
            // hand-back timer running, so the task still goes back before
            // the hold limit.
            if !entry.relay.is_paused() {
                entry.paused_at = None;
            }
            self.broadcast_state().await;
            return StartPlan::Done(std::mem::take(&mut self.outbox));
        }
        let Some(client) = self.hive_client.clone() else {
            self.outbox.push(Event::Error {
                code: "NO_HIVE".to_string(),
                text: "Join a hive before starting its relays".to_string(),
            });
            return StartPlan::Done(std::mem::take(&mut self.outbox));
        };
        self.starting = Some(StartKind::Named);
        self.named_starting = Some((name.to_string(), tool.clone()));
        self.save_named_running();
        // The role is kept per relay name, so this one carries its own. A copy
        // has all of its relay's.
        let saved = base.as_deref().unwrap_or(name);
        let role = self.settings.relay_role(saved).map(str::to_string);
        // The model and effort saved for it go with it too, as the hive's
        // own relay's do.
        let model = if self.is_own(saved) {
            self.settings.model_for(saved)
        } else {
            self.settings.relay_model_for(saved, &tool).cloned()
        };
        StartPlan::Relay {
            client: self.with_limits(client, name),
            profile: name.to_string(),
            reserve: self.settings.quota_reserve_percent,
            role,
            max_new_tasks: self.settings.max_new_tasks(&tool),
            tool,
            model,
        }
    }

    /// `client`, which starts the relay `relay` of the joined hive with the
    /// limits saved for it: its own, or else the hive's. Keeps them for the
    /// window, because a running relay does not follow a later change.
    fn with_limits(&mut self, client: Arc<dyn Hive>, relay: &str) -> Arc<dyn Hive> {
        let hive = self.state.hive.as_ref().map_or("", |h| h.hive_name.as_str());
        let saved =
            crate::settings::copy_beside(relay, Some(hive)).map_or(relay, |(relay, _)| relay);
        let limits = self.settings.limits_for_relay(hive, saved);
        self.state.started_limits.insert(relay.to_lowercase(), limits);
        client.with_limits(limits).unwrap_or(client)
    }

    /// The AI tool the named relay `name` runs: the one it runs already, or
    /// the one hivectl has saved for it, which hivectl starts whatever Forager
    /// asks for. Refused when Forager cannot lend that tool, or cannot read
    /// which one it is.
    async fn named_relay_tool(&self, name: &str) -> std::result::Result<String, Event> {
        if let Some(entry) = self.named.iter().find(|entry| entry.name == name) {
            return Ok(entry.relay.tool().to_string());
        }
        let name = crate::settings::copy_of(name).map_or(name, |(relay, _)| relay);
        if self.is_own(name) {
            return Ok(self.state.tool.clone());
        }
        let Some(client) = self.hive_client.clone() else {
            return Ok(DEFAULT_TOOL.to_string());
        };
        let refused = |text: String| Event::Error {
            code: "RELAY_START_FAILED".to_string(),
            text: format!("Cannot read which AI tool {name} runs: {text}"),
        };
        let hives = tokio::task::spawn_blocking(move || client.joined_hives())
            .await
            .map_err(|e| refused(e.to_string()))?
            .map_err(|e| refused(e.to_string()))?;
        // An older hivectl does not say which tool it has saved.
        let saved = hives.iter().find_map(|hive| hive.relay_tool(name));
        let saved = self.settings.relay_tool(name, saved.unwrap_or(DEFAULT_TOOL));
        match tools::find(saved) {
            Some(tool) => Ok(tool.name.to_string()),
            None => Err(unknown_tool(saved)),
        }
    }

    /// Show that the relay start under way takes longer than usual. Returns
    /// the events to publish.
    pub(super) async fn show_slow_start(&mut self, starting: StartingRelay) -> Vec<Event> {
        self.outbox.clear();
        if self.starting.is_some() && self.state.starting.as_ref() != Some(&starting) {
            self.state.starting = Some(starting);
            self.broadcast_state().await;
        }
        std::mem::take(&mut self.outbox)
    }

    /// The hive's own relay did not start: `lending_for` is as it was before.
    fn own_did_not_start(&mut self) {
        if !self.lent_before {
            self.record_lending(false);
        }
    }

    /// Record a start the contributor cancelled and whose relay is stopped:
    /// nothing runs, and nothing is wrong. Returns the events to publish.
    pub(super) async fn finish_cancelled_start(&mut self) -> Vec<Event> {
        self.outbox.clear();
        self.state.starting = None;
        self.named_starting = None;
        if self.starting.take() == Some(StartKind::Own) {
            self.own_did_not_start();
            self.state.mode = Mode::Idle;
            // The reason a stopped relay has; without one there is none.
            self.state.reason = self.state.relay.is_some().then(Reason::no_work);
        }
        self.broadcast_state().await;
        self.outbox.push(Event::Error {
            code: "START_CANCELLED".to_string(),
            text: "The start was cancelled.".to_string(),
        });
        std::mem::take(&mut self.outbox)
    }

    /// Supervise the relay of a start that was given up and that did not stop:
    /// hivectl may still bring it up. It is shown with the warning of any relay
    /// that did not stop, and can be stopped again. Returns the events to
    /// publish.
    pub(super) async fn keep_unstopped(&mut self, relay: Relay, named: bool) -> Vec<Event> {
        self.outbox.clear();
        let view = RelayView {
            hive_name: self.joined_hive_name().unwrap_or_default(),
            status: RelayStatus::Starting,
            isolation: String::new(),
            version: String::new(),
            role: relay.role().map(str::to_string),
            model: None,
            tasks: None,
            beside: Vec::new(),
        };
        if named {
            let name = relay.profile().to_string();
            self.named.retain(|entry| entry.name != name);
            self.named.push(NamedRelay {
                name: name.clone(),
                backup: None,
                paused_at: None,
                hold_deadline: None,
                quitting: false,
                before_no_new_tasks: None,
                poll_failures: 0,
                view: RelaySummary {
                    name,
                    mode: Mode::NeedsAttention,
                    reason: Some(Reason::relay_stop_failed("Stop")),
                    role: view.role.clone(),
                    relay: Some(view),
                    task: None,
                    quota: None,
                    after_task: None,
                },
                relay,
            });
        } else {
            self.relay = Some(relay);
            self.state.relay = Some(view);
            self.state.mode = Mode::NeedsAttention;
            self.state.reason = Some(Reason::relay_stop_failed("Stop contributing"));
        }
        self.broadcast_state().await;
        std::mem::take(&mut self.outbox)
    }

    /// Whether the relay a start was for is supervised: the one saved as
    /// `name` when it is a named relay, else the hive's own, which a poll
    /// may have out of the machine.
    pub(super) fn supervises_started(&self, name: &str, named: bool) -> bool {
        if named {
            self.named.iter().any(|entry| entry.name == name)
        } else {
            self.relay.is_some() || self.relay_backup.is_some()
        }
    }

    /// The contributor cancelled the slow start of the hive's own relay with
    /// a named quit, and that start was all there was to stop: a later service
    /// must not ask to resume it. A shutdown cancels starts too, but the contributor
    /// did not stop the relay, so it keeps `lending_for` — which is why this
    /// is not part of [`Self::finish_cancelled_start`].
    pub(super) fn quit_cancelled_own_start(&mut self) {
        if !self.supervises_own() {
            self.record_lending(false);
        }
    }

    /// Record the outcome of the relay start [`Self::begin_start`] asked
    /// for. A refusal (hive too old, no container, unreadable quota) leaves
    /// no relay running and says why. Returns the events to publish.
    pub async fn finish_start(
        &mut self,
        started: Result<Result<(Relay, Observation), Reason>, tokio::task::JoinError>,
    ) -> Vec<Event> {
        self.outbox.clear();
        // The start may have read what is left on a key.
        self.show_tool_keys();
        // Which relay the start was for, as `begin_start` or
        // `begin_start_named` recorded it.
        let is_own = self.starting.take().is_none_or(|kind| kind == StartKind::Own);
        let was_slow = self.state.starting.take().is_some();
        self.named_starting = None;
        if is_own && !matches!(started, Ok(Ok(_))) {
            self.own_did_not_start();
        }
        match started {
            Ok(Ok((relay, observation))) => {
                let of = of_relay((!is_own).then_some(relay.profile()));
                info!("relay start{of}: done");
                if relay.was_found() {
                    self.state.started_limits.remove(&relay.profile().to_lowercase());
                }
                if is_own {
                    self.install_relay(relay, observation).await;
                } else {
                    self.record_named_start(relay, observation).await;
                    self.broadcast_state().await;
                }
                // `lending_for` is about the hive's own relay alone. The call
                // also takes a named one off the relays that were left running.
                self.record_lending(is_own || self.settings.lending_for.is_some());
            }
            Ok(Err(reason)) => {
                warn!("relay start refused: {}", reason.code());
                if is_own {
                    // The hive's own relay is the one the window's single
                    // status is about: its refusal is the window's state.
                    self.refuse_start(reason).await;
                } else {
                    // A named relay's refusal leaves the rest — the hive's
                    // own relay included — as it was; the error alone says
                    // what did not start, and why.
                    let text = match reason.action() {
                        Some(action) => format!("{}. {action}", reason.text()),
                        None => reason.text().to_string(),
                    };
                    self.outbox.push(Event::Error { code: reason.code().to_string(), text });
                    if was_slow {
                        self.broadcast_state().await;
                    }
                }
            }
            Err(e) => {
                self.outbox.push(Event::Error {
                    code: "RELAY_START_FAILED".to_string(),
                    text: e.to_string(),
                });
                if was_slow {
                    self.broadcast_state().await;
                }
            }
        }
        self.save_named_running();
        self.announce_expired_login();
        std::mem::take(&mut self.outbox)
    }

    /// A relay that was refused or stopped: the window needs attention and
    /// says why.
    async fn refuse_start(&mut self, reason: Reason) {
        self.state.mode = Mode::NeedsAttention;
        let error = Event::Error {
            code: reason.code().to_string(),
            text: reason.text().to_string(),
        };
        self.state.reason = Some(reason);
        self.broadcast_state().await;
        self.outbox.push(error);
    }

    /// Supervise `relay` from its first `observation`, whether Start
    /// started it or adopted one that already ran. An adopted relay may
    /// come back paused, or drained — by the contributor's choice, or by
    /// the quota hold Forager keeps — from before the service was lost;
    /// the holds are kept and shown.
    async fn install_relay(&mut self, mut relay: Relay, observation: Observation) {
        // The reserve may have changed while the relay started.
        relay.set_reserve_percent(self.settings.quota_reserve_percent);
        let drained = relay.contributor_held() && !relay.is_paused();
        self.relay = Some(relay);
        self.own_unanswered = None;
        self.quitting = false;
        self.before_no_new_tasks = None;
        self.state.mode = Mode::Working;
        if drained {
            // The window shows the contributor's "no new tasks", which
            // "No new tasks" off releases.
            self.before_no_new_tasks = Some((Mode::Idle, None));
            self.state.mode = Mode::Draining;
            self.state.reason = Some(Reason::no_work());
        }
        self.paused_at = None;
        let has_deadline = observation.hold_deadline.is_some();
        self.apply_observation(observation);
        // A relay that comes back paused was paused at an unknown time:
        // with a hold deadline the hand-back timer follows it; without one
        // the pause may already be near the hive's lease, so the task goes
        // back at the next poll.
        if self.relay.as_ref().is_some_and(Relay::is_paused) {
            let now = (self.clock)();
            self.paused_at = Some(if has_deadline {
                now
            } else {
                now.checked_sub(relay::UNHELD_PAUSE_LIMIT).unwrap_or(now)
            });
        }
        self.broadcast_state().await;
    }

    /// Record a named relay [`Self::begin_start_named`] started, replacing
    /// whatever the entry held and showing the relay's first observation.
    async fn record_named_start(&mut self, mut relay: Relay, observation: Observation) {
        // As in `install_relay`: the reserve may have changed meanwhile.
        relay.set_reserve_percent(self.settings.quota_reserve_percent);
        self.named_looked_for = true;
        let name = relay.profile().to_string();
        self.named_unanswered.remove(&name);
        self.named_to_resume.remove(&name);
        self.renew_offer();
        // As in `install_relay`: one that was found running may be drained by
        // the contributor, or paused since an unknown time.
        let drained = relay.contributor_held() && !relay.is_paused();
        let paused_at = relay.is_paused().then(|| {
            let now = (self.clock)();
            match observation.hold_deadline {
                Some(_) => now,
                None => now.checked_sub(relay::UNHELD_PAUSE_LIMIT).unwrap_or(now),
            }
        });
        let view = RelaySummary {
            name: name.clone(),
            mode: if drained { Mode::Draining } else { observation.mode },
            reason: if drained { Some(Reason::no_work()) } else { observation.reason },
            relay: Some(observation.relay),
            task: observation.task,
            quota: observation.quota,
            role: relay.role().map(str::to_string),
            after_task: None,
        };
        let hold_deadline = observation.hold_deadline;
        self.named.retain(|entry| entry.name != name);
        self.named.push(NamedRelay {
            name,
            relay,
            backup: None,
            paused_at,
            hold_deadline,
            quitting: false,
            before_no_new_tasks: drained.then_some((Mode::Idle, None)),
            poll_failures: 0,
            view,
        });
    }

    /// Run the relay start `plan` asks for and record its outcome, the way
    /// a Start handled inside one command does (Resume, "no new tasks"
    /// turned off). The window's own Start runs this part outside the state
    /// lock, in the service runtime's `Shared::start`.
    async fn run_start_plan(&mut self, plan: StartPlan) {
        match plan {
            // The refusal, or the plain change to Working, is in the events.
            StartPlan::Done(events) => self.outbox.extend(events),
            StartPlan::Relay {
                client,
                profile,
                reserve,
                role,
                tool,
                model,
                max_new_tasks,
            } => {
                let started =
                    start_relay(client, profile, reserve, role, tool, model, max_new_tasks).await;
                let events = self.finish_start(started).await;
                self.outbox.extend(events);
            }
        }
    }

    /// Take what adopting a relay hivectl already runs needs. The adoption
    /// runs hivectl outside the state lock, the way a relay start does, and
    /// is guarded the same way: commands that would change what the relay
    /// does are refused here meanwhile, so a quit or "no new tasks" is not
    /// overridden by the adopted relay. The service runtime lets them, and a
    /// Start, wait for the adoption first, so they act on the adopted relay.
    /// Returns the client, the quota reserve and the AI tool, which
    /// cannot change meanwhile. Nothing is taken when a relay is supervised
    /// already.
    pub fn begin_adopt(&mut self) -> Option<(Arc<dyn Hive>, u8, String)> {
        if self.relay.is_some() || self.starting.is_some() {
            return None;
        }
        let client = self.hive_client.clone()?;
        self.starting = Some(StartKind::Adoption);
        let tool = self.tool().to_string();
        Some((client, self.settings.quota_reserve_percent, tool))
    }

    /// Whether the service was asked to stop while this machine could not
    /// act on it. The quit a graceful shutdown sends before the signal is
    /// refused by the adoption's own window, so the adoption asks this
    /// when its hivectl read is done: a relay found after the signal is
    /// stopped — the way that quit would have — instead of supervised by
    /// a service that is leaving, which would run it unsupervised.
    fn shutdown_signalled(&mut self) -> bool {
        self.signalled |= matches!(
            self.shutdown_rx.try_recv(),
            Ok(())
                | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_))
        );
        self.signalled
    }

    /// Record a relay adopted at service startup: it is supervised again,
    /// so polls, quota checks and pause deadlines resume, and the hive its
    /// profile belongs to is the hive the window shows, so choosing
    /// another hive stops it like any relay. Adoption only supervises a
    /// relay that already runs — it does not begin work, so it needs no
    /// consent of its own. Nothing changes when no relay was running. A
    /// relay whose adoption failed was stopped, so the window says why
    /// nothing runs. A relay found after the service was asked to stop, or
    /// after the contributor quit Forager, is stopped too, not supervised:
    /// the quit the shutdown sent was refused
    /// by the adoption's window, and the process it leaves behind would
    /// run it unsupervised. Returns the events to publish.
    pub async fn finish_adopt(
        &mut self,
        adopted: Result<Result<Option<AdoptedRelay>, Reason>, tokio::task::JoinError>,
    ) -> Vec<Event> {
        self.outbox.clear();
        self.starting = None;
        // Forager lent when it was lost, and there is no relay: the next check
        // finds out whether it has ended or hivectl could not say.
        if !matches!(adopted, Ok(Ok(Some(_)))) && self.own_unanswered.is_none() {
            self.own_unanswered = self.settings.lending_for.clone();
        }
        match adopted {
            Ok(Ok(Some(adopted))) => {
                if self.leaving || self.shutdown_signalled() {
                    if let Some(client) = self.hive_client.clone() {
                        log_stop_asked(None, Some("its service is ending"), HANDS_BACK);
                        self.finish_quit(adopted.relay, client).await;
                    }
                    if self.leaving {
                        self.leave_behind();
                    }
                    self.broadcast_state().await;
                } else {
                    let was_quit = self
                        .settings
                        .left_running
                        .iter()
                        .any(|name| name == adopted.relay.profile());
                    self.adopt_found(adopted).await;
                    if self.relay.is_some() {
                        // Until the contributor starts it again, one that
                        // was quit does not count as lending.
                        self.record_lending(!was_quit);
                        if was_quit {
                            self.still_running_after_quit().await;
                        }
                    }
                }
            }
            // Nothing runs that Forager could supervise: the window stays
            // as it was, and a later Start begins from a clean slate.
            Ok(Ok(None)) => {}
            Ok(Err(reason)) => self.refuse_start(reason).await,
            Err(e) => self.outbox.push(Event::Error {
                code: "RELAY_START_FAILED".to_string(),
                text: e.to_string(),
            }),
        }
        if self.leaving {
            self.quit_unanswered();
        }
        self.announce_expired_login();
        std::mem::take(&mut self.outbox)
    }

    /// The contributor quit this relay, and it did not stop then or now. It
    /// is supervised, so that its quota is watched, but not shown as if the
    /// contributor had started it.
    async fn still_running_after_quit(&mut self) {
        self.state.mode = Mode::NeedsAttention;
        self.state.reason = Some(Reason::relay_stop_failed("Stop contributing"));
        self.broadcast_state().await;
        self.outbox.push(Event::Error {
            code: "RELAY_STOP_FAILED".to_string(),
            text: "The relay could not be stopped; it may still take work".to_string(),
        });
    }

    /// Take a relay the startup adoption found back into supervision: the
    /// hive its profile belongs to becomes the hive the window shows, so
    /// choosing another hive stops it like any relay — unless one is
    /// already chosen, when a relay for any other hive is stopped instead
    /// of working under the wrong name.
    async fn adopt_found(&mut self, adopted: AdoptedRelay) {
        let AdoptedRelay {
            relay,
            observation,
            hive,
        } = adopted;
        let other_hive = self
            .state
            .hive
            .as_ref()
            .is_some_and(|current| !current.hive_name.eq_ignore_ascii_case(&hive.hive_name));
        if other_hive {
            // A relay for a hive other than the one the contributor chose
            // would work under the wrong name: stop it.
            if let Some(client) = self.hive_client.clone() {
                let why = "it works for a hive that is not the chosen one";
                log_stop_asked(None, Some(why), HANDS_BACK);
                self.finish_quit(relay, client).await;
            }
            self.broadcast_state().await;
        } else {
            if self.state.hive.is_none() {
                // The role, model and effort saved for this hive's relay
                // come back with the hive, as they do on a restore: the
                // window shows what the next Start asks for and gives.
                // hivectl does not say which role the running relay asked
                // for, so the relay itself carries none.
                self.state.relay_role =
                    self.settings.relay_role(&hive.hive_name).map(str::to_string);
                self.state.relay_model = self.settings.model_for(&hive.hive_name);
                self.state.hive = Some(hive);
            }
            self.install_relay(relay, observation).await;
        }
    }

    async fn enter_working(&mut self) {
        let plan = self.begin_start().await;
        self.run_start_plan(plan).await;
    }

    /// Show what the relay is doing. A pause, a "no new tasks" or a quit
    /// the contributor chose keeps its mode and reason, and so does the
    /// warning that the relay could not be stopped.
    fn apply_observation(&mut self, observation: Observation) {
        self.state.relay = Some(observation.relay);
        self.state.task = observation.task;
        self.state.quota = observation.quota;
        self.state.hold_deadline = observation.hold_deadline;
        if self.before_no_new_tasks.is_none()
            && !self.quitting
            && self.state.mode != Mode::Paused
            && !stop_failed(self.state.mode, &self.state.reason)
        {
            self.state.mode = observation.mode;
            self.state.reason = observation.reason;
        }
    }

    /// Check on the supervised relay: hold or release new work by the quota
    /// and stop a relay outside a container. Returns the events to publish.
    pub async fn poll_relay(&mut self) -> Vec<Event> {
        let Some(plan) = self.begin_poll() else {
            return Vec::new();
        };
        let polled = plan.run().await;
        self.finish_poll(polled).await
    }

    /// Take the relays to poll them. The caller runs the plan without
    /// holding the machine, then hands the outcome to `finish_poll`.
    pub fn begin_poll(&mut self) -> Option<PollPlan> {
        self.outbox.clear();
        if self.relay.is_none() && self.named.is_empty() {
            return None;
        }
        let Some(client) = self.hive_client.clone() else {
            return None;
        };
        let default = self.relay.take();
        // A copy stays behind, so a poll that crashes with the relay inside
        // it cannot orphan the still-running relay (see `finish_poll`).
        if let Some(relay) = default.as_ref() {
            self.relay_backup = Some(relay.clone());
        }
        let extras = self
            .named
            .iter_mut()
            .map(|entry| {
                entry.backup = Some(entry.relay.clone());
                (entry.name.clone(), entry.relay.clone())
            })
            .collect();
        Some(PollPlan {
            client,
            default,
            extras,
        })
    }

    /// Record what a poll found and return the events to publish.
    pub async fn finish_poll(&mut self, polled: PolledRelay) -> Vec<Event> {
        let stop_client = polled.client;
        let before = self.state.clone();
        let quitting = self.quitting || self.named.iter().any(|entry| entry.quitting);
        // The copy `begin_poll` left behind. Only a poll whose task crashed
        // still needs it; every other outcome brings the relay itself back.
        let backup = self.relay_backup.take();
        let mut ended = false;
        match polled.default {
            Some(Ok((relay, Ok(Poll::Running(observation))))) if observation.knows_nothing() => {
                self.relay = Some(relay);
                self.status_unreadable();
            }
            Some(Ok((relay, Ok(Poll::Running(observation))))) => {
                // A quit that finishes first is done once its task is: the
                // relay is stopped and the service goes idle.
                let quit_done = self.quitting && !observation.works();
                self.poll_failures = 0;
                if self.state.mode == Mode::Paused && !relay.is_paused() {
                    // The pause was ended in a terminal.
                    self.state.mode = observation.mode;
                }
                self.apply_observation(observation);
                // A mode the contributor chose was kept while the status
                // could not be read (see `status_unreadable`), and
                // `apply_observation` leaves its reason alone: put back the
                // reason that mode had.
                if self.state.reason == Some(Reason::relay_status_unreadable()) {
                    self.state.reason = match self.state.mode {
                        Mode::Paused => Some(Reason::paused()),
                        Mode::Draining => Some(Reason::no_work()),
                        _ => None,
                    };
                }
                if quit_done {
                    self.finish_quit(relay, stop_client.clone()).await;
                } else {
                    self.relay = Some(relay);
                }
            }
            Some(Ok((
                relay,
                Ok(Poll::Stopped {
                    reason,
                    relay_stopped,
                }),
            ))) => {
                if relay_stopped {
                    log_stopped_by_check(None, &reason);
                }
                self.quitting = false;
                self.poll_failures = 0;
                // A relay that took all its tasks was to end: nothing went
                // wrong, and lending is over until the next Start.
                ended = relay_stopped && matches!(reason, Reason::TasksTaken { .. });
                // The warning that the relay could not be stopped is kept,
                // and its task still counts, when this stop failed as well.
                if relay_stopped || !stop_failed(self.state.mode, &self.state.reason) {
                    self.state.mode = if ended { Mode::Idle } else { Mode::NeedsAttention };
                    self.state.reason = Some(reason);
                    self.state.task = None;
                }
                // A relay whose stop failed may still take work: it must not
                // be shown as stopped, and it stays supervised, so the next
                // poll holds or stops it again.
                if relay_stopped {
                    if let Some(view) = &mut self.state.relay {
                        view.stop();
                    }
                } else {
                    self.relay = Some(relay);
                }
            }
            Some(Ok((relay, Err(e)))) => {
                warn!("Cannot read the relay's status: {}", e);
                self.relay = Some(relay);
                self.status_unreadable();
            }
            Some(Err(e)) => {
                warn!("Checking the relay failed: {}", e);
                // The poll's task crashed with the relay inside it, so the
                // relay value is gone. Re-adopt the still-running relay from
                // the copy taken when the poll began — hivectl's detached
                // supervisor keeps it up — so the next poll keeps
                // supervising it instead of forgetting it forever. And a
                // crash of the check itself is not a wedged read that may
                // clear up on its own: the display cannot be trusted, so
                // attention is asked at once rather than counted toward
                // four.
                if let Some(relay) = backup {
                    self.relay = Some(relay);
                }
                // The warning that the relay could not be stopped asks for
                // it already, and still holds.
                if !stop_failed(self.state.mode, &self.state.reason) {
                    self.state.mode = Mode::NeedsAttention;
                    self.state.reason = Some(Reason::relay_supervision_crashed());
                }
            }
            None => {}
        }
        for (name, outcome) in polled.extras {
            self.finish_named_poll(&name, outcome, &stop_client).await;
        }
        // Checked even when the status could not be read: the hive's hold
        // limit passes whether or not hivectl answers.
        self.hand_back_if_due().await;
        self.hand_back_named_if_due().await;
        self.continue_exit();
        if (quitting || ended) && !self.supervises_own() {
            self.record_lending(false);
        }
        self.sync_relay_summaries();
        if self.state != before {
            self.broadcast_state().await;
        }
        self.announce_expired_login();
        std::mem::take(&mut self.outbox)
    }

    /// Record what polling one named relay found. Mirrors what
    /// [`Self::finish_poll`] does for the hive's own relay, but into that
    /// relay's own row: a stop that failed keeps the relay supervised, a
    /// crashed poll re-adopts it from the copy, and a quit that finishes
    /// first is done once the task is.
    async fn finish_named_poll(
        &mut self,
        name: &str,
        outcome: Result<PolledOne, tokio::task::JoinError>,
        client: &Arc<dyn Hive>,
    ) {
        let Some(position) = self.named.iter().position(|entry| entry.name == name) else {
            // The relay was removed while the poll ran (a quit, a removal).
            return;
        };
        let backup = self.named[position].backup.take();
        match outcome {
            Ok((relay, Ok(Poll::Running(observation)))) if observation.knows_nothing() => {
                self.named[position].relay = relay;
                self.named_status_unreadable(position);
            }
            Ok((relay, Ok(Poll::Running(observation)))) => {
                let quit_done = self.named[position].quitting && !observation.works();
                self.named[position].poll_failures = 0;
                let entry = &mut self.named[position];
                entry.relay = relay;
                entry.hold_deadline = observation.hold_deadline;
                entry.view.task = observation.task;
                entry.view.quota = observation.quota;
                entry.view.relay = Some(observation.relay);
                if entry.view.mode == Mode::Paused && !entry.relay.is_paused() {
                    // The pause was ended in a terminal.
                    entry.view.mode = observation.mode;
                }
                // A mode the contributor chose — a pause, a "no new tasks"
                // drain, a quit that finishes first — is kept, as
                // `apply_observation` keeps it for the hive's own relay.
                if !entry.chosen() && !entry.stop_failed() {
                    entry.view.mode = observation.mode;
                    entry.view.reason = observation.reason;
                }
                // The reason a chosen mode had before the status became
                // unreadable is put back, as the hive's own relay's poll
                // does: only the unreadable-status poll sets that reason.
                if entry.view.reason == Some(Reason::relay_status_unreadable()) {
                    entry.view.reason = match entry.view.mode {
                        Mode::Paused => Some(Reason::paused()),
                        Mode::Draining => Some(Reason::no_work()),
                        _ => None,
                    };
                }
                if quit_done {
                    self.finish_named_quit(position, client).await;
                }
            }
            Ok((relay, Ok(Poll::Stopped {
                reason,
                relay_stopped,
            }))) => {
                let asked = std::mem::take(&mut self.named[position].quitting);
                self.named[position].poll_failures = 0;
                if relay_stopped {
                    log_stopped_by_check(Some(name), &reason);
                    // The relay stopped: it is no longer supervised, and its
                    // row goes with it. Restarting it is a Start naming it.
                    let entry = self.named.remove(position);
                    if !asked {
                        self.miss_copy(name, &reason);
                        self.record_ended(entry, Mode::NeedsAttention, reason);
                    }
                } else {
                    // A relay whose stop failed may still take work: it stays
                    // supervised, so the next poll holds or stops it again.
                    let entry = &mut self.named[position];
                    entry.relay = relay;
                    // The warning about an earlier stop that failed is kept,
                    // as the hive's own relay's branch keeps it.
                    if !entry.stop_failed() {
                        entry.view.mode = Mode::NeedsAttention;
                        entry.view.reason = Some(reason);
                        entry.view.task = None;
                    }
                }
            }
            Ok((relay, Err(e))) => {
                warn!("Cannot read the relay {name}'s status: {}", e);
                self.named[position].relay = relay;
                self.named_status_unreadable(position);
            }
            Err(e) => {
                warn!("Checking the relay {name} failed: {}", e);
                // Re-adopt the still-running relay from the copy the poll
                // left behind, and ask for attention at once (see the hive's
                // own relay's branch for why).
                if let Some(relay) = backup {
                    self.named[position].relay = relay;
                }
                let entry = &mut self.named[position];
                if !entry.stop_failed() {
                    entry.view.mode = Mode::NeedsAttention;
                    entry.view.reason = Some(Reason::relay_supervision_crashed());
                }
            }
        }
    }

    /// Stop the named relay a quit leaves behind — hivectl hands the task it
    /// holds back first — and record the outcome: the relay's row goes when
    /// it stopped, and asks for attention when it did not, since a relay
    /// whose stop failed may still take work and must stay supervised.
    async fn finish_named_quit(&mut self, position: usize, client: &Arc<dyn Hive>) {
        self.named[position].quitting = false;
        let mut relay = self.named[position].relay.clone();
        let stop_client = Arc::clone(client);
        let stopped = tokio::task::spawn_blocking(move || relay.stop(stop_client.as_ref()))
            .await
            .ok()
            .unwrap_or(false);
        if stopped {
            let entry = self.named.remove(position);
            info!("relay stop of {}: done", entry.name);
            self.no_longer_left_running(&entry.name);
            return;
        }
        let entry = &mut self.named[position];
        entry.view.mode = Mode::NeedsAttention;
        entry.view.reason = Some(Reason::relay_stop_failed("Stop"));
        self.outbox.push(Event::Error {
            code: "RELAY_STOP_FAILED".to_string(),
            text: format!(
                "The relay {} could not be stopped; it may still take work",
                entry.name
            ),
        });
    }

    /// Count a poll that could not read the relay's status. A few in a row
    /// leave the display alone — a wedged read is common and short — but once
    /// they have lasted long enough that the shown state cannot be trusted,
    /// the service asks for attention instead of leaving an unverified
    /// "working" on the tray. The first successful poll clears the count and
    /// the normal display resumes. A pause, a "no new tasks" or a quit the
    /// contributor chose keeps its mode, so Resume and the "no new tasks"
    /// box still act on it; only the reason says the status is unreadable.
    fn status_unreadable(&mut self) {
        self.poll_failures = self.poll_failures.saturating_add(1);
        // The warning that the relay could not be stopped says more.
        if self.poll_failures >= POLL_FAILURES_BEFORE_ATTENTION
            && !stop_failed(self.state.mode, &self.state.reason)
        {
            let chosen = self.state.mode == Mode::Paused
                || self.before_no_new_tasks.is_some()
                || self.quitting;
            if !chosen {
                self.state.mode = Mode::NeedsAttention;
            }
            self.state.reason = Some(Reason::relay_status_unreadable());
        }
    }

    /// [`Self::status_unreadable`] for the named relay at `position`.
    fn named_status_unreadable(&mut self, position: usize) {
        let entry = &mut self.named[position];
        entry.poll_failures = entry.poll_failures.saturating_add(1);
        if entry.poll_failures >= POLL_FAILURES_BEFORE_ATTENTION && !entry.stop_failed() {
            if !entry.chosen() {
                entry.view.mode = Mode::NeedsAttention;
            }
            entry.view.reason = Some(Reason::relay_status_unreadable());
        }
    }

    /// Hand a paused task back to the hive once the pause comes close to
    /// the hive's hold limit (or has lasted 25 minutes on a hive that
    /// reports none), and stop the relay, so the hive holds nothing for the
    /// contributor and nothing runs. The window says why, and a notice
    /// tells the contributor. A hand-back that fails entirely keeps the
    /// pause, and the next poll tries again.
    async fn hand_back_if_due(&mut self) {
        if !self.relay.as_ref().is_some_and(Relay::is_paused) {
            self.paused_at = None;
            return;
        }
        // A pause made in a terminal counts from when Forager first sees it.
        let paused_at = *self.paused_at.get_or_insert_with(|| (self.clock)());
        // A paused relay that holds no task has nothing to hand back: it
        // stays paused, taking no new work, until Resume.
        if self.state.task.is_none() {
            return;
        }
        if !relay::hand_back_due(paused_at, self.state.hold_deadline, (self.clock)()) {
            return;
        }
        let (Some(client), Some(mut relay)) = (self.hive_client.clone(), self.relay.take()) else {
            return;
        };
        let handed = tokio::task::spawn_blocking(move || {
            let handed = relay.hand_back(client.as_ref());
            (relay, handed)
        })
        .await;
        let (relay, outcome) = match handed {
            Ok(handed) => handed,
            Err(e) => {
                warn!("Handing the paused task back failed: {}", e);
                return;
            }
        };
        let HandBack {
            handed_back,
            stopped,
        } = outcome;
        if !handed_back && !stopped {
            warn!("Cannot hand the paused task back; will try again");
            self.relay = Some(relay);
            return;
        }
        if stopped {
            log_stopped_by_check(None, &Reason::handed_back());
            if let Some(view) = &mut self.state.relay {
                view.stop();
            }
        } else {
            // A relay whose stop failed may still run: it stays supervised.
            self.relay = Some(relay);
        }
        let task = self
            .state
            .task
            .as_ref()
            .map(|t| format!("{} {}", t.repository, t.issue_or_pr));
        self.paused_at = None;
        self.before_no_new_tasks = None;
        self.quitting = false;
        self.state.mode = Mode::Idle;
        self.state.reason = Some(Reason::handed_back());
        self.state.task = None;
        self.state.hold_deadline = None;
        self.outbox.push(Event::Notice {
            reason: notify::hand_back_notice(task.as_deref(), handed_back),
        });
    }

    /// [`Self::hand_back_if_due`] for the named relays: each pause is
    /// handed back on its own timer, close to its own task's hold limit.
    async fn hand_back_named_if_due(&mut self) {
        let client = match self.hive_client.clone() {
            Some(client) => client,
            None => return,
        };
        for position in (0..self.named.len()).rev() {
            if !self.named[position].relay.is_paused() {
                self.named[position].paused_at = None;
                continue;
            }
            let paused_at = *self.named[position].paused_at.get_or_insert_with(|| (self.clock)());
            // A paused relay that holds no task has nothing to hand back: it
            // stays paused, taking no new work, until Resume.
            if self.named[position].view.task.is_none() {
                continue;
            }
            let hold_deadline = self.named[position].hold_deadline;
            if !relay::hand_back_due(paused_at, hold_deadline, (self.clock)()) {
                continue;
            }
            let mut relay = self.named[position].relay.clone();
            let hand_client = Arc::clone(&client);
            let handed = tokio::task::spawn_blocking(move || {
                let handed = relay.hand_back(hand_client.as_ref());
                (relay, handed)
            })
            .await;
            let (relay, outcome) = match handed {
                Ok(handed) => handed,
                Err(e) => {
                    warn!("Handing a paused task back failed: {}", e);
                    continue;
                }
            };
            let HandBack {
                handed_back,
                stopped,
            } = outcome;
            if !handed_back && !stopped {
                warn!("Cannot hand the paused task back; will try again");
                continue;
            }
            let task = self.named[position]
                .view
                .task
                .as_ref()
                .map(|t| format!("{} {}", t.repository, t.issue_or_pr));
            self.named[position].relay = relay;
            if stopped {
                let entry = self.named.remove(position);
                log_stopped_by_check(Some(&entry.name), &Reason::handed_back());
                self.miss_copy(&entry.name, &Reason::handed_back());
                self.record_ended(entry, Mode::Idle, Reason::handed_back());
            } else {
                // A relay whose stop failed may still run: it stays
                // supervised.
                let entry = &mut self.named[position];
                entry.paused_at = None;
                entry.quitting = false;
                entry.before_no_new_tasks = None;
                entry.hold_deadline = None;
                entry.view.mode = Mode::Idle;
                entry.view.task = None;
                entry.view.reason = Some(Reason::handed_back());
            }
            self.outbox.push(Event::Notice {
                reason: notify::hand_back_notice(task.as_deref(), handed_back),
            });
        }
    }

    /// Keep that the named relay `entry` ended, and why. A copy is missed at
    /// its relay, and one that took its new tasks ended as it should.
    fn record_ended(&mut self, entry: NamedRelay, mode: Mode, reason: Reason) {
        let is_copy = crate::settings::copy_of(&entry.name).is_some();
        if is_copy || matches!(reason, Reason::TasksTaken { .. }) {
            return;
        }
        self.forget_ended(&entry.name);
        self.state.ended.push(RelaySummary {
            mode,
            reason: Some(reason),
            relay: None,
            task: None,
            quota: None,
            after_task: None,
            ..entry.view
        });
    }

    /// Say no longer that the relay `name` ended.
    fn forget_ended(&mut self, name: &str) {
        self.state.ended.retain(|row| !row.name.eq_ignore_ascii_case(name));
    }

    /// Queue a notice for each login that has newly expired, for the hive's own
    /// relay or one beside it.
    fn announce_expired_login(&mut self) {
        let named = self.named.iter().map(|entry| entry.view.reason.as_ref());
        let reasons = std::iter::once(self.state.reason.as_ref()).chain(named).flatten();
        for reason in self.login_notifier.observe_all(reasons) {
            self.outbox.push(Event::Notice { reason });
        }
    }

    /// Record that a newer Forager release is published. Returns the events
    /// to publish.
    pub async fn set_update_available(&mut self, version: String) -> Vec<Event> {
        self.record_update_check(Ok(Some(version))).await
    }

    /// Record what the withdrawn-release list says of the running Forager
    /// version: the version to install instead, or `None` when it is not
    /// listed, so a withdrawal taken back stops being shown. A withdrawal
    /// newly heard — the first to name the running version, or an entry
    /// that names a different version to install — is announced once, as
    /// an expired login is; the same answer again says nothing. Returns
    /// the events to publish.
    pub async fn set_known_bad(&mut self, known_bad: Option<KnownBadRelease>) -> Vec<Event> {
        self.outbox.clear();
        if self.state.known_bad != known_bad {
            if let Some(withdrawn) = known_bad.as_ref() {
                let reason = notify::known_bad_notice(withdrawn);
                self.outbox.push(Event::Notice { reason });
            }
            self.state.known_bad = known_bad;
            self.broadcast_state().await;
        }
        std::mem::take(&mut self.outbox)
    }

    /// Record how a check for a newer Forager release went: the newer
    /// version, if there is one, or the error when the check itself failed.
    /// A few failed checks in a row are shown in the state, so the window
    /// can say that updates cannot be checked; the first check that gets an
    /// answer clears that and records when it happened, so the window can
    /// say since when the check has had no answer. Returns the events to
    /// publish.
    pub async fn record_update_check(
        &mut self,
        checked: Result<Option<String>, HiveError>,
    ) -> Vec<Event> {
        self.outbox.clear();
        let before = self.state.clone();
        match checked {
            Ok(newer) => {
                self.update_check_failures = 0;
                self.state.update_check_failing = false;
                // When the last check that got an answer ran, kept in the
                // settings so a restart does not forget it. A failed check
                // says nothing about releases and nothing about this time.
                self.state.update_check_last_ok = Some((self.wall_clock)());
                self.settings.update_check_last_ok = self.state.update_check_last_ok;
                if let Err(e) = self.save_settings() {
                    warn!("Cannot keep when the update check last got an answer: {}", e);
                }
                if newer.is_some() {
                    self.state.update_available = newer;
                }
            }
            // A failed check says nothing about releases: one already shown
            // stays shown.
            Err(_) => {
                self.update_check_failures = self.update_check_failures.saturating_add(1);
                if self.update_check_failures >= UPDATE_CHECK_FAILURES_BEFORE_SHOWN {
                    self.state.update_check_failing = true;
                }
            }
        }
        if self.state != before {
            self.broadcast_state().await;
        }
        std::mem::take(&mut self.outbox)
    }

    async fn handle_pause(&mut self) -> Result<()> {
        match self.state.mode {
            Mode::Working => {}
            // A relay that waits for work, or needs attention, is paused
            // too, so that it takes no new work.
            Mode::Idle | Mode::NeedsAttention if self.relay.is_some() => {}
            // "No new tasks" lets the running task finish, and a pause
            // would freeze it: the contributor turns the box off first.
            Mode::Draining => {
                self.outbox.push(Event::Error {
                    code: "PAUSE_WHILE_NO_NEW_TASKS".to_string(),
                    text: "Turn off \"No new tasks\" before pausing".to_string(),
                });
                return Ok(());
            }
            _ => return Ok(()),
        }

        // A relay Forager supervises is paused through hivectl — the call
        // answers once the task's agent has stopped, within its ten-second
        // limit — so the pause the window shows is one the relay made.
        // Without a relay there is no agent activity to stop: the mode
        // change is the whole pause.
        if let (Some(client), Some(mut relay)) = (self.hive_client.clone(), self.relay.take()) {
            if !relay.can_pause() {
                // A hivectl without `relay.pause` is told so in plain
                // language, rather than a pause being faked.
                self.relay = Some(relay);
                let reason = Reason::feature_missing("relay_pause");
                self.outbox.push(Event::Error {
                    code: reason.code().to_string(),
                    text: reason.text().to_string(),
                });
                return Ok(());
            }
            let paused = tokio::task::spawn_blocking(move || {
                let paused = relay.pause(client.as_ref());
                (relay, paused)
            })
            .await;
            match paused {
                Ok((relay, Ok(observation))) => {
                    self.relay = Some(relay);
                    self.paused_at = Some((self.clock)());
                    // The mode is set before the observation is applied, so
                    // the pause the contributor chose is the one shown.
                    self.state.mode = Mode::Paused;
                    self.state.reason = Some(Reason::paused());
                    if let Some(observation) = observation {
                        self.apply_observation(observation);
                    } else if let Some(view) = &mut self.state.relay {
                        view.status = RelayStatus::Paused;
                    }
                    self.broadcast_state().await;
                }
                Ok((relay, Err(e))) => {
                    // The agent was not stopped, so no pause is shown.
                    self.relay = Some(relay);
                    warn!("Cannot pause the relay: {}", e);
                    self.outbox.push(Event::Error {
                        code: "RELAY_PAUSE_FAILED".to_string(),
                        text: format!(
                            "The relay's task could not be paused and is still running: {e}"
                        ),
                    });
                }
                Err(e) => {
                    warn!("Pausing the relay failed: {}", e);
                    self.outbox.push(Event::Error {
                        code: "RELAY_PAUSE_FAILED".to_string(),
                        text: format!(
                            "The relay's task could not be paused and is still running: {e}"
                        ),
                    });
                }
            }
            return Ok(());
        }

        self.state.mode = Mode::Paused;
        self.state.reason = Some(Reason::paused());
        self.broadcast_state().await;
        Ok(())
    }

    async fn handle_resume(&mut self) -> Result<()> {
        if self.state.mode != Mode::Paused {
            return Ok(());
        }

        self.enter_working().await;
        Ok(())
    }

    async fn handle_set_no_new_tasks(&mut self, enabled: bool) -> Result<()> {
        // A start of another relay is not in the way of one that runs.
        if let Some(error) = self.start_in_progress().filter(|_| self.relay.is_none()) {
            self.outbox.push(error);
            return Ok(());
        }

        if enabled && self.state.mode == Mode::Paused {
            // A frozen task cannot finish, so "no new tasks" would show a
            // paused task as finishing. Resume comes first.
            self.outbox.push(Event::Error {
                code: "NO_NEW_TASKS_WHILE_PAUSED".to_string(),
                text: "Resume first: a paused task cannot finish, so \"No new tasks\" cannot start while paused.".to_string(),
            });
            return Ok(());
        }
        if enabled {
            if self.state.mode != Mode::Draining {
                self.before_no_new_tasks = Some((self.state.mode, self.state.reason.take()));
                self.state.mode = Mode::Draining;
                self.state.reason = Some(Reason::no_work());
                self.broadcast_state().await;
            }
            // The relay must take no new work while the window shows
            // Draining. Draining is idempotent, so a relay already held —
            // by the quota, or by a quit that finishes first — is simply
            // held by the contributor as well.
            self.hold_relay(false).await;
        } else if !enabled {
            match self.before_no_new_tasks.take() {
                // Go back to work only if Forager was working before; the
                // setup, hive and consent checks still apply. Going back
                // to work releases the contributor's drain.
                Some((Mode::Working, reason)) => {
                    self.before_no_new_tasks = Some((Mode::Working, reason));
                    self.enter_working().await;
                }
                // An idle service, or one that needs attention, still runs
                // its relay, so that takes work again; a pause keeps the
                // drain until Resume releases it.
                Some((mode @ (Mode::Idle | Mode::NeedsAttention), reason)) => {
                    if self.release_relay().await {
                        self.state.mode = mode;
                        self.state.reason = reason;
                    } else {
                        // The relay is still drained: the window keeps
                        // showing that, and turning "no new tasks" off
                        // again tries the release again.
                        self.before_no_new_tasks = Some((mode, reason));
                    }
                    self.broadcast_state().await;
                }
                Some((mode, reason)) => {
                    self.state.mode = mode;
                    self.state.reason = reason;
                    self.broadcast_state().await;
                }
                None => {}
            }
        }
        Ok(())
    }

    /// Stop every relay. `forager` says why when Forager stops them by
    /// itself; without it the contributor asked.
    async fn handle_quit(&mut self, finish_first: bool, forager: Option<&str>) -> Result<()> {
        if let Some(error) = self.start_in_progress() {
            self.outbox.push(error);
            return Ok(());
        }

        self.quit_own_relay(finish_first, forager).await;
        if forager.is_none() {
            self.quit_unanswered();
            self.named_to_resume.clear();
            self.resuming = false;
            if !self.supervises_own() {
                self.record_lending(false);
            }
            self.renew_offer();
        }
        // The named relays are stopped too, whatever the hive's own relay
        // does: a quit must not leave them running unsupervised. A quit that
        // finishes first lets each of their tasks finish, as it does the
        // hive's own; the poll stops each once its task is done.
        if let Some(client) = self.hive_client.clone() {
            for position in (0..self.named.len()).rev() {
                let busy = self.named[position].busy();
                if finish_first && busy {
                    let entry = &mut self.named[position];
                    if !entry.quitting {
                        log_stop_asked(Some(&entry.name), forager, FINISHES_FIRST);
                    }
                    entry.quitting = true;
                    entry.before_no_new_tasks = None;
                    entry.view.mode = Mode::Draining;
                    entry.view.reason = Some(Reason::no_work());
                    self.resume_named(position).await;
                    self.hold_named(position, true).await;
                } else {
                    log_stop_asked(Some(&self.named[position].name), forager, HANDS_BACK);
                    self.finish_named_quit(position, &client).await;
                }
            }
        }
        self.broadcast_state().await;
        Ok(())
    }

    /// The part of [`Self::handle_quit`] for the joined hive's own relay,
    /// which a named quit of it runs alone.
    async fn quit_own_relay(&mut self, finish_first: bool, forager: Option<&str>) {
        // A supervised relay is stopped whatever mode the window last
        // showed for it: a ready relay with no task in flight rests in
        // Idle but still takes work until it is stopped, so a quit that
        // skips it leaves it running unsupervised.
        let busy = busy(self.state.mode, self.state.works());
        if busy || self.relay.is_some() {
            self.before_no_new_tasks = None;
            if finish_first && busy && self.relay.is_some() {
                // Drain the relay: the task running finishes, no new one
                // starts, and the poll stops the relay once it is done. A
                // paused task is continued first — a frozen task never
                // finishes, so the quit would never complete.
                if !self.quitting {
                    log_stop_asked(None, forager, FINISHES_FIRST);
                }
                self.quitting = true;
                self.state.mode = Mode::Draining;
                self.state.reason = Some(Reason::no_work());
                self.resume_relay().await;
                self.hold_relay(true).await;
            } else {
                // Stop at once. A quit that finishes first without a relay
                // — or without a task that could finish — is done at once
                // too: there is no task to wait for and nothing to drain,
                // so it must not linger in Draining.
                self.quitting = false;
                self.state.mode = Mode::Idle;
                self.state.reason = Some(Reason::no_work());
                if let (Some(client), Some(relay)) = (self.hive_client.clone(), self.relay.take()) {
                    log_stop_asked(None, forager, HANDS_BACK);
                    self.finish_quit(relay, client).await;
                }
            }
        }
    }

    /// Quit Forager: stop every relay, as [`Self::handle_quit`] does, and
    /// end the service once none is left. A relay that could not be stopped
    /// or drained keeps the service, which is the only thing watching it,
    /// unless the contributor quits `anyway`: then the stop is tried once
    /// more, and the relay is left behind if that fails too.
    async fn handle_exit(&mut self, finish_first: bool, anyway: bool) -> Result<()> {
        if self.starting == Some(StartKind::Adoption) && (anyway || !finish_first) {
            // Nothing is supervised yet, and `finish_adopt` stops a relay it
            // finds while the service is leaving.
            self.leaving = true;
            self.broadcast_state().await;
            return Ok(());
        }
        if let Some(error) = self.start_in_progress() {
            self.outbox.push(error);
            return Ok(());
        }
        self.exiting = finish_first && !anyway;
        self.handle_quit(self.exiting, None).await?;
        if anyway {
            self.leave_behind();
            self.outbox
                .retain(|event| !matches!(event, Event::Error { .. }));
        }
        self.leaving = self.relay.is_none() && self.named.is_empty();
        self.exiting = self.exiting && self.every_relay_quits();
        self.broadcast_state().await;
        Ok(())
    }

    /// After a poll or a command, while a quit of Forager waits for its tasks: end the
    /// service when the last relay is gone. A relay whose stop failed is
    /// asked to stop again at the next poll, so the quit is not forgotten.
    fn continue_exit(&mut self) {
        if !self.exiting {
            return;
        }
        self.leaving = self.relay.is_none() && self.named.is_empty();
        self.exiting = !self.leaving;
        self.quitting = self.relay.is_some();
        for entry in &mut self.named {
            entry.quitting = true;
        }
    }

    /// Whether every relay is stopped for a quit of Forager, so the service
    /// has to end.
    pub fn leaving(&self) -> bool {
        self.leaving
    }

    /// What Forager does once the running tasks are done, for the state: a
    /// quit that finishes first ends every relay. A relay no quit waits for
    /// keeps going. A quit one relay cannot take back keeps waiting for
    /// that relay, so any relay still on a quit says so: the stop stays in
    /// sight, and with it the way back.
    fn after_task(&self) -> Option<AfterTask> {
        // A poll has the hive's own relay out of the machine and leaves a
        // copy behind.
        let own = self.relay.is_some() || self.relay_backup.is_some();
        let supervised = own || !self.named.is_empty();
        let any_stop = (own && self.quitting) || self.named.iter().any(|entry| entry.quitting);
        (supervised && any_stop).then_some(if self.exiting {
            AfterTask::Quit
        } else {
            AfterTask::Stop
        })
    }

    /// Whether a quit waits for every supervised relay, and there is one: a
    /// quit of Forager goes on only then, since [`Self::continue_exit`] stops
    /// every relay that is left.
    fn every_relay_quits(&self) -> bool {
        // As in `after_task`: a poll leaves a copy behind.
        let own = self.relay.is_some() || self.relay_backup.is_some();
        (own || !self.named.is_empty())
            && (!own || self.quitting)
            && self.named.iter().all(|entry| entry.quitting)
    }

    /// Take back a quit that waits for its task: every relay it drained, or
    /// only the relay `only`, takes tasks again. A relay the quit already
    /// stopped stays stopped. One that cannot take work again stays drained
    /// and keeps waiting for its quit, and the error says so.
    async fn handle_keep_contributing(&mut self, only: Option<&str>) {
        // A start under way is for a relay that no stop waits for.
        let looks = self.starting == Some(StartKind::Adoption);
        if let Some(error) = self.start_in_progress().filter(|_| looks) {
            self.outbox.push(error);
            return;
        }
        let own = self.relay.is_some() || self.relay_backup.is_some();
        if let Some(name) = only {
            let named = self.named.iter().any(|entry| entry.name == name);
            if !named && !(own && self.is_own(name)) {
                self.outbox.push(Self::no_relay_error(name));
                return;
            }
        }
        if self.quitting && only.is_none_or(|name| self.is_own(name)) {
            // A poll has the hive's own relay out of the machine and leaves
            // a copy behind (see `begin_poll`): `release_relay` would
            // release nothing, so the quit would be cleared without lifting
            // the drain on the relay the poll brings back, and nothing would
            // release it later. The quit stands until the poll is done, and
            // the contributor is told.
            if self.relay.is_none() && self.relay_backup.is_some() {
                self.outbox.push(Event::Error {
                    code: "POLL_IN_PROGRESS".to_string(),
                    text: "Forager is reading the relay's status. Try again in a moment.".into(),
                });
            } else if self.release_relay().await {
                self.quitting = false;
                self.state.mode = Mode::Working;
                self.state.reason = None;
            }
        }
        for position in 0..self.named.len() {
            // A copy above the number that was chosen still goes.
            let name = &self.named[position].name;
            let asked = only.is_none_or(|only| only == name) && !self.is_taken_away(name);
            if self.named[position].quitting && asked && self.release_named(position).await {
                let entry = &mut self.named[position];
                entry.quitting = false;
                entry.view.mode = Mode::Working;
                entry.view.reason = None;
            }
        }
        // A relay that takes tasks again ends the quit of Forager. One that
        // could not be taken back still stops after its task.
        self.exiting = self.exiting && self.every_relay_quits();
        self.broadcast_state().await;
    }

    /// Drain the supervised relay for a contributor's choice — "no new
    /// tasks", or with `stops` a quit that finishes first — so it takes no
    /// new work while the window shows Draining. Without a relay there is nothing
    /// to drain; a drain that fails says so, since the relay may still
    /// take work.
    async fn hold_relay(&mut self, stops: bool) {
        let (Some(client), Some(mut relay)) = (self.hive_client.clone(), self.relay.take()) else {
            return;
        };
        let held = tokio::task::spawn_blocking(move || {
            let held = if stops { relay.finish(client.as_ref()) } else { relay.hold(client.as_ref()) };
            (relay, held)
        })
        .await;
        match held {
            Ok((relay, Ok(()))) => self.relay = Some(relay),
            Ok((relay, Err(e))) => {
                self.relay = Some(relay);
                self.drain_failed(&e).await;
            }
            Err(e) => self.drain_failed(&format!("{e}")).await,
        }
    }

    /// Say a contributor's drain did not take: the mode the window showed
    /// for it is not true, so the service asks for attention instead.
    async fn drain_failed(&mut self, error: impl std::fmt::Display) {
        warn!("Cannot drain the relay: {}", error);
        self.before_no_new_tasks = None;
        self.quitting = false;
        self.state.mode = Mode::NeedsAttention;
        self.state.reason = None;
        self.outbox.push(Event::Error {
            code: "RELAY_DRAIN_FAILED".to_string(),
            text: format!("The relay could not be drained and may still take work: {error}"),
        });
        self.broadcast_state().await;
    }

    /// Let the supervised relay take new work again — turning "no new
    /// tasks" off, or going back to work — unless Forager itself holds it
    /// for the quota. Without a relay there is nothing to release; a
    /// release that fails says so, and the next poll shows what the relay
    /// is really doing. Returns `false` only when the release failed, so
    /// the relay is still drained.
    async fn release_relay(&mut self) -> bool {
        let (Some(client), Some(mut relay)) = (self.hive_client.clone(), self.relay.take()) else {
            return true;
        };
        let released = tokio::task::spawn_blocking(move || {
            let released = relay.release(client.as_ref());
            (relay, released)
        })
        .await;
        match released {
            Ok((relay, Ok(()))) => {
                self.relay = Some(relay);
                true
            }
            Ok((relay, Err(e))) => {
                self.relay = Some(relay);
                warn!("Cannot let the relay take work again: {}", e);
                self.outbox.push(Event::Error {
                    code: "RELAY_RESUME_FAILED".to_string(),
                    text: format!("The relay could not take new work again: {e}"),
                });
                false
            }
            Err(e) => {
                warn!("Releasing the relay's drain failed: {}", e);
                true
            }
        }
    }

    /// Continue the task a pause froze, the way Resume or going back to
    /// work does. Without a relay there is nothing to continue; a resume
    /// that fails says so, and the next poll shows what the relay is really
    /// doing.
    async fn resume_relay(&mut self) {
        let (Some(client), Some(mut relay)) = (self.hive_client.clone(), self.relay.take()) else {
            return;
        };
        let resumed = tokio::task::spawn_blocking(move || {
            let resumed = relay.resume(client.as_ref());
            (relay, resumed)
        })
        .await;
        match resumed {
            Ok((relay, Ok(()))) => self.relay = Some(relay),
            Ok((relay, Err(e))) => {
                self.relay = Some(relay);
                warn!("Cannot continue the paused task: {}", e);
                self.outbox.push(Event::Error {
                    code: "RELAY_RESUME_FAILED".to_string(),
                    text: format!("The paused task could not be continued: {e}"),
                });
            }
            Err(e) => warn!("Resuming the relay failed: {}", e),
        }
    }

    /// Stop the relay a quit leaves behind — hivectl hands the task it
    /// holds back first — and record the outcome: the service goes idle
    /// when the relay stopped, and asks for attention when it did not,
    /// since a relay whose stop failed may still take work, must stay
    /// supervised and must not be shown as stopped.
    async fn finish_quit(&mut self, mut relay: Relay, client: Arc<dyn Hive>) {
        self.quitting = false;
        let stopped = tokio::task::spawn_blocking(move || {
            let stopped = relay.stop(client.as_ref());
            (relay, stopped)
        })
        .await;
        match stopped {
            // The relay stopped: it is no longer supervised.
            Ok((relay, true)) => {
                info!("relay stop: done");
                self.no_longer_left_running(relay.profile());
                self.state.mode = Mode::Idle;
                self.state.reason = Some(Reason::no_work());
                self.state.task = None;
                if let Some(view) = &mut self.state.relay {
                    view.stop();
                }
            }
            Ok((relay, false)) => {
                // The relay may still take work, so it stays supervised:
                // later polls keep watching what it does.
                self.relay = Some(relay);
                self.state.mode = Mode::NeedsAttention;
                self.state.reason = Some(Reason::relay_stop_failed("Stop contributing"));
                self.outbox.push(Event::Error {
                    code: "RELAY_STOP_FAILED".to_string(),
                    text: "The relay could not be stopped; it may still take work".to_string(),
                });
            }
            Err(e) => {
                warn!("Stopping the relay failed: {}", e);
                self.state.mode = Mode::NeedsAttention;
                self.state.reason = Some(Reason::relay_stop_failed("Stop contributing"));
                self.outbox.push(Event::Error {
                    code: "RELAY_STOP_FAILED".to_string(),
                    text: "The relay could not be stopped; it may still take work".to_string(),
                });
            }
        }
    }

    /// The error for a command that names a relay Forager does not
    /// supervise.
    fn no_relay_error(name: &str) -> Event {
        Event::Error {
            code: "NO_RELAY".to_string(),
            text: format!("No relay named {} is running under Forager", crate::settings::shown_name(name)),
        }
    }

    /// Pause the relay saved as `name`, freezing its current task's agent.
    /// Mirrors [`Self::handle_pause`] for one named relay: the pause shown
    /// is one the relay made, and one that fails is not faked.
    async fn handle_pause_named(&mut self, name: &str) -> Result<()> {
        let Some(position) = self.named.iter().position(|entry| entry.name == name) else {
            self.outbox.push(Self::no_relay_error(name));
            return Ok(());
        };
        match self.named[position].view.mode {
            Mode::Working | Mode::Idle | Mode::NeedsAttention => {}
            // "No new tasks" lets the running task finish, and a pause
            // would freeze it: the contributor turns the box off first.
            Mode::Draining => {
                self.outbox.push(Event::Error {
                    code: "PAUSE_WHILE_NO_NEW_TASKS".to_string(),
                    text: "Turn off \"No new tasks\" before pausing".to_string(),
                });
                return Ok(());
            }
            Mode::Paused => return Ok(()),
        }
        let Some(client) = self.hive_client.clone() else {
            return Ok(());
        };
        if !self.named[position].relay.can_pause() {
            // A hivectl without `relay.pause` is told so in plain language,
            // rather than a pause being faked.
            let reason = Reason::feature_missing("relay_pause");
            self.outbox.push(Event::Error {
                code: reason.code().to_string(),
                text: reason.text().to_string(),
            });
            return Ok(());
        }
        let mut relay = self.named[position].relay.clone();
        let paused = tokio::task::spawn_blocking(move || {
            let paused = relay.pause(client.as_ref());
            (relay, paused)
        })
        .await;
        match paused {
            Ok((relay, Ok(observation))) => {
                let entry = &mut self.named[position];
                entry.relay = relay;
                entry.paused_at = Some((self.clock)());
                // The mode is set before the observation is applied, so the
                // pause the contributor chose is the one shown.
                entry.view.mode = Mode::Paused;
                entry.view.reason = Some(Reason::paused());
                if let Some(observation) = observation {
                    entry.hold_deadline = observation.hold_deadline;
                    entry.view.task = observation.task;
                    entry.view.quota = observation.quota;
                    entry.view.relay = Some(observation.relay);
                } else if let Some(view) = entry.view.relay.as_mut() {
                    view.status = RelayStatus::Paused;
                }
            }
            Ok((relay, Err(e))) => {
                // The agent was not stopped, so no pause is shown.
                self.named[position].relay = relay;
                warn!("Cannot pause the relay {name}: {}", e);
                self.outbox.push(Event::Error {
                    code: "RELAY_PAUSE_FAILED".to_string(),
                    text: format!(
                        "The relay's task could not be paused and is still running: {e}"
                    ),
                });
            }
            Err(e) => {
                warn!("Pausing the relay {name} failed: {}", e);
                self.outbox.push(Event::Error {
                    code: "RELAY_PAUSE_FAILED".to_string(),
                    text: format!(
                        "The relay's task could not be paused and is still running: {e}"
                    ),
                });
            }
        }
        self.broadcast_state().await;
        Ok(())
    }

    /// Resume the relay saved as `name`: the paused task continues.
    async fn handle_resume_named(&mut self, name: &str) -> Result<()> {
        let Some(position) = self.named.iter().position(|entry| entry.name == name) else {
            self.outbox.push(Self::no_relay_error(name));
            return Ok(());
        };
        if self.named[position].view.mode != Mode::Paused {
            return Ok(());
        }
        // As for the hive's own relay.
        if let Some((code, text)) = self.no_agreement() {
            self.outbox.push(Event::Error { code: code.into(), text });
            return Ok(());
        }
        self.resume_named(position).await;
        let entry = &mut self.named[position];
        let has_task = entry.view.works();
        back_to_work(&mut entry.view.mode, &mut entry.view.reason, has_task);
        // A resume that failed leaves the task frozen: keep the hand-back
        // timer running, so the task still goes back before the hold limit.
        if !entry.relay.is_paused() {
            entry.paused_at = None;
        }
        self.broadcast_state().await;
        Ok(())
    }

    /// Turn "no new tasks" on or off for the relay saved as `name`, the way
    /// [`Self::handle_set_no_new_tasks`] does for the hive's own.
    async fn handle_set_no_new_tasks_named(&mut self, name: &str, enabled: bool) -> Result<()> {
        // As in `handle_set_no_new_tasks`.
        let runs = self.named.iter().any(|entry| entry.name == name);
        if let Some(error) = self.start_in_progress().filter(|_| !runs) {
            self.outbox.push(error);
            return Ok(());
        }
        let Some(position) = self.named.iter().position(|entry| entry.name == name) else {
            self.outbox.push(Self::no_relay_error(name));
            return Ok(());
        };
        if enabled {
            if self.named[position].view.mode == Mode::Paused {
                // A frozen task cannot finish, so "no new tasks" would show
                // a paused task as finishing. Resume comes first.
                self.outbox.push(Event::Error {
                    code: "NO_NEW_TASKS_WHILE_PAUSED".to_string(),
                    text: "Resume first: a paused task cannot finish, so \"No new tasks\" cannot start while paused.".to_string(),
                });
                return Ok(());
            }
            if self.named[position].view.mode != Mode::Draining {
                let entry = &mut self.named[position];
                entry.before_no_new_tasks =
                    Some((entry.view.mode, entry.view.reason.take()));
                entry.view.mode = Mode::Draining;
                entry.view.reason = Some(Reason::no_work());
            }
            self.hold_named(position, false).await;
        } else {
            match self.named[position].before_no_new_tasks.take() {
                Some((mode, reason)) => {
                    if self.release_named(position).await {
                        let entry = &mut self.named[position];
                        entry.view.mode = mode;
                        entry.view.reason = reason;
                    } else {
                        // The relay is still drained: the window keeps
                        // showing that, and turning "no new tasks" off
                        // again tries the release again.
                        self.named[position].before_no_new_tasks = Some((mode, reason));
                    }
                }
                None => {
                    // Without a contributor's drain to undo there is
                    // nothing to restore, as the own relay's arm does
                    // nothing here: a release would also undo the hold a
                    // quit that finishes first put on. The next poll shows
                    // what the relay does.
                }
            }
        }
        self.broadcast_state().await;
        Ok(())
    }

    /// Stop the relay saved as `name` — or, with `finish_first`, drain it
    /// and let the poll stop it once its task is done — and keep the
    /// service running for the others.
    async fn handle_quit_named(&mut self, name: &str, finish_first: bool) -> Result<()> {
        // As in `handle_set_no_new_tasks`.
        let own = self.relay.as_ref().is_some_and(|relay| relay.profile() == name);
        let runs = own || self.named.iter().any(|entry| entry.name == name);
        if let Some(error) = self.start_in_progress().filter(|_| !runs) {
            self.outbox.push(error);
            return Ok(());
        }
        // The hive's own relay goes by its name too: the card of a slow
        // start cancels with it, also when the start has just finished.
        if own {
            self.quit_own_relay(finish_first, None).await;
            self.broadcast_state().await;
            return Ok(());
        }
        let Some(position) = self.named.iter().position(|entry| entry.name == name) else {
            self.outbox.push(Self::no_relay_error(name));
            return Ok(());
        };
        let Some(client) = self.hive_client.clone() else {
            return Ok(());
        };
        let busy = self.named[position].busy();
        if busy && finish_first {
            // Drain the relay: the task running finishes, no new one starts,
            // and the poll stops the relay once it is done. A paused task is
            // continued first — a frozen task never finishes.
            let entry = &mut self.named[position];
            if !entry.quitting {
                log_stop_asked(Some(name), None, FINISHES_FIRST);
            }
            entry.quitting = true;
            entry.before_no_new_tasks = None;
            entry.view.mode = Mode::Draining;
            entry.view.reason = Some(Reason::no_work());
            self.resume_named(position).await;
            self.hold_named(position, true).await;
        } else {
            // Stop at once. A quit that finishes first without a task that
            // could finish is done at once too: there is nothing to wait
            // for and nothing to drain.
            log_stop_asked(Some(name), None, HANDS_BACK);
            self.finish_named_quit(position, &client).await;
        }
        self.broadcast_state().await;
        Ok(())
    }

    /// Continue the task a pause froze on the relay at `position`, the way
    /// Resume or going back to work does; a resume that fails says so, and
    /// the next poll shows what the relay is really doing.
    async fn resume_named(&mut self, position: usize) {
        let Some(client) = self.hive_client.clone() else {
            return;
        };
        let name = self.named[position].name.clone();
        let mut relay = self.named[position].relay.clone();
        let resumed = tokio::task::spawn_blocking(move || {
            let resumed = relay.resume(client.as_ref());
            (relay, resumed)
        })
        .await;
        match resumed {
            Ok((relay, Ok(()))) => self.named[position].relay = relay,
            Ok((relay, Err(e))) => {
                self.named[position].relay = relay;
                warn!("Cannot continue the paused task on {name}: {}", e);
                self.outbox.push(Event::Error {
                    code: "RELAY_RESUME_FAILED".to_string(),
                    text: format!("The paused task could not be continued: {e}"),
                });
            }
            Err(e) => warn!("Resuming the relay {name} failed: {}", e),
        }
    }

    /// Drain the relay at `position` for a contributor's choice — "no new
    /// tasks", or with `stops` a quit that finishes first — so it takes no
    /// new work.
    async fn hold_named(&mut self, position: usize, stops: bool) {
        let Some(client) = self.hive_client.clone() else {
            return;
        };
        let mut relay = self.named[position].relay.clone();
        let held = tokio::task::spawn_blocking(move || {
            let held = if stops { relay.finish(client.as_ref()) } else { relay.hold(client.as_ref()) };
            (relay, held)
        })
        .await;
        match held {
            Ok((relay, Ok(()))) => self.named[position].relay = relay,
            Ok((relay, Err(e))) => {
                self.named[position].relay = relay;
                self.named_drain_failed(position, &e).await;
            }
            Err(e) => self.named_drain_failed(position, &format!("{e}")).await,
        }
    }

    /// Say a contributor's drain of the relay at `position` did not take:
    /// the mode the window showed for it is not true, so its row asks for
    /// attention instead.
    async fn named_drain_failed(&mut self, position: usize, error: impl std::fmt::Display) {
        warn!("Cannot drain the relay: {}", error);
        let entry = &mut self.named[position];
        entry.quitting = false;
        entry.before_no_new_tasks = None;
        entry.view.mode = Mode::NeedsAttention;
        entry.view.reason = None;
        self.outbox.push(Event::Error {
            code: "RELAY_DRAIN_FAILED".to_string(),
            text: format!("The relay could not be drained and may still take work: {error}"),
        });
    }

    /// Let the relay at `position` take new work again, the way turning "no
    /// new tasks" off does. Returns `false` only when the release failed, so
    /// the relay is still drained.
    async fn release_named(&mut self, position: usize) -> bool {
        let Some(client) = self.hive_client.clone() else {
            return true;
        };
        let name = self.named[position].name.clone();
        let mut relay = self.named[position].relay.clone();
        let released = tokio::task::spawn_blocking(move || {
            let released = relay.release(client.as_ref());
            (relay, released)
        })
        .await;
        match released {
            Ok((relay, Ok(()))) => {
                self.named[position].relay = relay;
                true
            }
            Ok((relay, Err(e))) => {
                self.named[position].relay = relay;
                warn!("Cannot let the relay {name} take work again: {}", e);
                self.outbox.push(Event::Error {
                    code: "RELAY_RESUME_FAILED".to_string(),
                    text: format!("The relay could not take new work again: {e}"),
                });
                false
            }
            Err(e) => {
                warn!("Releasing the relay {name}'s drain failed: {}", e);
                true
            }
        }
    }

    /// Set the agent role the relay saved as `name` asks its hive for the
    /// next time it starts. The role is kept per relay name, so each relay
    /// keeps its own; a running relay keeps the role it started with.
    async fn handle_set_role_named(&mut self, name: &str, role: Option<String>) -> Result<()> {
        let Some(name) = self.checked_relay_name(name) else {
            return Ok(());
        };
        let name = name.as_str();
        let role = match crate::settings::normalize_role(role.as_deref().unwrap_or("")) {
            Ok(role) => role,
            Err(text) => {
                self.outbox.push(Event::Error {
                    code: "INVALID_ROLE".to_string(),
                    text,
                });
                return Ok(());
            }
        };
        self.save_change(|settings| settings.set_relay_role(name, role))?;
        self.broadcast_state().await;
        Ok(())
    }

    /// Save a second, named relay for the joined hive (hivectl `hives add
    /// <hive> --relay <name>`), with its own role, model and effort.
    /// Without a model and effort it gets the ones saved for the hive's own
    /// relay, and without an AI tool the one Forager lends. hivectl keeps them
    /// with the relay, so they are not saved in Forager's settings as well. Starting it is a Start naming it.
    async fn handle_add_relay(
        &mut self,
        name: String,
        role: Option<String>,
        model: String,
        effort: String,
        tool: Option<String>,
    ) -> Result<()> {
        let Some(hive) = self.state.hive.as_ref().map(|h| h.hive_name.clone()) else {
            self.outbox.push(Event::Error {
                code: "NO_HIVE".to_string(),
                text: "Join a hive before adding a relay for it".to_string(),
            });
            return Ok(());
        };
        let Some(client) = self.hive_client.clone() else {
            self.outbox.push(Event::Error {
                code: "NO_HIVE".to_string(),
                text: "Join a hive before adding a relay for it".to_string(),
            });
            return Ok(());
        };
        if let Some(error) = self.start_in_progress() {
            self.outbox.push(error);
            return Ok(());
        }
        let tool = tool.unwrap_or_else(|| self.tool().to_string());
        if tools::find(&tool).is_none() {
            self.outbox.push(unknown_tool(&tool));
            return Ok(());
        }
        // The name keys hivectl's instance directory and the role setting,
        // and travels to hivectl as an argument: it gets the same rules a
        // role name gets.
        let Some(name) = self.checked_relay_name(&name) else {
            return Ok(());
        };
        if name.eq_ignore_ascii_case(&hive) {
            self.outbox.push(Event::Error {
                code: "RELAY_EXISTS".to_string(),
                text: format!(
                    "The hive's own relay already runs under the name {name}; choose another for the second one"
                ),
            });
            return Ok(());
        }
        if self.named.iter().any(|entry| entry.name == name) {
            self.outbox.push(Event::Error {
                code: "RELAY_EXISTS".to_string(),
                text: format!("A relay named {name} is already running under Forager"),
            });
            return Ok(());
        }
        let role = match crate::settings::normalize_role(role.as_deref().unwrap_or("")) {
            Ok(role) => role,
            Err(text) => {
                self.outbox.push(Event::Error {
                    code: "INVALID_ROLE".to_string(),
                    text,
                });
                return Ok(());
            }
        };
        let model = match crate::settings::checked_model(&model, &effort) {
            // It is given none.
            _ if tools::chooses_model(&tool) => Default::default(),
            Ok(Some(model)) => model,
            Ok(None) => match self.settings.model_for_tool(&hive, &tool) {
                Some(model) => model,
                None => {
                    self.outbox.push(Event::Error {
                        code: "MODEL_REQUIRED".to_string(),
                        text: "Choose a model and effort for the relay".to_string(),
                    });
                    return Ok(());
                }
            },
            Err(text) => {
                self.outbox.push(Event::Error {
                    code: "INVALID_MODEL".to_string(),
                    text,
                });
                return Ok(());
            }
        };
        // A name that is a joined hive's profile — the joined hive's own
        // is refused above, so this is another hive's — is refused too:
        // hivectl resolves the profiles before relay names, so the relay
        // would be commanded as that hive, and a later removal would
        // delete its profile and registration token.
        let list_client = client.clone();
        let wanted = name.clone();
        let collision = tokio::task::spawn_blocking(move || {
            colliding_profile(list_client.as_ref(), &wanted)
        })
        .await;
        match collision {
            Ok(Ok(Some(profile))) => {
                self.outbox.push(Event::Error {
                    code: "RELAY_EXISTS".to_string(),
                    text: format!(
                        "{name} is the name of the joined hive {profile}, which hivectl commands instead of a relay; choose another name"
                    ),
                });
                return Ok(());
            }
            Ok(Ok(None)) => {}
            Ok(Err(e)) => {
                warn!("could not add the relay {name}: {e}");
                self.outbox.push(Event::Error {
                    code: "ADD_RELAY_FAILED".to_string(),
                    text: e.to_string(),
                });
                return Ok(());
            }
            Err(e) => {
                warn!("could not add the relay {name}: {e}");
                self.outbox.push(Event::Error {
                    code: "ADD_RELAY_FAILED".to_string(),
                    text: e.to_string(),
                });
                return Ok(());
            }
        }
        // hivectl asks the hive whether it accepts the relay, and sends the
        // registration token with it. The address is read again, as for a
        // start: it can be changed with hivectl while the service runs.
        let list_client = client.clone();
        match tokio::task::spawn_blocking(move || list_client.joined_hives()).await {
            Ok(Ok(profiles)) => self.follow_address(&profiles),
            Ok(Err(e)) => {
                warn!("could not add the relay {name}: {e}");
                self.outbox.push(Event::Error {
                    code: "ADD_RELAY_FAILED".to_string(),
                    text: e.to_string(),
                });
                return Ok(());
            }
            Err(e) => {
                warn!("could not add the relay {name}: {e}");
                self.outbox.push(Event::Error {
                    code: "ADD_RELAY_FAILED".to_string(),
                    text: e.to_string(),
                });
                return Ok(());
            }
        }
        let joined = self.state.hive.as_ref();
        if let Some((code, text)) =
            joined.and_then(|hive| self.http_not_accepted(&hive.hive_name, &hive.hub_url))
        {
            self.broadcast_state().await;
            self.outbox.push(Event::Error {
                code: code.to_string(),
                text,
            });
            return Ok(());
        }
        let added_with = tool.clone();
        // The name goes with the closure and comes back only when the add
        // works; the log of a failed add still needs it.
        let wanted = name.clone();
        let added = tokio::task::spawn_blocking(move || {
            let given = crate::hive::RelayModel {
                model: &model.model,
                effort: &model.effort,
            };
            client.hive_add_relay(&hive, &name, &tool, given).map(|_| name)
        })
        .await;
        match added {
            Ok(Ok(name)) => {
                self.settings.set_relay_role(&name, role);
                self.settings.set_relay_tool(&name, Some(&added_with));
                self.state.relay_tools = self.settings.relay_tools.clone();
                self.save_settings()?;
                self.broadcast_state().await;
            }
            Ok(Err(e)) => {
                warn!("could not add the relay {wanted}: {e}");
                self.outbox.push(Event::Error {
                    code: "ADD_RELAY_FAILED".to_string(),
                    text: e.to_string(),
                });
            }
            Err(e) => {
                warn!("could not add the relay {wanted}: {e}");
                self.outbox.push(Event::Error {
                    code: "ADD_RELAY_FAILED".to_string(),
                    text: e.to_string(),
                });
            }
        }
        Ok(())
    }

    /// Save what can be changed of a relay, for its next start. The hive's own
    /// relay has all of it in Forager's settings; hivectl has the model and
    /// effort of a named one.
    async fn handle_edit_relay(
        &mut self,
        name: String,
        role: Option<String>,
        model: String,
        effort: String,
        limits: crate::settings::RelayLimits,
        copies: Option<u32>,
    ) -> Result<()> {
        let refuse = |code: &str, text: String| Event::Error { code: code.to_string(), text };
        let hive = self.state.hive.as_ref().map(|h| h.hive_name.clone());
        let (Some(hive), Some(client)) = (hive, self.hive_client.clone()) else {
            let text = "Join a hive before changing one of its relays".to_string();
            self.outbox.push(refuse("NO_HIVE", text));
            return Ok(());
        };
        if let Some(error) = self.start_in_progress() {
            self.outbox.push(error);
            return Ok(());
        }
        // Everything is checked before anything is saved.
        let role = match crate::settings::normalize_role(role.as_deref().unwrap_or("")) {
            Ok(role) => role,
            Err(text) => {
                self.outbox.push(refuse("INVALID_ROLE", text));
                return Ok(());
            }
        };
        let choice = match crate::settings::checked_choice(&model, &effort) {
            Ok(choice) => choice,
            Err(text) => {
                self.outbox.push(refuse("INVALID_MODEL", text));
                return Ok(());
            }
        };
        if !limits.is_valid() {
            self.outbox.push(refuse("INVALID_LIMITS", "A limit has to be at least 1".to_string()));
            return Ok(());
        }
        if let Some(copies) = copies.filter(|copies| *copies != self.settings.copies(&name)) {
            if let Err((code, text)) = self.check_copies(&client, &name, copies).await {
                self.outbox.push(refuse(code, text));
                return Ok(());
            }
        }
        // What cannot be saved is not used.
        let before = self.settings.clone();
        if name.eq_ignore_ascii_case(&hive) {
            let own = Some(choice).filter(|choice| *choice != Default::default());
            self.settings.set_relay_model(&hive, own);
            self.settings.set_relay_role(&hive, role.clone());
            self.settings.set_limits(Some(&hive), limits);
            self.settings.set_copies(&hive, copies.unwrap_or(self.settings.copies(&hive)));
            self.save_settings().inspect_err(|_| self.settings = before)?;
            self.state.relay_model = self.settings.model_for(&hive);
            self.state.relay_role = role;
            self.retire_copies(&hive).await?;
            self.broadcast_state().await;
            return Ok(());
        }
        let Some(name) = self.checked_relay_name(&name) else {
            return Ok(());
        };
        // A name that is another hive's profile never reaches hivectl, as for
        // a start or a removal: it resolves the profiles before relay names.
        let (list_client, wanted) = (client.clone(), name.clone());
        let listed = tokio::task::spawn_blocking(move || -> Result<_, HiveError> {
            let profile = colliding_profile(list_client.as_ref(), &wanted)?;
            Ok((profile, saved_relay_name(list_client.as_ref(), &hive, &wanted)?))
        })
        .await;
        let saved = match listed {
            Ok(Ok((Some(profile), _))) => {
                let text = format!(
                    "{name} is the name of the joined hive {profile}, which hivectl would change instead of a relay; change the relay with hivectl in a shell"
                );
                self.outbox.push(refuse("NO_RELAY", text));
                return Ok(());
            }
            Ok(Ok((None, Some(saved)))) => saved,
            Ok(Ok((None, None))) => {
                let name = crate::settings::shown_name(&name);
                self.outbox.push(refuse("NO_RELAY", format!("No relay named {name} is saved")));
                return Ok(());
            }
            Ok(Err(e)) => {
                self.outbox.push(refuse("EDIT_RELAY_FAILED", e.to_string()));
                return Ok(());
            }
            Err(e) => {
                self.outbox.push(refuse("EDIT_RELAY_FAILED", e.to_string()));
                return Ok(());
            }
        };
        let tool = match self.named_relay_tool(&name).await {
            Ok(tool) => tool,
            Err(error) => {
                self.outbox.push(error);
                return Ok(());
            }
        };
        let has_model = !choice.model.is_empty();
        if has_model {
            // One an earlier Forager kept itself would be used instead.
            self.settings.forget_relay_model(&name, &tool);
        }
        self.settings.set_relay_role(&name, role);
        self.settings.set_relay_limits(&name, limits);
        self.settings.set_copies(&name, copies.unwrap_or(self.settings.copies(&name)));
        if let Err(e) = self.save_settings() {
            self.settings = before;
            return Err(e);
        }
        if has_model {
            let edited = tokio::task::spawn_blocking(move || {
                let model = crate::hive::RelayModel {
                    model: &choice.model,
                    effort: &choice.effort,
                };
                client.hive_edit_relay(&saved, &tool, model)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|done| done.map_err(|e| e.to_string()));
            if let Err(text) = edited {
                self.outbox.push(refuse("EDIT_RELAY_FAILED", text));
                self.settings = before;
                return self.save_settings();
            }
        }
        self.retire_copies(&name).await?;
        self.broadcast_state().await;
        Ok(())
    }

    /// Whether `relay` can run `copies` times at once, or why not.
    async fn check_copies(
        &self,
        client: &Arc<dyn Hive>,
        relay: &str,
        copies: u32,
    ) -> std::result::Result<(), (&'static str, String)> {
        use crate::settings::{MAX_COPIES, MAX_COPY_NAME_LENGTH, copy_name};
        if !(1..=MAX_COPIES).contains(&copies) {
            return Err(("INVALID_COPIES", format!("A relay can run 1 to {MAX_COPIES} times at once")));
        }
        if copies == 1 {
            return Ok(());
        }
        let last = copy_name(relay, copies);
        if last.len() > MAX_COPY_NAME_LENGTH {
            let text = format!(
                "The name {last} is longer than the {MAX_COPY_NAME_LENGTH} characters a hive keeps, so the copies could not be told apart. Add a relay with a shorter name for this"
            );
            return Err(("INVALID_COPIES", text));
        }
        let failed = |text: String| ("EDIT_RELAY_FAILED", text);
        let asked = client.clone();
        let read = tokio::task::spawn_blocking(move || {
            asked.capabilities().and_then(|can| Ok((can, asked.joined_hives()?)))
        });
        let (can, hives) = read
            .await
            .map_err(|e| failed(e.to_string()))?
            .map_err(|e| failed(e.to_string()))?;
        if !can.hivectl_relay_copies {
            let text = "this hivectl cannot run copies of a relay. Update hivectl".to_string();
            return Err(("COPIES_UNSUPPORTED", text));
        }
        let mut names = hives.iter().flat_map(|hive| hive.relays.iter().chain([&hive.name]));
        let taken = names.find(|name| {
            let copy = crate::settings::copy_of(name);
            copy.is_some_and(|(of, number)| of.eq_ignore_ascii_case(relay) && number <= copies)
        });
        match taken {
            Some(name) => Err((
                "INVALID_COPIES",
                format!("A copy would have the name {name}, which hivectl has saved for something else"),
            )),
            None => Ok(()),
        }
    }

    /// Whether `relay` is the joined hive's own.
    fn is_own(&self, relay: &str) -> bool {
        self.state.hive.as_ref().is_some_and(|hive| hive.hive_name.eq_ignore_ascii_case(relay))
    }

    /// Whether `relay` runs and nobody asked it to stop.
    fn lends(&self, relay: &str) -> bool {
        if self.exiting || self.leaving {
            return false;
        }
        if self.is_own(relay) {
            // As in `after_task`: a poll leaves a copy behind.
            return (self.relay.is_some() || self.relay_backup.is_some()) && !self.quitting;
        }
        self.named.iter().any(|entry| entry.name.eq_ignore_ascii_case(relay) && !entry.quitting)
    }

    /// Whether `name` is a copy above the number that its relay runs.
    fn is_taken_away(&self, name: &str) -> bool {
        crate::settings::copy_of(name)
            .is_some_and(|(relay, number)| number > self.settings.copies(relay))
    }

    /// Say why the relay `name` ended by itself, when it is a copy that should
    /// run. One that took its new tasks ended as it should.
    fn miss_copy(&mut self, name: &str, reason: &Reason) {
        if self.is_taken_away(name) || matches!(reason, Reason::TasksTaken { .. }) {
            return;
        }
        if let Some((relay, number)) = crate::settings::copy_of(name) {
            self.want_copy(relay, number);
            let text = format!("{} stopped: {}.", crate::settings::shown_name(name), reason.text());
            self.state.copies_short.insert(relay.to_lowercase(), text);
        }
    }

    /// End the copies of `relay` above the number it runs. One that has a task
    /// finishes it first.
    async fn retire_copies(&mut self, relay: &str) -> Result<()> {
        let copies = self.settings.copies(relay);
        self.state.copies_short.remove(&relay.to_lowercase());
        let too_many = |name: &String| {
            let copy = crate::settings::copy_of(name);
            copy.is_some_and(|(of, number)| of.eq_ignore_ascii_case(relay) && number > copies)
        };
        let names: Vec<String> =
            self.named.iter().map(|entry| entry.name.clone()).filter(too_many).collect();
        for name in names {
            self.handle_quit_named(&name, true).await?;
        }
        self.renew_offer();
        Ok(())
    }

    /// The memory in GB that `relay`, and each copy of it, may use.
    pub(super) fn memory_of(&self, relay: &str) -> u64 {
        let hive = self.joined_hive_name().unwrap_or_default();
        let limits = self.settings.limits_for_relay(&hive, relay);
        limits.memory_gb.unwrap_or(crate::settings::HIVECTL_MEMORY_GB).into()
    }

    /// Whether "No new tasks" is on for `relay`.
    pub(super) fn takes_no_new_tasks(&self, relay: &str) -> bool {
        if self.is_own(relay) {
            return self.before_no_new_tasks.is_some();
        }
        let entry = self.named.iter().find(|entry| entry.name.eq_ignore_ascii_case(relay));
        entry.is_some_and(|entry| entry.before_no_new_tasks.is_some())
    }

    /// How many copies of `relay` should run.
    pub(super) fn copies(&self, relay: &str) -> u32 {
        self.settings.copies(relay)
    }

    /// Whether the copy `name` runs and nobody asked it to stop.
    fn copy_runs(&self, name: &str) -> bool {
        self.named.iter().any(|entry| entry.name.eq_ignore_ascii_case(name) && !entry.quitting)
    }

    /// Have the copy `number` of `relay` wait for its start.
    pub(super) fn want_copy(&mut self, relay: &str, number: u32) {
        self.waiting_copies.entry(relay.to_lowercase()).or_default().numbers.insert(number);
    }

    /// Have every copy of `relay` that does not run wait for its start.
    pub(super) fn want_all_copies(&mut self, relay: &str) {
        for number in 2..=self.settings.copies(relay) {
            self.want_copy(relay, number);
        }
    }

    /// Before `name` is stopped: when it is a copy, it waits for its start no
    /// more, and when it is a relay, none of its copies does.
    pub(super) fn give_up_copies(&mut self, name: &str) {
        self.waiting_copies.remove(&name.to_lowercase());
        let own = self.joined_hive_name();
        if let Some((relay, number)) = crate::settings::copy_beside(name, own.as_deref()) {
            if let Some(waiting) = self.waiting_copies.get_mut(&relay.to_lowercase()) {
                waiting.numbers.remove(&number);
            }
        }
    }

    /// Before every relay is stopped: no copy waits for its start any more.
    pub(super) fn give_up_all_copies(&mut self) {
        self.waiting_copies.clear();
    }

    /// The relays whose copies "No new tasks" held back and does no more.
    pub(super) fn freed_copies(&self) -> Vec<String> {
        let held = self.waiting_copies.iter().filter(|(_, waiting)| waiting.held);
        let freed = held.filter(|(relay, _)| self.lends(relay) && !self.takes_no_new_tasks(relay));
        freed.map(|(relay, _)| self.spelled(relay)).collect()
    }

    /// The relay `relay` as it is written where it runs.
    fn spelled(&self, relay: &str) -> String {
        let own = self.joined_hive_name();
        let mut names = own.into_iter().chain(self.named.iter().map(|entry| entry.name.clone()));
        names.find(|name| name.eq_ignore_ascii_case(relay)).unwrap_or_else(|| relay.to_string())
    }

    /// The first copy of `relay` after number `after` that waits for its start.
    pub(super) fn next_copy(&mut self, relay: &str, after: u32) -> Option<NextCopy> {
        let copies = self.settings.copies(relay);
        let runs = |number| self.copy_runs(&crate::settings::copy_name(relay, number));
        let mut numbers = self.waiting_copies.get(&relay.to_lowercase())?.numbers.clone();
        numbers.retain(|number| *number <= copies && !runs(*number));
        let next = numbers.iter().copied().find(|number| *number > after);
        let next = next.filter(|_| self.lends(relay));
        let held = next.is_some() && self.takes_no_new_tasks(relay);
        self.waiting_copies.insert(relay.to_lowercase(), WaitingCopies { numbers, held });
        let number = next?;
        let name = crate::settings::copy_name(relay, number);
        // One that still finishes its task has its memory already.
        let finishes = self.named.iter().any(|entry| entry.name.eq_ignore_ascii_case(&name));
        let memory = if finishes { 0 } else { self.memory_of(relay) };
        Some(NextCopy { name, number, memory, held })
    }

    /// Record why no more copies of `relay` were started, or that all of them
    /// run. `last` is the number of the one tried last: when it does not wait
    /// any more, that is no news. Returns the events to publish.
    pub(super) async fn copies_started(
        &mut self,
        relay: &str,
        last: u32,
        short: Option<String>,
    ) -> Vec<Event> {
        self.outbox.clear();
        let missing = self.next_copy(relay, last - 1).is_some_and(|next| next.number == last);
        let short = short.filter(|_| missing);
        let relay = relay.to_lowercase();
        if self.state.copies_short.get(&relay) != short.as_ref() {
            match short {
                Some(text) => self.state.copies_short.insert(relay, text),
                None => self.state.copies_short.remove(&relay),
            };
            self.broadcast_state().await;
        }
        std::mem::take(&mut self.outbox)
    }

    /// Remove the relay saved as `name`, stopping it first if Forager
    /// supervises it, and take its role setting with it.
    async fn handle_remove_relay(&mut self, name: String) -> Result<()> {
        let Some(hive) = self.state.hive.as_ref().map(|h| h.hive_name.clone()) else {
            self.outbox.push(Event::Error {
                code: "NO_HIVE".to_string(),
                text: "Join a hive before removing one of its relays".to_string(),
            });
            return Ok(());
        };
        let Some(client) = self.hive_client.clone() else {
            self.outbox.push(Event::Error {
                code: "NO_HIVE".to_string(),
                text: "Join a hive before removing one of its relays".to_string(),
            });
            return Ok(());
        };
        if let Some(error) = self.start_in_progress() {
            self.outbox.push(error);
            return Ok(());
        }
        // The name reaches hivectl as an argument and keys its instance
        // directory: it gets the same rules a role name gets.
        let Some(name) = self.checked_relay_name(&name) else {
            return Ok(());
        };
        // `hivectl hives remove` resolves hive profiles first, so the
        // hive's own name would delete the joined hive's profile and its
        // registration token instead of a relay.
        if name.eq_ignore_ascii_case(&hive) {
            self.outbox.push(Event::Error {
                code: "NO_RELAY".to_string(),
                text: format!(
                    "{name} is the hive's own relay, not a named one; it is not removed here"
                ),
            });
            return Ok(());
        }
        // A name that is a hive's profile — the joined hive's own is
        // refused above, so this is another hive's — never reaches
        // `hives remove`: hivectl resolves the profiles before relay
        // names, so it would delete that hive's profile and registration
        // token instead of the relay.
        let list_client = client.clone();
        let wanted = name.clone();
        let collision = tokio::task::spawn_blocking(move || {
            colliding_profile(list_client.as_ref(), &wanted)
        })
        .await;
        match collision {
            Ok(Ok(Some(profile))) => {
                self.outbox.push(Event::Error {
                    code: "NO_RELAY".to_string(),
                    text: format!(
                        "{name} is the name of the joined hive {profile}, which hivectl would remove instead of a relay; take the relay out with hivectl in a shell"
                    ),
                });
                return Ok(());
            }
            Ok(Ok(None)) => {}
            Ok(Err(e)) => {
                warn!("could not remove the relay {name}: {e}");
                self.outbox.push(Event::Error {
                    code: "REMOVE_RELAY_FAILED".to_string(),
                    text: e.to_string(),
                });
                return Ok(());
            }
            Err(e) => {
                warn!("could not remove the relay {name}: {e}");
                self.outbox.push(Event::Error {
                    code: "REMOVE_RELAY_FAILED".to_string(),
                    text: e.to_string(),
                });
                return Ok(());
            }
        }
        // Its copies go first: hivectl knows them by the saved relay.
        let is_copy = |other: &String| {
            crate::settings::copy_of(other).is_some_and(|(of, _)| of.eq_ignore_ascii_case(&name))
        };
        while let Some(position) = self.named.iter().position(|entry| is_copy(&entry.name)) {
            let copy = self.named[position].name.clone();
            log_stop_asked(Some(&copy), None, HANDS_BACK);
            self.finish_named_quit(position, &client).await;
            if self.named.iter().any(|entry| entry.name == copy) {
                self.broadcast_state().await;
                return Ok(());
            }
        }
        let was_supervised = self.named.iter().any(|entry| entry.name == name);
        if let Some(position) = self.named.iter().position(|entry| entry.name == name) {
            // Stop it first, as a quit does; a stop that fails refuses the
            // removal, since the relay may still take work.
            log_stop_asked(Some(&name), None, HANDS_BACK);
            self.finish_named_quit(position, &client).await;
            if self.named.iter().any(|entry| entry.name == name) {
                self.broadcast_state().await;
                return Ok(());
            }
        }
        // `hivectl hives remove` also resolves the name against the hive
        // profiles, and deletes a hive's registration token with it: only a
        // relay hivectl lists for the joined hive, or one Forager supervised
        // a moment ago, goes through.
        let name = if was_supervised {
            name
        } else {
            let list_client = client.clone();
            let list_hive = hive.clone();
            let wanted = name.clone();
            let saved = tokio::task::spawn_blocking(move || {
                saved_relay_name(list_client.as_ref(), &list_hive, &wanted)
            })
            .await;
            match saved {
                Ok(Ok(Some(saved))) => saved,
                Ok(Ok(None)) => {
                    self.outbox.push(Event::Error {
                        code: "NO_RELAY".to_string(),
                        text: format!("No relay named {name} is saved for {hive}"),
                    });
                    return Ok(());
                }
                Ok(Err(e)) => {
                    warn!("could not remove the relay {name}: {e}");
                    self.outbox.push(Event::Error {
                        code: "REMOVE_RELAY_FAILED".to_string(),
                        text: e.to_string(),
                    });
                    return Ok(());
                }
                Err(e) => {
                    warn!("could not remove the relay {name}: {e}");
                    self.outbox.push(Event::Error {
                        code: "REMOVE_RELAY_FAILED".to_string(),
                        text: e.to_string(),
                    });
                    return Ok(());
                }
            }
        };
        // Whoever removes a relay has seen that it ended.
        self.forget_ended(&name);
        let remove_name = name.clone();
        let removed =
            tokio::task::spawn_blocking(move || client.hive_remove_relay(&remove_name)).await;
        if matches!(removed, Ok(Ok(()))) {
            self.named_unanswered.remove(&name);
            self.named_to_resume.remove(&name);
            self.renew_offer();
        }
        match removed {
            Ok(Ok(())) => {
                self.settings.set_relay_tool(&name, None);
                self.settings.set_relay_limits(&name, Default::default());
                self.settings.set_copies(&name, 1);
                self.state.relay_tools = self.settings.relay_tools.clone();
                // `name` has the case hivectl saved it in; the role is kept
                // under the lowercase name.
                self.settings.set_relay_role(&name.to_lowercase(), None);
                let saved = self.save_settings();
                self.broadcast_state().await;
                if let Err(e) = saved {
                    self.outbox.push(Event::Error {
                        code: "command_failed".to_string(),
                        text: e.to_string(),
                    });
                }
            }
            Ok(Err(e)) => {
                // It may have been stopped for this.
                self.broadcast_state().await;
                warn!("could not remove the relay {name}: {e}");
                self.outbox.push(Event::Error {
                    code: "REMOVE_RELAY_FAILED".to_string(),
                    text: e.to_string(),
                });
            }
            Err(e) => {
                self.broadcast_state().await;
                warn!("could not remove the relay {name}: {e}");
                self.outbox.push(Event::Error {
                    code: "REMOVE_RELAY_FAILED".to_string(),
                    text: e.to_string(),
                });
            }
        }
        Ok(())
    }

    async fn handle_update_settings(
        &mut self,
        quota_reserve_percent: Option<u8>,
        start_at_login: Option<bool>,
        skin: Option<String>,
    ) -> Result<()> {
        if let Some(skin) = skin {
            if !crate::skin::is_choice(&skin) {
                let text = format!("Forager does not know the skin {skin:?}");
                self.outbox.push(Event::Error { code: "UNKNOWN_SKIN".into(), text });
                return Ok(());
            }
            let skin = Some(skin).filter(|skin| skin != crate::skin::OF_THE_HIVE);
            self.save_change(|settings| settings.skin = skin.clone())?;
            self.state.skin = skin;
        }
        if let Some(p) = quota_reserve_percent {
            let p = p.min(100);
            // Saved first: a reserve that cannot be saved is not applied.
            self.save_change(|settings| settings.quota_reserve_percent = p)?;
            self.state.quota_reserve_percent = Some(p);
            if let Some(quota) = &mut self.state.quota {
                quota.reserve_percent = p;
            }
            if let Some(relay) = &mut self.relay {
                relay.set_reserve_percent(p);
            }
            // The reserve is one setting for every relay: they share one AI
            // account, so each relay is held at the same threshold and none
            // can spend past it while another waits for a reset.
            for entry in &mut self.named {
                entry.relay.set_reserve_percent(p);
                if let Some(quota) = entry.view.quota.as_mut() {
                    quota.reserve_percent = p;
                }
            }
        }
        // The service is the only writer of the settings file: the window's
        // choice of starting at login is saved through it, like every other.
        if let Some(enabled) = start_at_login {
            self.save_change(|settings| settings.start_at_login = enabled)?;
        }
        self.broadcast_state().await;
        Ok(())
    }

    /// Set the agent role the joined hive's relay asks for. The role is
    /// kept per relay, under the name the relay is saved as, so another
    /// relay keeps its own. A relay that is running keeps the role it
    /// started with (hivectl reports no change for a relay that is already
    /// up); the new one applies the next time it starts.
    async fn handle_set_role(&mut self, role: Option<String>) -> Result<()> {
        let Some(relay) = self.state.hive.as_ref().map(|h| h.hive_name.clone()) else {
            self.outbox.push(Event::Error {
                code: "NO_HIVE".to_string(),
                text: "Join a hive before choosing a role for its relay".to_string(),
            });
            return Ok(());
        };
        let role = match crate::settings::normalize_role(role.as_deref().unwrap_or("")) {
            Ok(role) => role,
            Err(text) => {
                self.outbox.push(Event::Error {
                    code: "INVALID_ROLE".to_string(),
                    text,
                });
                return Ok(());
            }
        };
        self.save_change(|settings| settings.set_relay_role(&relay, role.clone()))?;
        self.state.relay_role = role;
        self.broadcast_state().await;
        Ok(())
    }

    /// Save the model and effort the relay of `hive` is given the next
    /// time it starts. `hive` must be the joined hive: the window checked
    /// the choice against that hive's rules, so it is never saved for
    /// another. The choice is kept per relay, under the name the relay is
    /// saved as, beside its role and apart from it. An empty model or effort
    /// follows the default. A relay that is running keeps what
    /// it started with; the new choice applies the next time it starts.
    async fn handle_set_model(
        &mut self,
        hive: String,
        model: String,
        effort: String,
    ) -> Result<()> {
        let joined = self.state.hive.as_ref().map(|h| h.hive_name.as_str());
        if joined != Some(hive.as_str()) {
            self.outbox.push(Event::Error {
                code: "MODEL_NOT_JOINED".to_string(),
                text: format!("Join {hive} before choosing a model and effort for it"),
            });
            return Ok(());
        }
        let choice = match crate::settings::checked_choice(&model, &effort) {
            Ok(choice) => choice,
            Err(text) => {
                self.outbox.push(Event::Error {
                    code: "INVALID_MODEL".to_string(),
                    text,
                });
                return Ok(());
            }
        };
        let own = Some(choice).filter(|c| *c != Default::default());
        self.save_change(|settings| settings.set_relay_model(&hive, own))?;
        self.state.relay_model = self.settings.model_for(&hive);
        self.broadcast_state().await;
        Ok(())
    }

    /// Save the default model and effort for the default AI tool. A hive with
    /// none of its own follows them from its next start; a relay that is
    /// running keeps what it started with.
    async fn handle_set_default_model(&mut self, model: String, effort: String) -> Result<()> {
        let choice = match crate::settings::checked_choice(&model, &effort) {
            Ok(choice) => choice,
            Err(text) => {
                self.outbox.push(Event::Error { code: "INVALID_MODEL".to_string(), text });
                return Ok(());
            }
        };
        // Saved first: a default that cannot be saved is not used.
        let before = self.settings.default_model();
        self.settings.set_default_model(choice);
        if let Err(e) = self.save_settings() {
            self.settings.set_default_model(before);
            return Err(e);
        }
        if let Some(hive) = &self.state.hive {
            self.state.relay_model = self.settings.model_for(&hive.hive_name);
        }
        self.broadcast_state().await;
        Ok(())
    }

    /// Set the limits of the relays of `hive`, or the defaults without one. A
    /// relay that is running keeps the limits it was started with.
    async fn handle_set_limits(
        &mut self,
        hive: Option<String>,
        limits: crate::settings::RelayLimits,
    ) -> Result<()> {
        let joined = self.state.hive.as_ref().map(|h| h.hive_name.as_str());
        let refusal = match hive.as_deref() {
            Some(name) if joined != Some(name) => {
                Some(("LIMITS_NOT_JOINED", format!("Join {name} before setting limits for it")))
            }
            _ if !limits.is_valid() => {
                Some(("INVALID_LIMITS", "A limit has to be at least 1".to_string()))
            }
            _ => None,
        };
        if let Some((code, text)) = refusal {
            self.outbox.push(Event::Error { code: code.to_string(), text });
            return Ok(());
        }
        // Saved first: limits that cannot be saved are not used.
        let before = match hive.as_deref() {
            Some(name) => self.settings.own_limits(name),
            None => self.settings.default_limits,
        };
        self.settings.set_limits(hive.as_deref(), limits);
        if let Err(e) = self.save_settings() {
            self.settings.set_limits(hive.as_deref(), before);
            return Err(e);
        }
        self.broadcast_state().await;
        Ok(())
    }

    /// Whether the contributor agreed to the consent statement.
    fn consent(&self) -> CheckResult {
        if self.settings.has_consent() {
            CheckResult::Ok
        } else {
            CheckResult::Missing {
                fix: "Review and confirm the consent statement".to_string(),
            }
        }
    }

    /// Choose the AI tool of `hive`, the joined one, or without it the default
    /// for every hive without its own; an empty `tool` has the hive follow the
    /// default. The model and effort shown become the ones saved for the new
    /// tool. Refused while a relay runs that would go on with the old tool.
    async fn handle_set_tool(&mut self, hive: Option<String>, tool: String) -> Result<()> {
        let joined = self.state.hive.as_ref().map(|h| h.hive_name.as_str());
        if let Some(name) = hive.as_deref().filter(|name| joined != Some(*name)) {
            self.outbox.push(Event::Error {
                code: "TOOL_NOT_JOINED".to_string(),
                text: format!("Join {name} before choosing an AI tool for it"),
            });
            return Ok(());
        }
        let follows = hive.is_some() && tool.is_empty();
        if !follows && tools::find(&tool).is_none() {
            self.outbox.push(unknown_tool(&tool));
            return Ok(());
        }
        if let Some(error) = self.start_in_progress() {
            self.outbox.push(error);
            return Ok(());
        }
        let running = self.tool().to_string();
        let before = (self.settings.tool.clone(), self.settings.hive_tools.clone());
        self.settings.set_tool(hive.as_deref(), &tool);
        let changed = self.tool() != running;
        if changed && (self.relay.is_some() || !self.named.is_empty()) {
            (self.settings.tool, self.settings.hive_tools) = before;
            self.outbox.push(Event::Error {
                code: "TOOL_WHILE_RUNNING".to_string(),
                text: "Stop contributing before you change the AI tool".to_string(),
            });
            return Ok(());
        }
        // Saved first: a tool that cannot be saved is not used.
        if let Err(e) = self.save_settings() {
            (self.settings.tool, self.settings.hive_tools) = before;
            return Err(e);
        }
        if let Some(hive) = self.state.hive.as_ref().map(|h| h.hive_name.clone()) {
            self.state.relay_model = self.settings.model_for(&hive);
        }
        let offered = self.offers_to_resume() && !self.to_resume().is_empty();
        // What stopped the other tool's relay says nothing about this one. The
        // relays that ran until a restart can still be started again.
        if changed && !offered && self.state.mode == Mode::NeedsAttention {
            self.state.mode = Mode::Idle;
            self.state.reason = None;
        }
        self.broadcast_state().await;
        Ok(())
    }

    /// Save after how many new tasks a relay of `tool` ends. A relay that runs
    /// keeps the limit it was started with.
    async fn handle_set_task_limit(&mut self, tool: &str, limit: u32) -> Result<()> {
        let refused = if crate::tools::find(tool).is_none() {
            Some(("UNKNOWN_TOOL", format!("Forager does not know the AI tool {tool:?}")))
        } else if crate::tools::usage_is_readable(tool) {
            Some(("NO_TASK_LIMIT", format!("{tool} keeps a share of your usage, not a number of tasks")))
        } else if limit > crate::settings::MAX_TASK_LIMIT {
            let most = crate::settings::MAX_TASK_LIMIT;
            Some(("INVALID_TASK_LIMIT", format!("The most new tasks to choose is {most}")))
        } else {
            None
        };
        if let Some((code, text)) = refused {
            let code = code.to_string();
            self.outbox.push(Event::Error { code, text });
            return Ok(());
        }
        // Saved first: a limit that cannot be saved is not used.
        let before = self.settings.task_limits.insert(tool.to_string(), limit);
        if let Err(e) = self.save_settings() {
            match before {
                Some(before) => self.settings.task_limits.insert(tool.to_string(), before),
                None => self.settings.task_limits.remove(tool),
            };
            return Err(e);
        }
        self.broadcast_state().await;
        Ok(())
    }

    /// Why joining `hive` must wait, if it must: switching hives while a
    /// task may be running would carry work on without the new hive's
    /// consent. A relay start running outside the state lock also holds a
    /// join back, so the start's hive and consent are not replaced under it.
    ///
    /// Joining a hive named like a supervised named relay is refused as
    /// well: hivectl resolves a relay name against the hive profiles
    /// first, so once the join creates that profile, stopping, polling or
    /// pausing the relay would command the new hive instead, and the
    /// relay would run on unsupervised. It is the add-time rule against a
    /// relay named like a joined hive's profile, in the other order.
    pub fn join_refusal(&self, hive: &str) -> Option<Event> {
        if let Some(error) = self.start_in_progress() {
            return Some(error);
        }
        let wanted = hive.trim();
        if let Some(entry) = self
            .named
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(wanted))
        {
            return Some(Event::Error {
                code: "RELAY_EXISTS".to_string(),
                text: format!(
                    "Forager supervises a relay named {}, which hivectl would command as the hive {wanted} once joined. Remove that relay before joining {wanted}.",
                    entry.name
                ),
            });
        }

        // A drain that "no new tasks" started from an idle service has no
        // task to carry on. One started under a warning may have one.
        let idle_drain = matches!(
            &self.before_no_new_tasks,
            Some((mode @ (Mode::Idle | Mode::NeedsAttention), _))
                if !busy(*mode, self.state.works())
        );
        let busy = match self.state.mode {
            Mode::Working | Mode::Paused => true,
            Mode::Draining => !idle_drain,
            Mode::Idle | Mode::NeedsAttention => {
                busy(self.state.mode, self.state.works())
            }
        };
        // A named relay with a task in flight holds a switch back just as
        // much: its work would carry on without the new hive's consent.
        let named_busy = self.named.iter().any(|entry| {
            matches!(entry.view.mode, Mode::Working | Mode::Paused)
                || (entry.view.works() && entry.busy())
        });
        let current = self.state.hive.as_ref().map(|h| h.hive_name.as_str());
        if (busy || named_busy) && current.is_some_and(|name| !name.eq_ignore_ascii_case(hive)) {
            return Some(Event::Error {
                code: "SWITCH_WHILE_WORKING".to_string(),
                text: format!(
                    "Forager is working for {}. Stop it, or let it finish, before choosing {hive}.",
                    current.unwrap_or_default()
                ),
            });
        }
        None
    }

    /// The joined hive's name, for checks that run outside the state lock.
    pub fn joined_hive_name(&self) -> Option<String> {
        self.state.hive.as_ref().map(|h| h.hive_name.clone())
    }

    /// Give up the relay start [`Self::begin_start_named`] handed out,
    /// before it ran: no relay was launched, and `text` says why.
    pub fn abort_start(&mut self, code: &str, text: String) -> Vec<Event> {
        self.outbox.clear();
        self.named_starting = None;
        self.save_named_running();
        if self.starting.take() == Some(StartKind::Own) {
            self.own_did_not_start();
        }
        warn!("relay start refused: {code}");
        self.outbox.push(Event::Error {
            code: code.to_string(),
            text,
        });
        std::mem::take(&mut self.outbox)
    }

    /// `name` as a relay name, or `None` after queueing why it is not one.
    fn checked_relay_name(&mut self, name: &str) -> Option<String> {
        // A copy goes by its relay's name, which is checked as any other. The
        // hive's own can have characters that no other relay has.
        if let Some((relay, number)) = crate::settings::copy_of(name) {
            let relay = match self.joined_hive_name() {
                Some(hive) if hive.eq_ignore_ascii_case(relay) => hive,
                _ => self.checked_relay_name(relay)?,
            };
            return Some(crate::settings::copy_name(&relay, number));
        }
        let text = match crate::settings::normalize_role(name) {
            // A leading '-' would read as a flag to hivectl (`hives remove
            // -scan`), so it is refused here instead of being saved and
            // failing on every later control call.
            Ok(Some(name)) if name.starts_with('-') => {
                "A relay name cannot start with '-'".to_string()
            }
            Ok(Some(name)) => return Some(name),
            Ok(None) => "A relay name is required".to_string(),
            Err(_) => refused_relay_name(name),
        };
        self.outbox.push(Event::Error {
            code: "INVALID_RELAY_NAME".to_string(),
            text,
        });
        None
    }

    /// The error for a command that must wait for a relay start running
    /// outside the state lock, if one is running.
    fn start_in_progress(&self) -> Option<Event> {
        if self.starting == Some(StartKind::Adoption) {
            return Some(Self::still_starting_up());
        }
        self.starting.is_some().then(|| Event::Error {
            code: "START_IN_PROGRESS".to_string(),
            text: "Forager is still starting the relay. Try again in a moment.".to_string(),
        })
    }

    /// The error for a command that needs to know whether a relay already
    /// runs, while the service still looks for one.
    pub(super) fn still_starting_up() -> Event {
        Event::Error {
            code: "START_IN_PROGRESS".to_string(),
            text: STILL_STARTING_UP.to_string(),
        }
    }

    /// The way to hivectl, for running a join outside the state lock.
    pub fn hive_client(&self) -> Option<Arc<dyn Hive>> {
        self.hive_client.clone()
    }

    /// Record a join confirmed by [`join::join_hive`].
    /// Re-checks [`Self::join_refusal`], since the state may have changed
    /// while hivectl ran.
    pub async fn finish_join(
        &mut self,
        hive: String,
        result: Option<Result<HiveRef, HiveError>>,
    ) -> Vec<Event> {
        self.outbox.clear();
        if let Some(refusal) = self.join_refusal(&hive) {
            self.outbox.push(refusal);
            return std::mem::take(&mut self.outbox);
        }
        let joined = match result.unwrap_or_else(|| {
            Err(HiveError::SetupIncomplete(
                "Install hivectl to join a hive.".into(),
            ))
        }) {
            Ok(joined) => joined,
            Err(e) => {
                if crate::hive::hivectl::contains_token(&e.to_string()) {
                    warn!("could not join the hive: the error carries a token and is withheld");
                } else {
                    warn!("could not join the hive: {e}");
                }
                self.outbox.push(Event::Error {
                    code: e.join_refusal_code().to_string(),
                    text: e.to_string(),
                });
                return std::mem::take(&mut self.outbox);
            }
        };

        // A relay works for the hive it was started for. Choosing another
        // hive stops it first, so it takes no more work for the old hive
        // under the new hive's name; `join_refusal` has made sure no task
        // runs. A relay that cannot be stopped keeps the old hive.
        let switching = self
            .state
            .hive
            .as_ref()
            .is_some_and(|current| !current.hive_name.eq_ignore_ascii_case(&joined.hive_name));
        if switching {
            // The named relays run for the old hive too: stop them, so none
            // takes work for it under the new hive's consent. A stop that
            // fails keeps the old hive, as it does for the hive's own relay.
            let why = Some("another hive was joined");
            if let Some(client) = self.hive_client.clone() {
                for position in (0..self.named.len()).rev() {
                    log_stop_asked(Some(&self.named[position].name), why, HANDS_BACK);
                    self.finish_named_quit(position, &client).await;
                }
                let stop_failed = self.outbox.iter().any(|event| {
                    matches!(event, Event::Error { code, .. } if code == "RELAY_STOP_FAILED")
                });
                if stop_failed {
                    self.broadcast_state().await;
                    return std::mem::take(&mut self.outbox);
                }
            }
            if let (Some(client), Some(relay)) = (self.hive_client.clone(), self.relay.take()) {
                log_stop_asked(None, why, HANDS_BACK);
                self.finish_quit(relay, client).await;
                let stop_failed = self
                    .outbox
                    .iter()
                    .any(|event| matches!(event, Event::Error { code, .. } if code == "RELAY_STOP_FAILED"));
                if stop_failed {
                    self.broadcast_state().await;
                    return std::mem::take(&mut self.outbox);
                }
            }
        }

        if switching {
            // "Start again" is for the relays of the hive before.
            self.named_to_resume.clear();
            self.record_lending(false);
            self.renew_offer();
            self.save_named_running();
        }
        // Each hive's relay keeps its own role.
        self.state.relay_role = self.settings.relay_role(&joined.hive_name).map(str::to_string);
        // And its own model and effort.
        self.state.relay_model = self.settings.model_for(&joined.hive_name);
        self.record_chosen_hive(&joined.hive_name);
        self.hives_listed().await;
        self.state.hive = Some(joined);
        self.broadcast_state().await;
        std::mem::take(&mut self.outbox)
    }

    /// Record the hives hivectl has profiles for, read at service startup,
    /// so a restart does not forget the joined hive: without this, a
    /// service that starts again — at login, after a reboot, after a crash
    /// — begins from `initial_state()` and reports a healthy Idle while the
    /// contributor's setup lends nothing.
    ///
    /// The hive the contributor chose last becomes the joined hive (without
    /// one, or when hivectl no longer has it, the active profile, which the
    /// relay asks for work first, and failing that the first one listed).
    /// If the setup was lending before, the service asks for attention rather
    /// than silently auto-starting work: with one action that resumes it, or
    /// for the agreement first when it is missing. A hive joined, or work started, while
    /// the profiles were being read wins: nothing is restored over it.
    pub async fn finish_restore(
        &mut self,
        joined: Result<Vec<crate::hive::JoinedHive>, HiveError>,
    ) -> Vec<Event> {
        self.outbox.clear();
        if joined.is_ok() {
            self.hives_listed().await;
        }
        // A join that landed first, or work already begun, must not be
        // replaced by the restored view.
        if self.state.hive.is_some()
            || self.relay.is_some()
            || self.starting.is_some()
            || self.state.mode != Mode::Idle
        {
            return std::mem::take(&mut self.outbox);
        }
        let joined = match joined {
            Ok(joined) => joined,
            Err(e) => {
                // The setup checklist reports a missing hivectl; a read
                // that failed here says nothing about the profiles, so
                // nothing is restored and nothing is claimed. The next check
                // asks again.
                if self.lists_failed == 0 {
                    warn!("Cannot read the joined hives at startup: {}", e);
                }
                self.lists_failed += 1;
                let had_one =
                    self.settings.chosen_hive.is_some() || self.settings.lending_for.is_some();
                if had_one && self.lists_failed >= POLL_FAILURES_BEFORE_ATTENTION {
                    self.state.mode = Mode::NeedsAttention;
                    self.state.reason = Some(Reason::relay_status_unreadable());
                    self.broadcast_state().await;
                }
                return std::mem::take(&mut self.outbox);
            }
        };
        self.lists_failed = 0;
        let chosen = self.settings.chosen_hive.as_deref();
        let Some(profile) = joined
            .iter()
            .find(|j| chosen.is_some_and(|chosen| j.name.eq_ignore_ascii_case(chosen)))
            .or_else(|| joined.iter().find(|j| j.active))
            .or_else(|| joined.first())
        else {
            return std::mem::take(&mut self.outbox);
        };
        // The role saved for this hive's relay comes back with the hive,
        // as it does on a join: the window shows what Start will ask for.
        self.state.relay_role = self.settings.relay_role(&profile.name).map(str::to_string);
        self.state.hive = Some(HiveRef {
            hub_url: profile.hub.clone(),
            hive_name: profile.name.clone(),
            description: None,
            open_work_count: 0,
        });
        // The model and effort saved for this hive's relay come back with
        // the hive, as they do on a join: the window shows what Start will
        // give the relay.
        self.state.relay_model = self.settings.model_for(&profile.name);
        if !self.to_resume().is_empty() {
            // Forager was lending when the last service ended, and the
            // contributor had not stopped it: say so instead of looking
            // like a setup that was never started. Work is not auto-started; one
            // Start resumes it. After an update that asks for the agreement
            // again, that comes first.
            self.state.reason = Some(Reason::lending_paused_after_restart());
            self.renew_offer();
        }
        self.broadcast_state().await;
        std::mem::take(&mut self.outbox)
    }

    /// Whether hivectl has not listed the hives yet, so that none is known. That
    /// does not say that none is joined.
    pub(super) fn hives_unread(&self) -> bool {
        self.lists_failed > 0 && self.state.hive.is_none()
    }

    /// hivectl lists the hives again: take back what was said meanwhile.
    async fn hives_listed(&mut self) {
        if self.hives_unread() && self.state.reason == Some(Reason::relay_status_unreadable()) {
            self.state.mode = Mode::Idle;
            self.state.reason = None;
            self.broadcast_state().await;
        }
    }

    async fn handle_join_hive(
        &mut self,
        hub: String,
        address: Option<String>,
        hive: String,
    ) -> Result<()> {
        let refusal = self.join_refusal(&hive);
        if let Some(refusal) = refusal.or_else(|| self.address_refusal(&hub, address.as_deref(), &hive)) {
            self.outbox.push(refusal);
            return Ok(());
        }
        let result = match self.hive_client.clone() {
            Some(client) => {
                let hive = hive.clone();
                Some(
                    tokio::task::spawn_blocking(move || {
                        join::join_hive_at(client.as_ref(), &hub, address.as_deref(), &hive)
                    })
                    .await?,
                )
            }
            None => None,
        };
        let events = self.finish_join(hive, result).await;
        self.outbox = events;
        Ok(())
    }

    async fn handle_accept_http(&mut self, hive: String, address: String) -> Result<()> {
        let checked = crate::join::validate_hive_name(&hive).and_then(|()| HiveAddress::parse(&address));
        let address = match checked {
            Ok(address) => address,
            Err(e) => {
                self.outbox.push(Event::Error {
                    code: "ADDRESS_REFUSED".to_string(),
                    text: e.to_string(),
                });
                return Ok(());
            }
        };
        // There is nothing to accept about an encrypted address.
        if address.is_http() {
            // Saved first: what cannot be saved is not accepted.
            let before = self.settings.http_accepted.clone();
            self.settings.http_accepted.insert(hive, address.base());
            if let Err(e) = self.save_settings() {
                self.settings.http_accepted = before;
                return Err(e);
            }
        }
        self.broadcast_state().await;
        Ok(())
    }

    async fn handle_give_consent(&mut self, statement: u32) -> Result<()> {
        // What a window of another version showed is not what this one asks.
        if statement != join::CONSENT_STATEMENT_NUMBER {
            self.outbox.push(Event::Error {
                code: "CONSENT_CHANGED".to_string(),
                text: "The statement has changed. Close this window, open Forager again and read it"
                    .to_string(),
            });
            return Ok(());
        }

        // Saved first: an agreement that cannot be saved is not used.
        let before = self.settings.consent.clone();
        self.settings.give_consent((self.wall_clock)());
        if let Err(e) = self.save_settings() {
            self.settings.consent = before;
            return Err(e);
        }
        self.state.setup.consent = CheckResult::Ok;
        self.state.consent_given_at = self.settings.consent_given_at();
        // Lending that was waiting for the agreement can now be resumed.
        self.renew_offer();
        self.broadcast_state().await;
        Ok(())
    }

    async fn handle_shutdown(&mut self) -> Result<()> {
        self.broadcast_event(&Event::Notice {
            reason: "Service shutting down".to_string(),
        })
        .await;
        Ok(())
    }

    /// Queue an event produced by the current command.
    pub async fn broadcast_event(&mut self, event: &Event) {
        self.outbox.push(event.clone());
    }

    /// Queue the current state for all connected clients.
    pub async fn broadcast_state(&mut self) {
        self.sync_relay_summaries();
        self.show_http();
        let event = Event::State(self.state.clone());
        self.broadcast_event(&event).await;
    }

    /// Rebuild the state's list of relays from what is supervised: the
    /// joined hive's own relay first — repeating the single `relay`, `task`,
    /// `reason` and `quota` fields a window written before the list reads —
    /// then one row per named relay. Called before the state is shown, so
    /// the list never disagrees with the fields beside it.
    fn sync_relay_summaries(&mut self) {
        let after_task = self.after_task();
        let own = self.relay.is_some() || self.relay_backup.is_some();
        let mut rows: Vec<RelaySummary> = Vec::new();
        if let (Some(hive), Some(relay)) = (&self.state.hive, &self.state.relay) {
            rows.push(RelaySummary {
                name: hive.hive_name.clone(),
                mode: self.state.mode,
                relay: Some(relay.clone()),
                task: self.state.task.clone(),
                reason: self.state.reason.clone(),
                quota: self.state.quota.clone(),
                role: relay.role.clone(),
                after_task: after_task.filter(|_| own && self.quitting),
            });
        }
        for entry in &self.named {
            rows.push(RelaySummary {
                after_task: after_task.filter(|_| entry.quitting),
                ..entry.view.clone()
            });
        }
        self.state.relays = rows;
        // One that runs again has a row of its own.
        let named = &self.named;
        self.state.ended.retain(|row| {
            !named.iter().any(|entry| entry.name.eq_ignore_ascii_case(&row.name))
        });
        self.state.after_task = self.after_task();
        // Why copies are missing is news only while their relay runs.
        self.state.copies_short.retain(|relay, _| {
            self.state.relays.iter().any(|row| {
                let stopped = row.relay.as_ref().is_some_and(|r| r.status == RelayStatus::Stopped);
                row.name.eq_ignore_ascii_case(relay) && !stopped
            })
        });
        let mut waiting = std::mem::take(&mut self.waiting_copies);
        waiting.retain(|relay, _| self.lends(relay));
        self.waiting_copies = waiting;
        self.state.relay_roles = self.settings.relay_roles.clone();
        self.state.relay_limits = self.settings.relay_limits.clone();
        self.state.relay_copies = self.settings.relay_copies.clone();
        self.state.default_limits = self.settings.default_limits;
        self.sync_tool();
        let hive = self.state.hive.as_ref();
        self.state.hive_limits =
            hive.map(|h| self.settings.own_limits(&h.hive_name)).unwrap_or_default();
        let own = hive.and_then(|h| self.settings.relay_model(&h.hive_name));
        self.state.hive_model = own.cloned().unwrap_or_default();
        let agree_first = matches!(self.state.reason, Some(Reason::ConsentNeeded { .. }));
        let reason_says_it = agree_first || self.offers_to_resume() && !self.supervises();
        self.state.not_started_again =
            if reason_says_it { Vec::new() } else { self.with_copies(self.offered()) };
        self.save_named_running();
    }
}

/// Why `name` is not a relay name, in words about the name.
fn refused_relay_name(name: &str) -> String {
    let mut odd: Vec<char> = Vec::new();
    for c in name.trim().chars() {
        let fine = c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if !fine && !odd.contains(&c) {
            odd.push(c);
        }
    }
    if odd.is_empty() {
        return format!(
            "A relay name is at most {} characters",
            crate::settings::MAX_ROLE_LENGTH
        );
    }
    let shown = odd.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(" ");
    format!(
        "A relay name can have only letters, digits, \"-\" and \"_\". It cannot have {shown}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hive::fake::FakeHiveClient;
    use crate::protocol::AuthToken;
    use crate::service::ServiceCommand;
    use tokio::sync::broadcast;

    #[tokio::test]
    async fn state_machine_start_requires_setup() {
        let (tx, _rx) = broadcast::channel(16);
        let mut sm = ServiceStateMachine::new(AuthToken::new(), tx);

        // Setup not complete, should error
        let result = sm.handle_command(ServiceCommand::Start).await;
        assert!(result.is_ok()); // Command handled, error sent via event
    }

    #[tokio::test]
    async fn state_machine_pause_resume() {
        let mut sm = machine_with_setup();
        sm.state.setup.consent = CheckResult::Ok;
        sm.state.mode = Mode::Working;

        let events = sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Paused);
        assert_eq!(events, vec![Event::State(sm.state.clone())]);
        assert!(sm.state.reason.is_some());

        sm.handle_command(ServiceCommand::Resume).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Working);
        assert!(sm.state.reason.is_none());
    }

    /// When the update-check tests' checks got their answer: fixed, so a
    /// check that gets one records a time the tests can name, and a second
    /// check with nothing new to say publishes nothing.
    const ANSWERED_AT: u64 = 1_794_163_200;

    fn ready_machine() -> ServiceStateMachine {
        let (tx, _rx) = broadcast::channel(16);
        let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
            .with_wall_clock(Arc::new(|| ANSWERED_AT));
        sm.state.setup.prerequisites = SetupPrerequisites {
            container_runtime: CheckResult::Ok,
            hivectl: CheckResult::Ok,
            github_signin: CheckResult::Ok,
            claude_signin: CheckResult::Ok,
        };
        sm
    }

    fn ready_machine_with_hive() -> ServiceStateMachine {
        ready_machine().with_hive(Arc::new(FakeHiveClient::new()))
    }

    fn machine_with_setup() -> ServiceStateMachine {
        let mut sm = ready_machine();
        sm.state.hive = Some(HiveRef {
            hub_url: "https://hub.example.com".into(),
            hive_name: "test-hive".into(),
            description: None,
            open_work_count: 1,
        });
        sm
    }

    #[tokio::test]
    async fn allow_new_tasks_leaves_idle_service_idle() {
        let (tx, _) = tokio::sync::broadcast::channel(16);
        let mut sm = ServiceStateMachine::new(AuthToken::new(), tx);
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Idle);
    }

    #[tokio::test]
    async fn every_work_entry_requires_consent() {
        for (mode, command) in [
            (Mode::Idle, ServiceCommand::Start),
            (Mode::Paused, ServiceCommand::Resume),
            (
                Mode::Draining,
                ServiceCommand::SetNoNewTasks { enabled: false },
            ),
        ] {
            let mut sm = machine_with_setup();
            if mode == Mode::Draining {
                sm.state.mode = Mode::Working;
                sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
                    .await
                    .unwrap();
            } else {
                sm.state.mode = mode;
            }
            let events = sm.handle_command(command.clone()).await.unwrap();
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Error { code, .. } if code == "CONSENT_NEEDED")),
                "{mode:?}: {events:?}"
            );
            assert_eq!(sm.state.mode, mode);
            sm.state.setup.consent = CheckResult::Ok;
            sm.handle_command(command).await.unwrap();
            assert_eq!(sm.state.mode, Mode::Working);
        }
    }

    #[tokio::test]
    async fn allow_new_tasks_does_not_cancel_finish_first_quit() {
        let mut sm = machine_with_setup();
        sm.state.setup.consent = CheckResult::Ok;
        sm.state.mode = Mode::Working;
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        sm.handle_command(ServiceCommand::Quit { finish_first: true })
            .await
            .unwrap();
        // Without a relay to wait for, the quit is done at once; turning
        // "no new tasks" off afterwards cannot put the service back to
        // work. With a relay, the toggle cannot cancel the quit either
        // (see `quitting_finishing_first_drains_and_poll_keeps_the_mode`).
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Idle);
    }

    async fn toggle_no_new_tasks(sm: &mut ServiceStateMachine) {
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn no_new_tasks_round_trip_leaves_idle_service_idle() {
        let mut sm = machine_with_setup();
        sm.state.setup.consent = CheckResult::Ok;
        assert_eq!(sm.state.mode, Mode::Idle);
        toggle_no_new_tasks(&mut sm).await;
        assert_eq!(sm.state.mode, Mode::Idle);
        assert_eq!(sm.state.reason, None);
    }

    #[tokio::test]
    async fn no_new_tasks_is_refused_while_paused() {
        let mut sm = machine_with_setup();
        sm.state.setup.consent = CheckResult::Ok;
        sm.state.mode = Mode::Working;
        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        let events = sm
            .handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert!(
            has_error(&events, "NO_NEW_TASKS_WHILE_PAUSED"),
            "{events:?}"
        );
        assert_eq!(sm.state.mode, Mode::Paused);
        assert_eq!(sm.state.reason, Some(Reason::paused()));
    }

    #[tokio::test]
    async fn no_new_tasks_round_trip_leaves_working_service_working() {
        let mut sm = machine_with_setup();
        sm.state.setup.consent = CheckResult::Ok;
        sm.state.mode = Mode::Working;
        toggle_no_new_tasks(&mut sm).await;
        assert_eq!(sm.state.mode, Mode::Working);
        assert_eq!(sm.state.reason, None);
    }

    fn join(hive: &str) -> ServiceCommand {
        ServiceCommand::JoinHive {
            hub: "https://hub.example.com".into(),
            address: None,
            hive: hive.into(),
        }
    }

    fn consent() -> ServiceCommand {
        ServiceCommand::GiveConsent {
            statement: join::CONSENT_STATEMENT_NUMBER,
        }
    }

    fn has_error(events: &[Event], code: &str) -> bool {
        events
            .iter()
            .any(|e| matches!(e, Event::Error { code: c, .. } if c == code))
    }

    #[tokio::test]
    async fn start_is_refused_until_consent_is_given() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        sm.handle_command(join("test-hive")).await.unwrap();

        let events = sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(has_error(&events, "CONSENT_NEEDED"));
        assert!(!fake.is_relay_started());

        sm.handle_command(consent()).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(fake.is_relay_started());
    }

    #[tokio::test]
    async fn consent_to_another_statement_is_refused() {
        let mut sm = ready_machine_with_hive();
        let other = ServiceCommand::GiveConsent {
            statement: join::CONSENT_STATEMENT_NUMBER + 1,
        };
        let events = sm.handle_command(other).await.unwrap();
        assert!(has_error(&events, "CONSENT_CHANGED"));
        assert_ne!(sm.state.setup.consent, CheckResult::Ok);
        assert_eq!(sm.settings.consent, None);
    }

    #[tokio::test]
    async fn join_without_hivectl_is_refused() {
        let mut sm = ready_machine();
        let before = sm.state.clone();

        let events = sm.handle_command(join("test-hive")).await.unwrap();

        assert!(matches!(events.as_slice(), [Event::Error { code, text }]
            if code == "JOIN_FAILED" && text.contains("hivectl")));
        assert_eq!(sm.state, before);
    }

    #[tokio::test]
    async fn joining_goes_through_hivectl() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        sm.handle_command(join("test-hive")).await.unwrap();

        assert_eq!(fake.join_calls(), 1);
        assert!(
            fake.joined_hives()
                .unwrap()
                .iter()
                .any(|j| j.name == "test-hive")
        );
        let joined = sm.state.hive.clone().unwrap();
        assert_eq!(joined.description.as_deref(), Some("A test hive"));
    }

    #[test]
    fn named_start_is_refused_unless_saved_for_the_joined_hive() {
        let fake = FakeHiveClient::new();
        fake.join("https://a.example", "alpha").unwrap();
        fake.join("https://b.example", "beta").unwrap();
        fake.hive_add_relay("alpha", "alpha-scan", "claude", SHELL_MODEL).unwrap();
        fake.hive_add_relay("beta", "beta-scan", "claude", SHELL_MODEL).unwrap();

        assert!(named_start_refusal(&fake, "alpha", "Alpha-Scan").is_none());
        assert!(named_start_refusal(&fake, "alpha", "beta-scan").is_some());
        assert!(named_start_refusal(&fake, "alpha", "beta").is_some());
    }

    /// A named start is refused for a name that is a joined hive's
    /// profile even when a relay is saved under it: hivectl commands the
    /// hive, not the relay.
    #[test]
    fn named_start_is_refused_for_a_hive_profile_even_when_a_relay_uses_the_name() {
        let fake = FakeHiveClient::new();
        fake.join("https://a.example", "alpha").unwrap();
        fake.join("https://b.example", "beta").unwrap();
        // A relay saved under another hive's profile name — the way a
        // shell can save one, since Forager's own add refuses the name.
        fake.hive_add_relay("alpha", "beta", "claude", SHELL_MODEL).unwrap();

        let refusal = named_start_refusal(&fake, "alpha", "beta").unwrap();
        assert!(refusal.contains("profile of the joined hive"), "{refusal}");
        // The joined hive's own profile name is refused the same way.
        fake.hive_add_relay("alpha", "alpha", "claude", SHELL_MODEL).unwrap();
        assert!(named_start_refusal(&fake, "alpha", "alpha").is_some());
    }

    #[tokio::test]
    async fn failed_join_is_reported_and_changes_nothing() {
        let fake = Arc::new(FakeHiveClient::new());
        fake.set_fail("join", HiveError::Other("hub refused".into()));
        let mut sm = ready_machine().with_hive(fake);
        let events = sm.handle_command(join("test-hive")).await.unwrap();
        assert!(has_error(&events, "JOIN_FAILED"));
        assert!(sm.state.hive.is_none());
    }

    /// A hive that has not approved the request is waiting, not failing, and
    /// its own code says so whatever words the error carries.
    #[tokio::test]
    async fn a_join_waiting_for_access_has_its_own_code() {
        let fake = Arc::new(FakeHiveClient::new());
        fake.set_fail(
            "join",
            HiveError::AccessPending {
                hive: "test-hive".into(),
            },
        );
        let mut sm = ready_machine().with_hive(fake);
        let events = sm.handle_command(join("test-hive")).await.unwrap();
        assert!(has_error(&events, "ACCESS_PENDING"));
        assert!(!has_error(&events, "JOIN_FAILED"));
    }

    #[tokio::test]
    async fn consent_is_remembered_for_every_hive_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        let mut sm = ready_machine_with_hive().with_settings_file(path.clone());
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent()).await.unwrap();
        assert!(path.exists());

        let mut restarted = ready_machine_with_hive().with_settings_file(path.clone());
        restarted.handle_command(join("test-hive")).await.unwrap();
        assert_eq!(restarted.state.setup.consent, CheckResult::Ok);

        restarted.handle_command(join("other-hive")).await.unwrap();
        assert_eq!(restarted.state.setup.consent, CheckResult::Ok);
    }

    /// The hives a restarted service reads from hivectl at startup.
    fn restore_from(fake: &FakeHiveClient) -> Result<Vec<crate::hive::JoinedHive>, HiveError> {
        fake.joined_hives()
    }

    #[tokio::test]
    async fn a_restarted_service_remembers_its_hive_and_asks_to_resume() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let fake = Arc::new(FakeHiveClient::new());

        // The run before the restart: joined, consented and started, so
        // lending.
        let mut sm = ready_machine()
            .with_hive(fake.clone())
            .with_settings_file(path.clone());
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent()).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();

        // The service starts again: a new machine over the same settings
        // and the same hivectl profiles.
        let mut restarted = ready_machine()
            .with_hive(fake.clone())
            .with_settings_file(path);
        restarted.finish_restore(restore_from(&fake)).await;
        assert_eq!(
            restarted.state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("test-hive")
        );
        assert_eq!(restarted.state.setup.consent, CheckResult::Ok);
        assert_eq!(restarted.state.mode, Mode::NeedsAttention);
        assert_eq!(
            restarted.state.reason,
            Some(Reason::lending_paused_after_restart())
        );

        // One action resumes: Start needs no join and no new consent.
        restarted.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(fake.is_relay_started());
        // The relay is up and waiting for work: no longer paused after the
        // restart, and Idle until a task arrives.
        assert_eq!(restarted.state.mode, Mode::Idle);
        assert_eq!(restarted.state.reason, Some(Reason::no_work()));
    }

    #[tokio::test]
    async fn a_restarted_service_without_consent_restores_the_hive_but_not_a_resume_prompt() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        sm.handle_command(join("test-hive")).await.unwrap();
        assert!(!sm.settings.has_consent());

        let mut restarted = ready_machine().with_hive(fake.clone());
        restarted.finish_restore(restore_from(&fake)).await;
        assert_eq!(
            restarted.state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("test-hive")
        );
        assert_ne!(restarted.state.setup.consent, CheckResult::Ok);
        // Without consent the setup was never lending, so it must not ask
        // for attention: the window's consent flow applies, as for a join.
        assert_eq!(restarted.state.mode, Mode::Idle);
        assert_eq!(restarted.state.reason, None);
    }

    #[tokio::test]
    async fn a_fresh_install_restores_nothing() {
        let mut sm = ready_machine_with_hive();
        let before = sm.state.clone();
        let events = sm
            .finish_restore(restore_from(&FakeHiveClient::new()))
            .await;
        assert!(events.is_empty());
        assert_eq!(sm.state, before);
    }

    #[tokio::test]
    async fn an_unreadable_profile_list_restores_nothing() {
        let mut sm = ready_machine_with_hive();
        let before = sm.state.clone();
        let events = sm
            .finish_restore(Err(HiveError::Other("hivectl not found".into())))
            .await;
        assert!(events.is_empty());
        assert_eq!(sm.state, before);
    }

    #[tokio::test]
    async fn the_active_profile_is_restored_over_the_first_listed() {
        let mut sm = ready_machine_with_hive();
        let joined = vec![
            crate::hive::JoinedHive {
                name: "alpha".into(),
                hub: "https://alpha.example".into(),
                active: false,
                disabled: false,
                own_tools: Vec::new(),
                relays: Vec::new(),
                relay_tools: Default::default(),
                relay_models: Default::default(),
            },
            crate::hive::JoinedHive {
                name: "beta".into(),
                hub: "https://beta.example".into(),
                active: true,
                disabled: false,
                own_tools: Vec::new(),
                relays: Vec::new(),
                relay_tools: Default::default(),
                relay_models: Default::default(),
            },
        ];
        sm.finish_restore(Ok(joined)).await;
        assert_eq!(
            sm.state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("beta")
        );
    }

    #[tokio::test]
    async fn a_join_that_lands_first_wins_over_the_restore() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        sm.handle_command(join("test-hive")).await.unwrap();

        // The profile read finishes after the join already recorded a hive.
        let events = sm.finish_restore(restore_from(&fake)).await;
        assert!(events.is_empty());
        assert_eq!(
            sm.state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("test-hive")
        );
        assert_eq!(sm.state.mode, Mode::Idle);
    }

    #[tokio::test]
    async fn switching_hives_while_working_is_refused() {
        let mut sm = working_machine(Arc::new(FakeHiveClient::new())).await;

        let events = sm.handle_command(join("other-hive")).await.unwrap();
        assert!(has_error(&events, "SWITCH_WHILE_WORKING"));
        assert_eq!(sm.state.hive.as_ref().unwrap().hive_name, "test-hive");
        assert_eq!(sm.state.setup.consent, CheckResult::Ok);

        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        let events = sm.handle_command(join("other-hive")).await.unwrap();
        assert!(has_error(&events, "SWITCH_WHILE_WORKING"));

        // Joining the hive it is already working for changes nothing.
        let events = sm.handle_command(join("test-hive")).await.unwrap();
        assert!(!has_error(&events, "SWITCH_WHILE_WORKING"));
    }

    #[tokio::test]
    async fn a_join_finishing_after_work_started_is_refused() {
        let mut sm = working_machine(Arc::new(FakeHiveClient::new())).await;

        let joined = HiveRef {
            hub_url: "https://hub.example.com".into(),
            hive_name: "other-hive".into(),
            description: None,
            open_work_count: 0,
        };
        let events = sm.finish_join("other-hive".into(), Some(Ok(joined))).await;
        assert!(has_error(&events, "SWITCH_WHILE_WORKING"));
        assert_eq!(sm.state.hive.as_ref().unwrap().hive_name, "test-hive");
    }

    /// A machine joined to "test-hive" with consent, working through `fake`.
    async fn consenting_machine(fake: Arc<FakeHiveClient>) -> ServiceStateMachine {
        let mut sm = ready_machine().with_hive(fake);
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent()).await.unwrap();
        sm
    }

    fn with_quota(fake: &crate::hive::fake::FakeHiveClient, left: Option<u8>) {
        let mut status = fake.get_relay_status();
        status.quota = left.map(|left| crate::hive::RelayQuota {
            source: "automatic".into(),
            left_percent: Some(left),
            reserve_percent: Some(20),
            ..Default::default()
        });
        fake.set_relay_status(status);
    }

    #[tokio::test]
    async fn start_runs_the_relay_and_shows_its_isolation() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(fake.is_relay_started());
        assert_eq!(
            sm.state.relay.as_ref().map(|r| r.isolation.as_str()),
            Some("podman")
        );
        assert_eq!(sm.state.reason, Some(Reason::no_work()));
    }

    #[tokio::test]
    async fn start_adopts_a_relay_that_already_runs_for_the_profile() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        // A relay runs for the profile already, the way one that outlived
        // the service does: its detached supervisor kept it taking tasks.
        fake.start_relay_externally("test-hive");

        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(sm.state.relay.is_some(), "the running relay is supervised");
        assert_eq!(
            sm.state.relay.as_ref().map(|r| r.isolation.as_str()),
            Some("podman")
        );
        // No second relay was started beside the running one.
        assert_eq!(fake.relay_start_calls(), 0);

        // The adopted relay is supervised: a poll reads its status.
        let asked = fake.relay_status_names().len();
        sm.poll_relay().await;
        assert!(fake.relay_status_names().len() > asked);
    }

    #[tokio::test]
    async fn a_start_without_relay_control_is_refused_and_adopts_nothing() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut caps = fake.capabilities().unwrap();
        caps.hivectl_relay_control = false;
        fake.set_capabilities(caps);
        let mut sm = consenting_machine(fake.clone()).await;
        fake.start_relay_externally("test-hive");

        // A hivectl without the relay control verbs can neither supervise
        // the running relay nor start one, so Start is refused — and the
        // relay that outlived the service is left as it is, not doubled.
        let events = sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(has_error(&events, "FEATURE_MISSING"), "{events:?}");
        assert!(sm.state.relay.is_none());
        assert_eq!(sm.state.mode, Mode::NeedsAttention);
        assert_eq!(fake.relay_start_calls(), 0);
    }

    #[tokio::test]
    async fn an_adopted_relay_that_is_paused_keeps_its_hand_back_timer() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let (clock, now) = manual_clock();
        let mut sm = consenting_machine(fake.clone()).await.with_clock(clock);
        // A paused relay with a task in flight outlived the service.
        fake.start_relay_externally("test-hive");
        with_task(&fake, "paused");
        fake.relay_pause("test-hive").unwrap();
        assert!(fake.is_relay_paused());

        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Paused);
        assert!(sm.relay.as_ref().is_some_and(Relay::is_paused));
        assert_eq!(fake.relay_start_calls(), 0);

        // The pause is still handed back before the hive's hold limit, the
        // way it would have been had the service never been lost.
        advance(&now, 56);
        let events = sm.poll_relay().await;
        assert_eq!(hand_back_notices(&events).len(), 1, "{events:?}");
        assert_eq!(sm.state.reason, Some(Reason::handed_back()));
        assert_eq!(fake.get_relay_status().status, "stopped");
    }

    async fn adopt_at_startup(sm: &mut ServiceStateMachine) -> Vec<Event> {
        let (client, reserve, tool) = sm.begin_adopt().expect("a hive client to adopt with");
        let preferred = sm.joined_hive_name();
        let adopted = tokio::task::spawn_blocking(move || {
            relay::adopt_running(client.as_ref(), reserve, preferred.as_deref(), &tool)
        })
        .await;
        sm.finish_adopt(adopted).await
    }

    fn orphaned_relay(fake: &FakeHiveClient) {
        crate::hive::Hive::join(fake, "https://hub.example.com", "test-hive").unwrap();
        fake.start_relay_externally("test-hive");
    }

    #[tokio::test]
    async fn an_adopted_relay_records_its_hive_so_another_hive_cannot_be_joined_under_it() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        orphaned_relay(&fake);
        // The relay outlived the service in the middle of a task: an idle
        // relay may be stopped for another hive, a working one may not.
        with_task(&fake, "working");

        adopt_at_startup(&mut sm).await;
        assert!(sm.relay.is_some());
        assert_eq!(sm.state.mode, Mode::Working);
        assert_eq!(sm.state.hive.as_ref().unwrap().hive_name, "test-hive");

        // The window shows the hive the relay works for; choosing another
        // while it works is refused like for any supervised relay.
        let events = sm.handle_command(join("other-hive")).await.unwrap();
        assert!(has_error(&events, "SWITCH_WHILE_WORKING"), "{events:?}");
        assert_eq!(sm.state.hive.as_ref().unwrap().hive_name, "test-hive");
        assert!(sm.relay.is_some());
    }

    #[tokio::test]
    async fn an_adopted_relay_brings_back_the_role_and_model_saved_for_its_hive() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        sm.settings.set_relay_role("test-hive", Some("reviewer".to_string()));
        sm.settings.set_relay_model("test-hive", opus_high());
        orphaned_relay(&fake);
        assert!(sm.state.hive.is_none(), "no hive was restored before adoption");

        adopt_at_startup(&mut sm).await;
        assert!(sm.relay.is_some());
        assert_eq!(sm.state.hive.as_ref().unwrap().hive_name, "test-hive");
        // The window shows what the next Start asks for and gives, as it
        // does after a restore or a join.
        assert_eq!(sm.state.relay_role.as_deref(), Some("reviewer"));
        assert_eq!(sm.state.relay_model, opus_high());
    }

    #[tokio::test]
    async fn a_relay_found_while_the_service_shuts_down_is_stopped_not_supervised() {
        let fake = Arc::new(FakeHiveClient::new());
        // The shutdown signal must reach the machine, so the test keeps
        // the channel's sender.
        let (tx, _rx) = broadcast::channel(16);
        let mut sm = ServiceStateMachine::new(AuthToken::new(), tx.clone())
            .with_hive(fake.clone());
        orphaned_relay(&fake);

        // The adoption is under way when the service is asked to stop.
        // The quit a graceful shutdown sends first is refused by the
        // adoption's own window...
        let (client, reserve, tool) = sm.begin_adopt().expect("a hive client to adopt with");
        let quit = sm
            .handle_command(ServiceCommand::Quit { finish_first: false })
            .await
            .unwrap();
        assert!(has_error(&quit, "START_IN_PROGRESS"), "{quit:?}");
        // ...so the signal itself must stop the relay the adoption finds.
        tx.send(()).unwrap();
        let adopted = tokio::task::spawn_blocking(move || {
            relay::adopt_running(client.as_ref(), reserve, None, &tool)
        })
        .await;
        sm.finish_adopt(adopted).await;

        assert!(
            sm.relay.is_none(),
            "a leaving service supervises no relay"
        );
        assert_eq!(
            fake.get_relay_status().status,
            "stopped",
            "the found relay is stopped, not left unsupervised"
        );
        assert_eq!(sm.state.mode, Mode::Idle);
    }

    #[tokio::test]
    async fn adoption_prefers_the_relay_of_the_hive_the_window_shows() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        // The restore picked beta as the hive the window shows, while a
        // relay runs for both it and alpha, which hivectl lists first.
        fake.add_joined_externally("alpha", "https://hub.example.com");
        fake.add_joined_externally("beta", "https://hub.example.com");
        let mut status = fake.get_relay_status();
        status.hive = "alpha".to_string();
        fake.set_named_relay_status("alpha", status.clone());
        status.hive = "beta".to_string();
        fake.set_named_relay_status("beta", status);
        fake.start_relay_externally("alpha");
        fake.start_relay_externally("beta");
        sm.state.hive = Some(HiveRef {
            hub_url: "https://hub.example.com".into(),
            hive_name: "beta".into(),
            description: None,
            open_work_count: 0,
        });

        adopt_at_startup(&mut sm).await;
        assert!(sm.relay.is_some());
        assert_eq!(
            sm.relay.as_ref().unwrap().profile(),
            "beta",
            "the chosen hive's relay is adopted"
        );
        assert_eq!(
            fake.relay_status("alpha").unwrap().status,
            "stopped",
            "the further profile's relay is stopped"
        );
        assert_eq!(fake.relay_start_calls(), 0);
    }

    #[tokio::test]
    async fn an_adopted_quota_hold_is_released_by_the_poll_not_kept_as_the_contributors() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        orphaned_relay(&fake);
        // The relay reports draining with the quota at the reserve: the
        // service that was lost held it because the quota allowed no new
        // task, not because the contributor asked for "no new tasks".
        let mut status = fake.get_relay_status();
        status.status = "draining".to_string();
        status.quota.as_mut().unwrap().left_percent = Some(10);
        fake.set_relay_status(status);

        adopt_at_startup(&mut sm).await;
        assert!(sm.relay.is_some());
        assert!(
            sm.before_no_new_tasks.is_none(),
            "the drain is not shown as the contributor's choice"
        );

        // The quota window resets: the poll releases the hold on its own,
        // as it does for a relay it held itself.
        let mut status = fake.get_relay_status();
        status.quota.as_mut().unwrap().left_percent = Some(90);
        fake.set_relay_status(status);
        sm.poll_relay().await;
        assert_eq!(fake.get_relay_status().status, "working");
    }

    #[tokio::test]
    async fn a_quit_or_drain_during_the_adoption_window_is_refused_not_overridden() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        orphaned_relay(&fake);

        let (client, reserve, tool) = sm.begin_adopt().unwrap();
        // Adoption is under way, outside the lock.
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_ne!(sm.state.mode, Mode::Draining);
        assert!(sm.before_no_new_tasks.is_none());
        // A second adoption cannot begin beside the first.
        assert!(sm.begin_adopt().is_none());

        let adopted = tokio::task::spawn_blocking(move || {
            relay::adopt_running(client.as_ref(), reserve, None, &tool)
        })
        .await;
        sm.finish_adopt(adopted).await;
        assert!(sm.relay.is_some());
        // The window accepts commands again once adoption is done.
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);
    }

    #[tokio::test]
    async fn no_second_adoption_begins_while_a_relay_is_supervised() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(sm.relay.is_some());
        assert!(sm.begin_adopt().is_none());
    }

    #[tokio::test]
    async fn an_adopted_drain_is_kept_and_can_be_released() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        orphaned_relay(&fake);
        // The contributor chose "no new tasks" before the service was lost.
        crate::hive::Hive::relay_drain(fake.as_ref(), "test-hive").unwrap();
        assert_eq!(fake.get_relay_status().status, "draining");

        adopt_at_startup(&mut sm).await;
        assert_eq!(sm.state.mode, Mode::Draining);

        // "No new tasks" off releases the relay again.
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false })
            .await
            .unwrap();
        assert_ne!(fake.get_relay_status().status, "draining");
    }

    #[tokio::test]
    async fn an_adopted_pause_without_a_hold_deadline_is_handed_back_at_once() {
        let fake = Arc::new(FakeHiveClient::new());
        let (clock, _now) = manual_clock();
        let mut sm = ready_machine().with_hive(fake.clone()).with_clock(clock);
        orphaned_relay(&fake);
        with_task(&fake, "paused");
        let mut status = fake.get_relay_status();
        status.current_task.as_mut().unwrap().hold_deadline = None;
        fake.set_relay_status(status);

        adopt_at_startup(&mut sm).await;
        assert_eq!(sm.state.mode, Mode::Paused);
        let events = sm.poll_relay().await;
        assert_eq!(hand_back_notices(&events).len(), 1, "{events:?}");
    }

    #[tokio::test]
    async fn start_still_starts_a_relay_when_the_hive_list_cannot_be_read() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        fake.set_fail(
            "joined_hives",
            HiveError::HivectlFailed {
                command: "hivectl hives list -o json".into(),
                code: 1,
                stderr: "wedged".into(),
            },
        );
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(sm.relay.is_some());
        assert_eq!(fake.relay_start_calls(), 1);
    }

    #[tokio::test]
    async fn at_the_reserve_the_window_says_so_until_the_reset() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        with_quota(&fake, Some(20));
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(sm.state.reason, Some(Reason::quota_reserve_reached()));
        assert_eq!(fake.get_relay_status().status, "draining");

        with_quota(&fake, Some(90));
        let events = sm.poll_relay().await;
        assert_eq!(fake.get_relay_status().status, "working");
        assert_eq!(events, vec![Event::State(sm.state.clone())]);
        assert_ne!(sm.state.reason, Some(Reason::quota_reserve_reached()));
    }

    #[tokio::test]
    async fn an_unreadable_quota_starts_nothing_and_says_why() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        with_quota(&fake, None);
        let mut sm = consenting_machine(fake.clone()).await;
        let events = sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(has_error(&events, "QUOTA_UNMEASURABLE"), "{events:?}");
        assert_eq!(sm.state.mode, Mode::NeedsAttention);
        assert_eq!(sm.state.reason, Some(Reason::quota_unmeasurable()));
        assert_eq!(fake.get_relay_status().status, "stopped");
        assert!(sm.poll_relay().await.is_empty());
    }

    /// A relay working on a task, as the fake reports it.
    fn with_task(fake: &crate::hive::fake::FakeHiveClient, status: &str) {
        let mut relay_status = fake.get_relay_status();
        relay_status.status = status.to_string();
        relay_status.current_task = Some(crate::hive::RelayTask {
            repository: "hivecommons/forager".into(),
            issue_or_pr: "#70".into(),
            started_at: "2026-12-17T10:00:00Z".into(),
            hold_deadline: None,
        });
        fake.set_relay_status(relay_status);
    }

    /// A machine started on a relay that is working on a task, so its mode
    /// is Working.
    async fn working_machine(
        fake: Arc<crate::hive::fake::FakeHiveClient>,
    ) -> ServiceStateMachine {
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        with_task(&fake, "working");
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Working);
        sm
    }

    #[tokio::test]
    async fn no_new_tasks_drains_the_relay_and_the_drain_survives_polls() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(fake.get_relay_status().status, "ready");

        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);
        assert_eq!(fake.get_relay_status().status, "draining");

        // A poll neither resumes the relay nor drops the Draining mode,
        // not even when the quota allows a task again.
        with_quota(&fake, Some(90));
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Draining);
        assert_eq!(fake.get_relay_status().status, "draining");
    }

    #[tokio::test]
    async fn allow_new_tasks_lets_a_drained_relay_work_again() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_eq!(fake.get_relay_status().status, "draining");

        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Idle);
        assert_eq!(fake.get_relay_status().status, "working");
    }

    #[tokio::test]
    async fn a_drain_that_fails_asks_for_attention() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        fake.set_fail("relay_drain", HiveError::Other("hivectl refused".into()));
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();

        let events = sm
            .handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert!(has_error(&events, "RELAY_DRAIN_FAILED"), "{events:?}");
        assert_eq!(sm.state.mode, Mode::NeedsAttention);

        // The toggle round trip does not pretend the drain happened.
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::NeedsAttention);
    }

    #[tokio::test]
    async fn quitting_finishing_first_drains_and_poll_keeps_the_mode() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;

        sm.handle_command(ServiceCommand::Quit { finish_first: true })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);
        assert_eq!(fake.get_relay_status().status, "draining");

        // While the last task runs, the poll shows it without dropping the
        // Draining mode, and the toggle cannot cancel the quit.
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Draining);
        assert!(sm.state.task.is_some());
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);
        assert_eq!(fake.get_relay_status().status, "draining");

        // Once the task is done, the relay is stopped and the service idle.
        let mut relay_status = fake.get_relay_status();
        relay_status.current_task = None;
        fake.set_relay_status(relay_status);
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Idle);
        assert_eq!(sm.state.reason, Some(Reason::no_work()));
        assert_eq!(fake.get_relay_status().status, "stopped");

        // Nothing is supervised any more: a further poll reads nothing.
        let asked = fake.relay_status_names().len();
        sm.poll_relay().await;
        assert_eq!(fake.relay_status_names().len(), asked);
    }

    #[tokio::test]
    async fn quitting_without_finishing_stops_the_relay_at_once() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        assert!(sm.state.task.is_some());

        sm.handle_command(ServiceCommand::Quit {
            finish_first: false,
        })
        .await
        .unwrap();
        assert_eq!(sm.state.mode, Mode::Idle);
        assert_eq!(sm.state.reason, Some(Reason::no_work()));
        assert_eq!(fake.get_relay_status().status, "stopped");
        assert!(sm.state.task.is_none());

        // Nothing is supervised any more: a poll reads nothing and changes
        // nothing.
        let asked = fake.relay_status_names().len();
        let events = sm.poll_relay().await;
        assert!(events.is_empty());
        assert_eq!(fake.relay_status_names().len(), asked);
        assert_eq!(sm.state.mode, Mode::Idle);
    }

    #[tokio::test]
    async fn after_a_quit_the_status_line_says_the_relay_is_stopped() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        // A relay that runs and has nothing to do waits for work.
        assert_eq!(fake.get_relay_status().status, "ready");
        assert_eq!(
            crate::status::surface(&sm.state).summary,
            "Forager: Idle: No work available from the hive"
        );

        sm.handle_command(ServiceCommand::Quit {
            finish_first: false,
        })
        .await
        .unwrap();
        assert_eq!(fake.get_relay_status().status, "stopped");
        // The line on the status icon and its menu: a stopped relay is not
        // waiting for work.
        assert_eq!(
            crate::status::surface(&sm.state).summary,
            "Forager: Idle: Not contributing; the relay is stopped"
        );
        assert_eq!(crate::status::surface(&sm.state).title, "Forager — Idle");

        // Start runs a relay again, and the line says so.
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(fake.get_relay_status().status, "ready");
        assert_eq!(
            crate::status::surface(&sm.state).summary,
            "Forager: Idle: No work available from the hive"
        );
    }

    #[tokio::test]
    async fn a_quit_whose_stop_fails_asks_for_attention() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        fake.set_fail("relay_stop", HiveError::Other("hivectl refused".into()));
        let mut sm = working_machine(fake.clone()).await;

        let events = sm
            .handle_command(ServiceCommand::Quit {
                finish_first: false,
            })
            .await
            .unwrap();
        assert!(has_error(&events, "RELAY_STOP_FAILED"), "{events:?}");
        assert_eq!(sm.state.mode, Mode::NeedsAttention);

        // The relay may still take work, so it stays supervised: a later
        // poll still reads its status instead of forgetting it.
        let asked = fake.relay_status_names().len();
        sm.poll_relay().await;
        assert!(fake.relay_status_names().len() > asked);
    }

    #[tokio::test]
    async fn a_finish_first_quit_from_an_idle_drain_is_done_at_once() {
        let mut sm = ready_machine_with_hive();
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);

        // Without a relay there is no task to wait for: the quit is done
        // at once instead of lingering in Draining.
        sm.handle_command(ServiceCommand::Quit { finish_first: true })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Idle);
        assert_eq!(sm.state.reason, Some(Reason::no_work()));

        let events = sm.poll_relay().await;
        assert!(events.is_empty());
        assert_eq!(sm.state.mode, Mode::Idle);
    }

    #[tokio::test]
    async fn pause_pauses_the_relay_and_resume_continues_the_task() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        let task = sm.state.task.clone().unwrap();

        let events = sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Paused);
        assert_eq!(sm.state.reason, Some(Reason::paused()));
        assert!(fake.is_relay_paused());
        assert_eq!(fake.get_relay_status().status, "paused");
        // The paused task stays, with the hive's deadline for handing it back.
        assert_eq!(
            sm.state.task.as_ref().map(|t| t.issue_or_pr.clone()),
            Some(task.issue_or_pr.clone())
        );
        assert!(
            sm.state.hold_deadline.is_some(),
            "the hold deadline is read from the relay's status"
        );
        assert_eq!(events, vec![Event::State(sm.state.clone())]);

        // A poll while paused keeps the pause and the task.
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Paused);
        assert!(sm.state.task.is_some());

        sm.handle_command(ServiceCommand::Resume).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Working);
        assert!(!fake.is_relay_paused());
        assert_eq!(fake.get_relay_status().status, "working");
        // The same task continues.
        assert_eq!(
            sm.state.task.as_ref().map(|t| t.issue_or_pr.clone()),
            Some(task.issue_or_pr)
        );
        assert!(sm.state.hold_deadline.is_none());
    }

    /// Resume on a relay that holds no task: there is no work to go back to,
    /// so the window shows it waiting, not working, and a Start pressed while
    /// it waits changes nothing.
    #[tokio::test]
    async fn a_relay_without_a_task_is_shown_waiting_after_resume_and_start() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!((sm.state.mode, &sm.state.task), (Mode::Idle, &None));
        let waiting = sm.state.reason.clone();
        assert!(waiting.is_some());

        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Idle, "a Start while it waits");
        assert_eq!(sm.state.reason, waiting);

        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Paused);
        sm.handle_command(ServiceCommand::Resume).await.unwrap();
        assert!(!fake.is_relay_paused());
        assert_eq!(sm.state.mode, Mode::Idle, "after Resume");
        assert_eq!(sm.state.reason, None, "no longer paused");
    }

    /// The same for a named relay, which has its own Pause and Resume.
    #[tokio::test]
    async fn a_named_relay_without_a_task_is_shown_waiting_after_resume_and_start() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let name = "test-hive-review";
        sm.handle_command(add_relay(name, None)).await.unwrap();
        named_status(&fake, name, "ready", false);
        sm.handle_command(start_named(name)).await.unwrap();
        assert_eq!(sm.named[0].view.mode, Mode::Idle);
        let waiting = sm.named[0].view.reason.clone();

        sm.handle_command(start_named(name)).await.unwrap();
        assert_eq!(sm.named[0].view.mode, Mode::Idle, "a Start while it waits");
        assert_eq!(sm.named[0].view.reason, waiting);

        for resume in ["Resume", "Start"] {
            sm.handle_command(ServiceCommand::PauseNamed { name: name.into() }).await.unwrap();
            assert_eq!(sm.named[0].view.mode, Mode::Paused);
            let command = match resume {
                "Resume" => ServiceCommand::ResumeNamed { name: name.into() },
                _ => start_named(name),
            };
            sm.handle_command(command).await.unwrap();
            assert_eq!(sm.named[0].view.mode, Mode::Idle, "after {resume}");
            assert_eq!(sm.named[0].view.reason, None, "no longer paused");
        }
    }

    #[tokio::test]
    async fn a_successful_pause_is_shown_when_its_status_read_fails() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        let task = sm.state.task.clone();
        let quota = sm.state.quota.clone();
        fake.set_fail(
            "relay_status",
            HiveError::Other("status unavailable".into()),
        );

        let events = sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert!(fake.is_relay_paused());
        assert_eq!(sm.state.mode, Mode::Paused);
        assert_eq!(sm.state.reason, Some(Reason::paused()));
        assert_eq!(sm.state.relay.as_ref().unwrap().status, RelayStatus::Paused);
        assert_eq!(sm.state.task, task);
        assert_eq!(sm.state.quota, quota);
        assert!(sm.state.hold_deadline.is_none());
        assert_eq!(events, vec![Event::State(sm.state.clone())]);
    }

    #[tokio::test]
    async fn pause_without_relay_pause_is_refused_in_plain_language() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut caps = fake.capabilities().unwrap();
        caps.hivectl_relay_pause = false;
        fake.set_capabilities(caps);
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        with_task(&fake, "working");
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Working);

        let events = sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert!(has_error(&events, "FEATURE_MISSING"), "{events:?}");
        assert!(events
            .iter()
            .any(|e| matches!(e, Event::Error { text, .. } if text.contains("cannot pause"))));
        // No pause is faked: the relay still works and the mode says so.
        assert_eq!(sm.state.mode, Mode::Working);
        assert!(!fake.is_relay_paused());
        assert_eq!(fake.get_relay_status().status, "working");
    }

    #[tokio::test]
    async fn a_pause_that_fails_is_reported_and_not_faked() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        fake.set_fail("relay_pause", HiveError::Other("hivectl refused".into()));
        let mut sm = working_machine(fake.clone()).await;

        let events = sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert!(has_error(&events, "RELAY_PAUSE_FAILED"), "{events:?}");
        assert_eq!(sm.state.mode, Mode::Working);
        assert!(!fake.is_relay_paused());
        assert!(
            sm.state.task.is_some(),
            "the task is still shown as running"
        );
    }

    #[tokio::test]
    async fn a_resume_that_fails_is_reported_and_the_poll_show_the_pause_again() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Paused);

        fake.set_fail("relay_resume", HiveError::Other("hivectl refused".into()));
        let events = sm.handle_command(ServiceCommand::Resume).await.unwrap();
        assert!(has_error(&events, "RELAY_RESUME_FAILED"), "{events:?}");

        // The window does not keep showing work the relay is not doing:
        // the next poll reports the pause again.
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Paused);
        assert!(sm.state.task.is_some());
    }

    #[tokio::test]
    async fn no_new_tasks_while_paused_leaves_the_relay_paused() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert_eq!(fake.get_relay_status().status, "paused");

        let events = sm
            .handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert!(
            has_error(&events, "NO_NEW_TASKS_WHILE_PAUSED"),
            "{events:?}"
        );
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Paused);
        assert!(fake.is_relay_paused());
        assert_eq!(fake.get_relay_status().status, "paused");
        assert_eq!(
            crate::status::surface(&sm.state).kind,
            crate::status::StatusKind::Paused
        );

        sm.handle_command(ServiceCommand::Resume).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Working);
        assert_eq!(fake.get_relay_status().status, "working");
    }

    #[tokio::test]
    async fn a_finish_first_quit_continues_a_paused_task_so_it_can_finish() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert!(fake.is_relay_paused());

        sm.handle_command(ServiceCommand::Quit { finish_first: true })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);
        // The paused task runs again so the quit can finish; no new one
        // starts.
        assert!(!fake.is_relay_paused());
        assert_eq!(fake.get_relay_status().status, "draining");
        assert!(sm.state.task.is_some());

        // Once the task is done, the relay is stopped and the service idle.
        let mut relay_status = fake.get_relay_status();
        relay_status.current_task = None;
        fake.set_relay_status(relay_status);
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Idle);
        assert_eq!(fake.get_relay_status().status, "stopped");
    }

    /// A clock the test moves by hand, starting now.
    fn manual_clock() -> (Clock, Arc<std::sync::Mutex<std::time::Instant>>) {
        let now = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let read = now.clone();
        (Arc::new(move || *read.lock().unwrap()), now)
    }

    fn advance(now: &std::sync::Mutex<std::time::Instant>, minutes: u64) {
        *now.lock().unwrap() += std::time::Duration::from_secs(minutes * 60);
    }

    fn hand_back_notices(events: &[Event]) -> Vec<String> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Notice { reason } if notify::is_hand_back_notice(reason) => {
                    Some(reason.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// A working machine whose hold timer reads a clock the test moves.
    async fn paused_machine(
        fake: Arc<FakeHiveClient>,
    ) -> (ServiceStateMachine, Arc<std::sync::Mutex<std::time::Instant>>) {
        let (clock, now) = manual_clock();
        let mut sm = working_machine(fake.clone()).await.with_clock(clock);
        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Paused);
        assert!(fake.is_relay_paused());
        (sm, now)
    }

    #[tokio::test]
    async fn a_long_pause_is_handed_back_before_the_hives_hold_limit() {
        let fake = Arc::new(FakeHiveClient::new());
        let (mut sm, now) = paused_machine(fake.clone()).await;
        // The fake hive holds a paused task for an hour.
        assert!(sm.state.hold_deadline.is_some());

        // Well before the limit the pause is left alone.
        advance(&now, 50);
        let events = sm.poll_relay().await;
        assert!(hand_back_notices(&events).is_empty(), "{events:?}");
        assert_eq!(sm.state.mode, Mode::Paused);
        assert!(fake.get_relay_status().current_task.is_some());

        // Five minutes before it, the task goes back to the hive.
        advance(&now, 6);
        let events = sm.poll_relay().await;
        let notices = hand_back_notices(&events);
        assert_eq!(notices.len(), 1, "{events:?}");
        assert!(notices[0].contains("hivecommons/forager #70"), "{notices:?}");
        assert!(notices[0].contains("handed back to the hive"), "{notices:?}");

        // The hive holds no task for the contributor, nothing runs, and
        // the window says why.
        let status = fake.get_relay_status();
        assert!(status.current_task.is_none());
        assert_eq!(status.status, "stopped");
        assert_eq!(sm.state.mode, Mode::Idle);
        assert_eq!(sm.state.reason, Some(Reason::handed_back()));
        assert!(sm.state.task.is_none());
        assert!(sm.state.hold_deadline.is_none());
        assert_eq!(sm.state.relay.as_ref().unwrap().status, RelayStatus::Stopped);
        assert!(events.contains(&Event::State(sm.state.clone())));

        // The relay is no longer supervised: later polls read nothing and
        // notify nothing again.
        let asked = fake.relay_status_names().len();
        advance(&now, 30);
        assert!(sm.poll_relay().await.is_empty());
        assert_eq!(fake.relay_status_names().len(), asked);
    }

    #[tokio::test]
    async fn without_a_hold_deadline_a_pause_is_handed_back_after_25_minutes() {
        let fake = Arc::new(FakeHiveClient::new());
        let (mut sm, now) = paused_machine(fake.clone()).await;
        // A hive without the paused state reports no hold deadline.
        let mut status = fake.get_relay_status();
        status.current_task.as_mut().unwrap().hold_deadline = None;
        fake.set_relay_status(status);

        advance(&now, 20);
        sm.poll_relay().await;
        assert!(sm.state.hold_deadline.is_none());
        assert_eq!(sm.state.mode, Mode::Paused);

        advance(&now, 6);
        let events = sm.poll_relay().await;
        assert_eq!(hand_back_notices(&events).len(), 1, "{events:?}");
        assert_eq!(sm.state.reason, Some(Reason::handed_back()));
        assert!(fake.get_relay_status().current_task.is_none());
    }

    #[tokio::test]
    async fn a_pause_resumed_in_time_is_never_handed_back() {
        let fake = Arc::new(FakeHiveClient::new());
        let (mut sm, now) = paused_machine(fake.clone()).await;
        advance(&now, 30);
        sm.handle_command(ServiceCommand::Resume).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Working);

        advance(&now, 60);
        let events = sm.poll_relay().await;
        assert!(hand_back_notices(&events).is_empty(), "{events:?}");
        assert_eq!(sm.state.mode, Mode::Working);
        assert!(fake.get_relay_status().current_task.is_some());
    }

    #[tokio::test]
    async fn a_resume_that_fails_still_hands_the_task_back_in_time() {
        let fake = Arc::new(FakeHiveClient::new());
        let (mut sm, now) = paused_machine(fake.clone()).await;
        fake.set_fail("relay_resume", HiveError::Other("hivectl refused".into()));
        sm.handle_command(ServiceCommand::Resume).await.unwrap();
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Paused);
        assert!(fake.is_relay_paused());

        // The task is still frozen, so it still goes back before the limit.
        advance(&now, 56);
        let events = sm.poll_relay().await;
        assert_eq!(hand_back_notices(&events).len(), 1, "{events:?}");
        assert_eq!(sm.state.reason, Some(Reason::handed_back()));
        assert!(fake.get_relay_status().current_task.is_none());
    }

    #[tokio::test]
    async fn a_hand_back_that_fails_keeps_the_pause_and_says_nothing_yet() {
        let fake = Arc::new(FakeHiveClient::new());
        let (mut sm, now) = paused_machine(fake.clone()).await;
        fake.set_fail("relay_hand_back", HiveError::Other("hivectl refused".into()));
        fake.set_fail("relay_stop", HiveError::Other("hivectl refused".into()));

        advance(&now, 56);
        let events = sm.poll_relay().await;
        assert!(hand_back_notices(&events).is_empty(), "{events:?}");
        assert_eq!(sm.state.mode, Mode::Paused);
        assert!(sm.relay.as_ref().is_some_and(Relay::is_paused));
    }

    #[tokio::test]
    async fn a_hand_back_that_only_stops_the_relay_says_the_lease_still_holds_it() {
        let fake = Arc::new(FakeHiveClient::new());
        let (mut sm, now) = paused_machine(fake.clone()).await;
        fake.set_fail("relay_hand_back", HiveError::Other("no hand-back frame".into()));

        advance(&now, 56);
        let events = sm.poll_relay().await;
        let notices = hand_back_notices(&events);
        assert_eq!(notices.len(), 1, "{events:?}");
        assert!(notices[0].contains("lease runs out"), "{notices:?}");
        assert_eq!(fake.get_relay_status().status, "stopped");
        assert_eq!(sm.state.reason, Some(Reason::handed_back()));
        assert!(sm.relay.is_none());
    }

    #[tokio::test]
    async fn a_newer_release_is_shown_once() {
        let mut sm = ready_machine();
        let events = sm.set_update_available("0.2.0".into()).await;
        assert_eq!(sm.state.update_available.as_deref(), Some("0.2.0"));
        assert_eq!(events.len(), 1);
        assert!(sm.set_update_available("0.2.0".into()).await.is_empty());
    }

    /// An update check that could not reach GitHub.
    fn failed_update_check() -> Result<Option<String>, HiveError> {
        Err(HiveError::HttpFailed("error sending request".into()))
    }

    #[tokio::test]
    async fn update_checks_that_keep_failing_are_shown_once() {
        let mut sm = ready_machine();

        // One or two failed checks say nothing: the next one may get through.
        for _ in 0..2 {
            let events = sm.record_update_check(failed_update_check()).await;
            assert!(events.is_empty(), "{events:?}");
            assert!(!sm.state.update_check_failing);
        }

        // The third in a row is published: nothing is known about newer
        // releases any more, and the window must be able to say so.
        let events = sm.record_update_check(failed_update_check()).await;
        assert!(
            sm.state.update_check_failing,
            "three failed update checks in a row left the state silent"
        );
        assert_eq!(events, vec![Event::State(sm.state.clone())]);
        // Nothing is guessed about a newer release.
        assert_eq!(sm.state.update_available, None);

        // Further failures change nothing, so nothing is published again.
        let events = sm.record_update_check(failed_update_check()).await;
        assert!(events.is_empty(), "{events:?}");
        assert!(sm.state.update_check_failing);
    }

    #[tokio::test]
    async fn a_successful_update_check_clears_the_failing_state() {
        let mut sm = ready_machine();
        for _ in 0..3 {
            sm.record_update_check(failed_update_check()).await;
        }
        assert!(
            sm.state.update_check_failing,
            "three failed update checks in a row left the state silent"
        );

        // A check that gets through, with nothing newer published, clears it.
        let events = sm.record_update_check(Ok(None)).await;
        assert!(!sm.state.update_check_failing);
        assert_eq!(events, vec![Event::State(sm.state.clone())]);

        // The count restarted: two more failures are not enough to show it.
        for _ in 0..2 {
            let events = sm.record_update_check(failed_update_check()).await;
            assert!(events.is_empty(), "{events:?}");
        }
        assert!(!sm.state.update_check_failing);
        sm.record_update_check(failed_update_check()).await;
        assert!(sm.state.update_check_failing);
    }

    #[tokio::test]
    async fn update_checks_that_only_sometimes_fail_are_not_shown() {
        let mut sm = ready_machine();
        // The first check that gets an answer records when it happened;
        // with the clock fixed, later ones change nothing.
        sm.record_update_check(Ok(None)).await;
        // Each check that gets through resets the count.
        for _ in 0..4 {
            for _ in 0..2 {
                sm.record_update_check(failed_update_check()).await;
            }
            let events = sm.record_update_check(Ok(None)).await;
            assert!(events.is_empty(), "{events:?}");
            assert!(!sm.state.update_check_failing);
        }
    }

    #[tokio::test]
    async fn a_check_that_gets_an_answer_records_when_it_last_happened() {
        let mut sm = ready_machine();
        assert_eq!(sm.state.update_check_last_ok, None);

        sm.record_update_check(Ok(None)).await;
        assert_eq!(sm.state.update_check_last_ok, Some(ANSWERED_AT));

        // A failed check says nothing about when the last answer came.
        sm.record_update_check(failed_update_check()).await;
        assert_eq!(sm.state.update_check_last_ok, Some(ANSWERED_AT));
    }

    #[tokio::test]
    async fn a_restarted_service_remembers_when_the_check_last_got_an_answer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut sm = ready_machine().with_settings_file(path.clone());
        sm.record_update_check(Ok(None)).await;
        assert_eq!(sm.state.update_check_last_ok, Some(ANSWERED_AT));

        // The service starts again over the same settings: the time of the
        // last answer is still there, so once checks fail again the window
        // can say since when, not just for this run.
        let restarted = ready_machine().with_settings_file(path);
        assert_eq!(restarted.state.update_check_last_ok, Some(ANSWERED_AT));
    }

    #[tokio::test]
    async fn failing_update_checks_keep_a_release_already_shown() {
        let mut sm = ready_machine();
        sm.record_update_check(Ok(Some("0.2.0".into()))).await;
        assert_eq!(sm.state.update_available.as_deref(), Some("0.2.0"));

        // A release already seen is still published when later checks fail.
        for _ in 0..3 {
            sm.record_update_check(failed_update_check()).await;
        }
        assert!(
            sm.state.update_check_failing,
            "three failed update checks in a row left the state silent"
        );
        assert_eq!(sm.state.update_available.as_deref(), Some("0.2.0"));

        // A check that gets through and finds a newer release shows the
        // release and clears the failing state in one published state.
        let events = sm.record_update_check(Ok(Some("0.3.0".into()))).await;
        assert!(!sm.state.update_check_failing);
        assert_eq!(sm.state.update_available.as_deref(), Some("0.3.0"));
        assert_eq!(events, vec![Event::State(sm.state.clone())]);
    }

    #[tokio::test]
    async fn a_withdrawn_release_is_shown_once() {
        let mut sm = ready_machine();
        let withdrawn = KnownBadRelease {
            version: "0.2.1".into(),
            install: "0.2.0".into(),
        };
        let events = sm.set_known_bad(Some(withdrawn.clone())).await;
        assert_eq!(sm.state.known_bad, Some(withdrawn.clone()));
        // One notice, saying what to install instead, and the state beside
        // it: a contributor with the window closed hears the withdrawal.
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0],
            Event::Notice {
                reason: notify::known_bad_notice(&withdrawn)
            }
        );
        assert_eq!(events[1], Event::State(sm.state.clone()));
        assert!(sm.set_known_bad(Some(withdrawn)).await.is_empty());
    }

    #[tokio::test]
    async fn a_withdrawn_release_notifies_again_when_the_install_target_moves() {
        let mut sm = ready_machine();
        sm.set_known_bad(Some(KnownBadRelease {
            version: "0.2.1".into(),
            install: "0.2.0".into(),
        }))
        .await;
        // The fix-forward release is out, so the entry is repointed at it:
        // the contributor is told the new version to install.
        let events = sm
            .set_known_bad(Some(KnownBadRelease {
                version: "0.2.1".into(),
                install: "0.2.2".into(),
            }))
            .await;
        assert_eq!(events.len(), 2);
        assert!(matches!(events[0], Event::Notice { .. }));
    }

    #[tokio::test]
    async fn a_withdrawal_taken_back_is_no_longer_shown() {
        let mut sm = ready_machine();
        sm.set_known_bad(Some(KnownBadRelease {
            version: "0.2.1".into(),
            install: "0.2.0".into(),
        }))
        .await;
        let events = sm.set_known_bad(None).await;
        assert_eq!(sm.state.known_bad, None);
        // Taking the withdrawal back is not news: the state alone, no
        // notice.
        assert_eq!(events, vec![Event::State(sm.state.clone())]);
        assert!(sm.set_known_bad(None).await.is_empty());
    }

    #[tokio::test]
    async fn an_expired_login_is_announced_once_and_cleared_by_signing_in() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();

        let mut status = fake.get_relay_status();
        status.idle_reason = Some("login_expired".into());
        fake.set_relay_status(status.clone());
        let events = sm.poll_relay().await;
        assert_eq!(sm.state.reason, Some(Reason::login_expired(LoginType::Claude)));
        let notices = events.iter().filter(|e| matches!(e, Event::Notice { .. })).count();
        assert_eq!(notices, 1, "{events:?}");
        let again = sm.poll_relay().await;
        assert!(!again.iter().any(|e| matches!(e, Event::Notice { .. })), "{again:?}");

        status.idle_reason = None;
        fake.set_relay_status(status);
        sm.poll_relay().await;
        assert_ne!(sm.state.reason, Some(Reason::login_expired(LoginType::Claude)));
    }

    /// A tool signed in to on this computer shows up as ToolSignInNeeded
    /// (for_tool rewrites LoginExpired so the reason carries the tool's
    /// sign-in command). The notice is sent anyway, once.
    #[tokio::test]
    async fn a_codex_relay_whose_sign_in_ended_is_announced_once() {
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(ServiceCommand::SetTool { hive: None, tool: "codex".into() })
            .await
            .unwrap();
        sm.handle_command(ServiceCommand::GiveConsent {
            statement: join::CONSENT_STATEMENT_NUMBER,
        })
        .await
        .unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();

        let mut status = fake.get_relay_status();
        status.idle_reason = Some("login_expired".into());
        fake.set_relay_status(status);
        let events = sm.poll_relay().await;
        assert_eq!(
            sm.state.reason,
            Some(Reason::tool_sign_in_needed("codex login --device-auth"))
        );
        let notice = events
            .iter()
            .find_map(|e| match e {
                Event::Notice { reason } => Some(reason.clone()),
                _ => None,
            })
            .expect("the ended sign-in is announced");
        assert!(notify::is_login_notice(&notice), "{notice}");
        assert!(notify::notification_body(&notice).contains("codex login --device-auth"));
        let again = sm.poll_relay().await;
        assert!(!again.iter().any(|e| matches!(e, Event::Notice { .. })), "{again:?}");
    }

    #[tokio::test]
    async fn an_idle_no_new_tasks_drain_does_not_hold_the_hive() {
        let mut sm = ready_machine_with_hive();
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);

        let events = sm.handle_command(join("other-hive")).await.unwrap();
        assert!(!has_error(&events, "SWITCH_WHILE_WORKING"));
        assert_eq!(sm.state.hive.as_ref().unwrap().hive_name, "other-hive");
        assert_ne!(sm.state.setup.consent, CheckResult::Ok);
    }

    /// Run the relay start `plan` the way the service runtime does, outside
    /// any command, and record it.
    async fn finish_planned_start(sm: &mut ServiceStateMachine, plan: StartPlan) {
        let StartPlan::Relay {
            client,
            profile,
            reserve,
            role,
            tool,
            model,
            max_new_tasks,
        } = plan
        else {
            panic!("expected a relay start");
        };
        let started =
            start_relay(client, profile, reserve, role, tool, model, max_new_tasks).await;
        sm.finish_start(started).await;
    }

    /// A start gets the hive's own limits, and the defaults for what the hive
    /// has none for. With none at all the start is left alone.
    #[tokio::test]
    async fn a_start_gets_the_limits_of_its_hive() {
        let limits = |memory_gb, cpus| crate::settings::RelayLimits { memory_gb, cpus };
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let hive = sm.joined_hive_name();
        let steps = [
            (None, limits(None, None)),
            (None, limits(Some(6), Some(3))),
            (hive.clone(), limits(Some(8), None)),
            (Some("another".to_string()), limits(Some(12), Some(12))),
        ];
        for (hive, limits) in steps {
            sm.handle_command(ServiceCommand::SetLimits { hive, limits }).await.unwrap();
            sm.handle_command(ServiceCommand::Start).await.unwrap();
            sm.handle_command(ServiceCommand::Quit { finish_first: false }).await.unwrap();
        }
        let own = limits(Some(8), Some(3));
        let given = [limits(None, None), limits(Some(6), Some(3)), own, own];
        assert_eq!(fake.relay_start_limits(), given);
    }

    #[tokio::test]
    async fn no_new_tasks_during_a_relay_start_is_refused() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let plan = sm.begin_start().await;
        let events = sm
            .handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert!(has_error(&events, "START_IN_PROGRESS"), "{events:?}");
        assert_ne!(sm.state.mode, Mode::Draining);

        finish_planned_start(&mut sm, plan).await;
        let events = sm
            .handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert!(!has_error(&events, "START_IN_PROGRESS"), "{events:?}");
        assert_eq!(sm.state.mode, Mode::Draining);
        assert_eq!(fake.get_relay_status().status, "draining");
    }

    #[tokio::test]
    async fn quit_during_a_relay_start_is_refused() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let plan = sm.begin_start().await;
        let events = sm
            .handle_command(ServiceCommand::Quit { finish_first: false })
            .await
            .unwrap();
        assert!(has_error(&events, "START_IN_PROGRESS"), "{events:?}");

        finish_planned_start(&mut sm, plan).await;
        with_task(&fake, "working");
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Working);
        sm.handle_command(ServiceCommand::Quit { finish_first: false })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Idle);
        assert_eq!(fake.get_relay_status().status, "stopped");
    }

    #[tokio::test]
    async fn quit_stops_a_relay_that_is_ready_but_idle() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let plan = sm.begin_start().await;
        finish_planned_start(&mut sm, plan).await;
        // A started relay with no task in flight rests in Idle: it is
        // still supervised and still takes work, so a quit must stop it.
        assert_eq!(sm.state.mode, Mode::Idle);
        assert!(sm.relay.is_some());
        sm.handle_command(ServiceCommand::Quit { finish_first: false })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Idle);
        assert!(sm.relay.is_none());
        assert_eq!(fake.get_relay_status().status, "stopped");
    }

    #[tokio::test]
    async fn quit_that_finishes_first_stops_an_idle_relay_at_once() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let plan = sm.begin_start().await;
        finish_planned_start(&mut sm, plan).await;
        assert_eq!(sm.state.mode, Mode::Idle);
        sm.handle_command(ServiceCommand::Quit { finish_first: true })
            .await
            .unwrap();
        // No task is running, so there is nothing to wait for: the relay
        // is stopped now, not left draining until the next poll.
        assert_eq!(sm.state.mode, Mode::Idle);
        assert!(sm.relay.is_none());
        assert_eq!(fake.get_relay_status().status, "stopped");
    }

    #[tokio::test]
    async fn joining_during_a_relay_start_is_refused() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let plan = sm.begin_start().await;
        let events = sm.handle_command(join("other-hive")).await.unwrap();
        assert!(has_error(&events, "START_IN_PROGRESS"), "{events:?}");
        finish_planned_start(&mut sm, plan).await;
        assert_eq!(
            sm.state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("test-hive")
        );
    }

    #[tokio::test]
    async fn a_failed_relay_start_lets_commands_through_again() {
        let fake = Arc::new(FakeHiveClient::new());
        fake.set_fail("relay_start", HiveError::Other("no container".into()));
        let mut sm = consenting_machine(fake.clone()).await;
        let plan = sm.begin_start().await;
        finish_planned_start(&mut sm, plan).await;
        let events = sm.handle_command(join("other-hive")).await.unwrap();
        assert!(!has_error(&events, "START_IN_PROGRESS"), "{events:?}");
    }

    #[tokio::test]
    async fn finishing_a_join_during_a_relay_start_is_refused() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake).await;
        let plan = sm.begin_start().await;
        let joined = HiveRef {
            hub_url: "https://hub.example.com".into(),
            hive_name: "other-hive".into(),
            description: None,
            open_work_count: 0,
        };
        let events = sm.finish_join("other-hive".into(), Some(Ok(joined))).await;
        assert!(has_error(&events, "START_IN_PROGRESS"), "{events:?}");
        finish_planned_start(&mut sm, plan).await;
        assert_eq!(sm.state.hive.as_ref().unwrap().hive_name, "test-hive");
        assert_eq!(sm.state.setup.consent, CheckResult::Ok);
    }

    fn set_role(role: &str) -> ServiceCommand {
        ServiceCommand::SetRole {
            role: Some(role.to_string()),
        }
    }

    /// The default: with no role chosen, Start asks hivectl for none and
    /// the state carries none.
    #[tokio::test]
    async fn start_without_a_role_asks_the_hive_for_none() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(fake.relay_starts(), [("test-hive".to_string(), None)]);
        assert_eq!(sm.state.relay_role, None);
        assert_eq!(sm.state.relay.as_ref().unwrap().role, None);
        let sent = serde_json::to_string(&sm.state).unwrap();
        assert!(!sent.contains("role"), "{sent}");
    }

    /// The chosen role reaches the relay's launch and shows on the relay.
    #[tokio::test]
    async fn start_asks_the_hive_for_the_chosen_role() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let events = sm.handle_command(set_role(" Reviewer ")).await.unwrap();
        assert!(!events.iter().any(|e| matches!(e, Event::Error { .. })), "{events:?}");
        assert_eq!(sm.state.relay_role.as_deref(), Some("reviewer"));

        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(
            fake.relay_starts(),
            [("test-hive".to_string(), Some("reviewer".to_string()))]
        );
        assert_eq!(
            sm.state.relay.as_ref().unwrap().role.as_deref(),
            Some("reviewer")
        );
        assert_eq!(sm.relay.as_ref().and_then(Relay::role), Some("reviewer"));
    }

    /// A role changed while the relay runs is kept for the next start; the
    /// running relay still shows the role it started with.
    #[tokio::test]
    async fn a_role_changed_while_the_relay_runs_applies_to_the_next_start() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(set_role("scanner")).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        sm.handle_command(set_role("reviewer")).await.unwrap();
        sm.poll_relay().await;
        assert_eq!(sm.state.relay_role.as_deref(), Some("reviewer"));
        assert_eq!(
            sm.state.relay.as_ref().unwrap().role.as_deref(),
            Some("scanner")
        );

        sm.handle_command(ServiceCommand::Quit { finish_first: false })
            .await
            .unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(
            fake.relay_starts().last(),
            Some(&("test-hive".to_string(), Some("reviewer".to_string())))
        );
    }

    /// Clearing the role goes back to general work.
    #[tokio::test]
    async fn clearing_the_role_goes_back_to_no_role() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(set_role("reviewer")).await.unwrap();
        sm.handle_command(ServiceCommand::SetRole { role: None })
            .await
            .unwrap();
        assert_eq!(sm.state.relay_role, None);
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(fake.relay_starts(), [("test-hive".to_string(), None)]);
    }

    /// The role is saved per relay, so it survives a restart of the
    /// service and belongs to that hive's relay only.
    #[tokio::test]
    async fn a_role_is_saved_for_its_own_relay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine()
            .with_hive(fake.clone())
            .with_settings_file(path.clone());
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(set_role("reviewer")).await.unwrap();
        assert_eq!(sm.settings.relay_role("test-hive"), Some("reviewer"));
        assert_eq!(sm.settings.relay_role("other-hive"), None);

        let mut restarted = ready_machine().with_hive(fake).with_settings_file(path);
        assert_eq!(restarted.state.relay_role, None, "no hive is joined yet");
        restarted.handle_command(join("test-hive")).await.unwrap();
        assert_eq!(restarted.state.relay_role.as_deref(), Some("reviewer"));
    }

    /// A restarted service restores the hive's saved role with the hive,
    /// so the window shows the role that Start then asks the hive for.
    #[tokio::test]
    async fn a_restarted_service_shows_the_role_saved_for_its_hive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let fake = Arc::new(FakeHiveClient::new());

        // The run before the restart: joined, consented, role chosen.
        let mut sm = ready_machine()
            .with_hive(fake.clone())
            .with_settings_file(path.clone());
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent()).await.unwrap();
        sm.handle_command(set_role("reviewer")).await.unwrap();

        // The service starts again over the same settings and profiles.
        let mut restarted = ready_machine()
            .with_hive(fake.clone())
            .with_settings_file(path);
        restarted.finish_restore(restore_from(&fake)).await;
        assert_eq!(
            restarted.state.relay_role.as_deref(),
            Some("reviewer"),
            "the window fills the Agent role box from relay_role"
        );

        // Start asks the hive for the role the window showed, and the
        // running relay's role and the saved one agree.
        restarted.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(
            fake.relay_starts(),
            [("test-hive".to_string(), Some("reviewer".to_string()))]
        );
        assert_eq!(
            restarted.state.relay.as_ref().unwrap().role,
            restarted.state.relay_role
        );
    }

    #[tokio::test]
    async fn a_role_needs_a_joined_hive_and_a_plain_name() {
        let mut sm = ready_machine_with_hive();
        let events = sm.handle_command(set_role("reviewer")).await.unwrap();
        assert!(
            matches!(&events[..], [Event::Error { code, .. }] if code == "NO_HIVE"),
            "{events:?}"
        );

        let mut sm = consenting_machine(Arc::new(FakeHiveClient::new())).await;
        let events = sm.handle_command(set_role("reviewer --all")).await.unwrap();
        assert!(
            matches!(&events[..], [Event::Error { code, .. }] if code == "INVALID_ROLE"),
            "{events:?}"
        );
        assert_eq!(sm.state.relay_role, None);
    }

    /// A hive that refuses the role leaves no relay running, and the window
    /// is told why in plain words.
    #[tokio::test]
    async fn a_role_the_hive_refuses_needs_attention_and_says_why() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(set_role("reviewer")).await.unwrap();
        fake.set_fail(
            "relay_start",
            HiveError::HivectlFailed {
                command: "hivectl relay start test-hive".into(),
                code: 1,
                stderr: "Authentication with wss://hub.example/contribute failed: agent role \"reviewer\" is not enabled for contributor delegation\n".into(),
            },
        );
        let events = sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(
            events.iter().any(|e| matches!(e, Event::Error { code, .. } if code == "ROLE_REFUSED")),
            "{events:?}"
        );
        assert_eq!(sm.state.mode, Mode::NeedsAttention);
        assert!(sm.relay.is_none());
        assert_eq!(
            sm.state.reason,
            Some(Reason::role_refused("reviewer", crate::reason::RoleRefusal::NotAllowed))
        );
    }

    fn set_model(hive: &str, model: &str, effort: &str) -> ServiceCommand {
        ServiceCommand::SetModel {
            hive: hive.to_string(),
            model: model.to_string(),
            effort: effort.to_string(),
        }
    }

    /// The choice the tests save, as the settings and the state carry it.
    fn opus_high() -> Option<crate::settings::SavedModel> {
        Some(crate::settings::SavedModel {
            model: "claude-opus-5-5".to_string(),
            effort: "high".to_string(),
        })
    }

    /// The same choice as the fake hive's `relay_start_models` reports it.
    fn given_opus_high() -> Option<(String, String)> {
        Some(("claude-opus-5-5".to_string(), "high".to_string()))
    }

    /// Save that choice for `test-hive`.
    async fn save_opus_high(sm: &mut ServiceStateMachine) -> Vec<Event> {
        sm.handle_command(set_model("test-hive", "claude-opus-5-5", "high")).await.unwrap()
    }

    /// The one error a refused command answers with, as (code, text).
    fn refusal(events: &[Event]) -> Option<(&str, &str)> {
        match events {
            [Event::Error { code, text }] => Some((code.as_str(), text.as_str())),
            _ => None,
        }
    }

    /// The saved model and effort reach the relay's launch.
    #[tokio::test]
    async fn start_gives_the_relay_the_saved_model_and_effort() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let events = save_opus_high(&mut sm).await;
        assert!(!events.iter().any(|e| matches!(e, Event::Error { .. })), "{events:?}");

        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(fake.relay_start_models(), [given_opus_high()]);
        assert!(sm.relay.is_some());
    }

    /// The default: with nothing saved, Start gives the relay no model and
    /// no effort, exactly as before they could be saved, and the state
    /// carries none.
    #[tokio::test]
    async fn start_without_a_saved_model_and_effort_gives_the_relay_none() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let events = sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(!events.iter().any(|e| matches!(e, Event::Error { .. })), "{events:?}");
        assert_eq!(fake.relay_start_models(), [None]);
        assert!(sm.relay.is_some());
        assert_eq!(sm.state.relay_model, None);
        let sent = serde_json::to_string(&sm.state).unwrap();
        assert!(!sent.contains("relay_model"), "{sent}");
    }

    /// The window is sent the saved choice in the state, so it can show it.
    #[tokio::test]
    async fn the_saved_model_and_effort_are_in_the_state() {
        let mut sm = consenting_machine(Arc::new(FakeHiveClient::new())).await;
        let events = save_opus_high(&mut sm).await;
        assert_eq!(sm.state.relay_model, opus_high());
        assert!(
            matches!(&events[..], [Event::State(sent)] if sent.relay_model == opus_high()),
            "{events:?}"
        );
        let sent = serde_json::to_string(&sm.state).unwrap();
        assert!(
            sent.contains(r#""relay_model":{"model":"claude-opus-5-5","effort":"high"}"#),
            "{sent}"
        );
    }

    /// An empty model with an empty effort forgets the saved choice.
    #[tokio::test]
    async fn an_empty_model_and_effort_forget_the_saved_model_and_effort() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        save_opus_high(&mut sm).await;
        assert_eq!(sm.settings.relay_model("test-hive"), opus_high().as_ref());

        let events = sm.handle_command(set_model("test-hive", "", "")).await.unwrap();
        assert!(!events.iter().any(|e| matches!(e, Event::Error { .. })), "{events:?}");
        assert_eq!(sm.settings.relay_model("test-hive"), None);
        assert_eq!(sm.state.relay_model, None);
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(fake.relay_start_models(), [None]);
    }

    /// The choice is saved in the settings file. A restarted service shows
    /// it with the hive it restores, and the Start that resumes lending
    /// gives it to the relay.
    #[tokio::test]
    async fn a_restarted_service_shows_and_starts_with_the_saved_model_and_effort() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let fake = Arc::new(FakeHiveClient::new());

        // The run before the restart: joined, consented, choice saved.
        let mut sm = ready_machine().with_hive(fake.clone()).with_settings_file(path.clone());
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent()).await.unwrap();
        save_opus_high(&mut sm).await;

        // The service starts again over the same settings and profiles.
        let mut restarted = ready_machine().with_hive(fake.clone()).with_settings_file(path);
        assert_eq!(restarted.state.relay_model, None, "no hive is restored yet");
        restarted.finish_restore(restore_from(&fake)).await;
        assert_eq!(
            restarted.state.relay_model,
            opus_high(),
            "the window shows the saved choice from relay_model"
        );

        restarted.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(fake.relay_start_models(), [given_opus_high()]);
    }

    /// Each hive keeps its own choice: joining another hive shows that
    /// hive's, and joining the first one again shows the first one's.
    #[tokio::test]
    async fn joining_a_hive_shows_the_saved_model_and_effort_of_that_hive() {
        let mut sm = consenting_machine(Arc::new(FakeHiveClient::new())).await;
        save_opus_high(&mut sm).await;
        sm.handle_command(join("other-hive")).await.unwrap();
        assert_eq!(sm.state.relay_model, None);
        assert_eq!(sm.settings.relay_model("other-hive"), None);
        sm.handle_command(join("test-hive")).await.unwrap();
        assert_eq!(sm.state.relay_model, opus_high());
    }

    /// The choice is for the joined hive only, and only values a relay
    /// start accepts are saved. A refused command changes nothing.
    #[tokio::test]
    async fn a_saved_model_and_effort_need_the_joined_hive_and_values_a_start_accepts() {
        let mut sm = ready_machine_with_hive();
        let events = save_opus_high(&mut sm).await;
        assert_eq!(
            refusal(&events),
            Some(("MODEL_NOT_JOINED", "Join test-hive before choosing a model and effort for it"))
        );

        let mut sm = consenting_machine(Arc::new(FakeHiveClient::new())).await;
        let refused = [
            (
                ("other-hive", "claude-opus-5-5", "high"),
                ("MODEL_NOT_JOINED", "Join other-hive before choosing a model and effort for it"),
            ),
            (
                ("test-hive", "claude opus", "high"),
                (
                    "INVALID_MODEL",
                    "the model for this relay start contains ' ', which a relay's environment cannot carry",
                ),
            ),
            (
                ("test-hive", "claude-opus-5-5", "extreme"),
                (
                    "INVALID_MODEL",
                    "the effort \"extreme\" is not one Forager offers (low, medium, high, xhigh, max)",
                ),
            ),
        ];
        for ((hive, model, effort), why) in refused {
            let events = sm.handle_command(set_model(hive, model, effort)).await.unwrap();
            assert_eq!(refusal(&events), Some(why));
        }
        assert_eq!(sm.state.relay_model, None);
        assert!(sm.settings.relay_models.is_empty());
    }

    /// The role and the model are saved apart: setting or clearing one
    /// leaves the other alone, and a start carries both.
    #[tokio::test]
    async fn the_role_and_the_saved_model_are_independent() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(set_role("reviewer")).await.unwrap();
        save_opus_high(&mut sm).await;
        assert_eq!(sm.state.relay_role.as_deref(), Some("reviewer"));
        assert_eq!(sm.state.relay_model, opus_high());

        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(
            fake.relay_starts(),
            [("test-hive".to_string(), Some("reviewer".to_string()))]
        );
        assert_eq!(fake.relay_start_models(), [given_opus_high()]);

        sm.handle_command(ServiceCommand::SetRole { role: None }).await.unwrap();
        assert_eq!(sm.state.relay_role, None);
        assert_eq!(sm.state.relay_model, opus_high());

        sm.handle_command(set_role("scanner")).await.unwrap();
        sm.handle_command(set_model("test-hive", "", "")).await.unwrap();
        assert_eq!(sm.state.relay_model, None);
        assert_eq!(sm.state.relay_role.as_deref(), Some("scanner"));
        assert_eq!(sm.settings.relay_role("test-hive"), Some("scanner"));
    }

    /// A running relay keeps the model and effort it was started with, so
    /// the state carries those beside the choice saved for the next start,
    /// and the window can tell the two apart.
    #[tokio::test]
    async fn the_state_has_what_the_running_relay_was_started_with() {
        // What the window reads: the JSON of the relay's own view.
        fn started_with(sm: &ServiceStateMachine) -> serde_json::Value {
            serde_json::to_value(&sm.state).unwrap()["relay"]["model"].clone()
        }
        let high = serde_json::json!({ "model": "claude-opus-5-5", "effort": "high" });
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        save_opus_high(&mut sm).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(started_with(&sm), high, "after the start");

        // Another effort is chosen and Start is pressed again. The relay is
        // up already, so hivectl is not asked for a second start.
        sm.handle_command(set_model("test-hive", "claude-opus-5-5", "max")).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(fake.relay_start_models(), [given_opus_high()]);
        sm.poll_relay().await;
        assert_eq!(started_with(&sm), high, "the relay still runs with this");
        let saved = sm.state.relay_model.as_ref().map(|saved| saved.effort.as_str());
        assert_eq!(saved, Some("max"), "the choice for the next start");
    }

    #[tokio::test]
    async fn a_reserve_raised_during_a_relay_start_applies_to_that_relay() {
        // The fake relay has 80% left against a 20% reserve.
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let plan = sm.begin_start().await;
        sm.handle_command(ServiceCommand::UpdateSettings {
            quota_reserve_percent: Some(90),
            start_at_login: None,
            skin: None,
        })
        .await
        .unwrap();
        finish_planned_start(&mut sm, plan).await;
        assert_eq!(sm.relay.as_ref().map(Relay::reserve_percent), Some(90));

        sm.poll_relay().await;
        assert_eq!(fake.get_relay_status().status, "draining");
        assert_eq!(sm.state.reason, Some(Reason::quota_reserve_reached()));
    }

    #[tokio::test]
    async fn a_relay_whose_stop_fails_during_a_poll_stays_supervised() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        // Below the reserve, the relay can be neither held nor stopped.
        fake.set_fail("relay_drain", HiveError::Other("hivectl refused".into()));
        fake.set_fail("relay_stop", HiveError::Other("hivectl refused".into()));
        with_quota(&fake, Some(10));
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::NeedsAttention);
        assert!(sm.relay.is_some(), "a relay that may still take work was forgotten");

        // The next poll still reads its status, and tries the stop again.
        let asked = fake.relay_status_names().len();
        sm.poll_relay().await;
        assert!(fake.relay_status_names().len() > asked);
    }

    #[tokio::test]
    async fn persistent_status_read_failures_ask_for_attention() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        fake.set_fail(
            "relay_status",
            HiveError::Other("status unavailable".into()),
        );

        // A few failed reads leave the display alone: a wedged read is
        // common and short.
        for _ in 0..(POLL_FAILURES_BEFORE_ATTENTION - 1) {
            sm.poll_relay().await;
            assert_eq!(sm.state.mode, Mode::Working);
        }

        // Once they have lasted long enough, the service asks for attention
        // instead of showing an unverified "working".
        let events = sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::NeedsAttention);
        assert_eq!(sm.state.reason, Some(Reason::relay_status_unreadable()));
        assert!(
            events.contains(&Event::State(sm.state.clone())),
            "{events:?}"
        );

        // The first successful poll clears the count and the display
        // resumes.
        fake.clear_fail("relay_status");
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Working);
        assert_ne!(sm.state.reason, Some(Reason::relay_status_unreadable()));

        // The count restarted: one failed read is not enough to ask again.
        fake.set_fail(
            "relay_status",
            HiveError::Other("status unavailable".into()),
        );
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Working);
    }

    #[tokio::test]
    async fn intermittent_status_read_failures_do_not_ask_for_attention() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;

        // Each successful read resets the count, so reads that only
        // sometimes fail never ask for attention.
        for _ in 0..(POLL_FAILURES_BEFORE_ATTENTION * 2) {
            fake.set_fail(
                "relay_status",
                HiveError::Other("status unavailable".into()),
            );
            sm.poll_relay().await;
            fake.clear_fail("relay_status");
            sm.poll_relay().await;
            assert_eq!(sm.state.mode, Mode::Working);
        }
    }

    /// A hive whose status read panics once told to, as a crash inside
    /// Forager's own poll path does: the poll's blocking task dies with the
    /// relay inside it.
    struct PanickingPoll {
        inner: FakeHiveClient,
        crash: std::sync::atomic::AtomicBool,
    }

    impl crate::hive::Hive for PanickingPoll {
        fn relay_status(&self, name: &str) -> Result<crate::hive::RelayStatus, HiveError> {
            if self.crash.load(std::sync::atomic::Ordering::Relaxed) {
                panic!("the status read crashed");
            }
            self.inner.relay_status(name)
        }
        fn capabilities(&self) -> Result<crate::state::Capabilities, HiveError> {
            self.inner.capabilities()
        }
        fn hubs_hives(
            &self,
            hub: &str,
        ) -> Result<Vec<crate::hive::HiveListing>, HiveError> {
            self.inner.hubs_hives(hub)
        }
        fn check_model(
            &self,
            hive: &str,
            tool: &str,
            model: &str,
            effort: &str,
        ) -> Result<crate::hive::Admission, HiveError> {
            self.inner.check_model(hive, tool, model, effort)
        }
        fn join(&self, hub: &str, hive: &str) -> Result<crate::state::HiveRef, HiveError> {
            self.inner.join(hub, hive)
        }
        fn joined_hives(&self) -> Result<Vec<crate::hive::JoinedHive>, HiveError> {
            self.inner.joined_hives()
        }
        fn hive_version(&self, hive: &str) -> Result<Option<String>, HiveError> {
            self.inner.hive_version(hive)
        }
        fn relay_start(
            &self,
            profile: &str,
            reserve: u8,
            role: Option<&str>,
            model: Option<crate::hive::RelayModel<'_>>,
        ) -> Result<(), HiveError> {
            self.inner.relay_start(profile, reserve, role, model)
        }
        fn relay_pause(&self, name: &str) -> Result<(), HiveError> {
            self.inner.relay_pause(name)
        }
        fn relay_resume(&self, name: &str) -> Result<(), HiveError> {
            self.inner.relay_resume(name)
        }
        fn relay_drain(&self, name: &str) -> Result<(), HiveError> {
            self.inner.relay_drain(name)
        }
        fn relay_hand_back(&self, name: &str) -> Result<(), HiveError> {
            self.inner.relay_hand_back(name)
        }
        fn relay_stop(&self, name: &str) -> Result<(), HiveError> {
            self.inner.relay_stop(name)
        }
        fn hive_add_relay(
            &self,
            hive: &str,
            name: &str,
            tool: &str,
            model: crate::hive::RelayModel<'_>,
        ) -> Result<(), HiveError> {
            self.inner.hive_add_relay(hive, name, tool, model)
        }
        fn github_sign_in(&self, token: &str) -> Result<(), HiveError> {
            self.inner.github_sign_in(token)
        }
    }

    #[tokio::test]
    async fn a_crashed_poll_re_adopts_the_relay_and_asks_for_attention_at_once() {
        let hive = Arc::new(PanickingPoll {
            inner: FakeHiveClient::new(),
            crash: std::sync::atomic::AtomicBool::new(false),
        });
        let mut sm = ready_machine().with_hive(hive.clone());
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent()).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        with_task(&hive.inner, "working");
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Working);

        // The poll's task crashes with the relay inside it.
        hive.crash.store(true, std::sync::atomic::Ordering::Relaxed);
        let events = sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::NeedsAttention);
        assert_eq!(sm.state.reason, Some(Reason::relay_supervision_crashed()));
        assert!(
            events.contains(&Event::State(sm.state.clone())),
            "{events:?}"
        );

        // The still-running relay was re-adopted, not orphaned: the next
        // poll still finds it, and the crash repeats without supervision
        // stopping or the mode sinking back to the last shown one.
        assert!(sm.relay.is_some(), "the supervised relay was orphaned");
        sm.poll_relay().await;
        assert!(sm.relay.is_some(), "the supervised relay was orphaned");
        assert_eq!(sm.state.mode, Mode::NeedsAttention);
        assert_eq!(sm.state.reason, Some(Reason::relay_supervision_crashed()));

        // Once a check succeeds again, supervision and the display recover.
        hive.crash.store(false, std::sync::atomic::Ordering::Relaxed);
        let asked = hive.inner.relay_status_names().len();
        sm.poll_relay().await;
        assert!(hive.inner.relay_status_names().len() > asked);
        assert_eq!(sm.state.mode, Mode::Working);
        assert_ne!(sm.state.reason, Some(Reason::relay_supervision_crashed()));
    }

    /// A check that crashes does not end the warning that the relays could
    /// not be stopped: the next good check would show them as if they were.
    #[tokio::test]
    async fn a_crashed_poll_keeps_the_warning_that_a_stop_failed() {
        let hive = Arc::new(PanickingPoll {
            inner: FakeHiveClient::new(),
            crash: std::sync::atomic::AtomicBool::new(false),
        });
        let mut sm = ready_machine().with_hive(hive.clone());
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent()).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&hive.inner, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        hive.inner
            .set_fail("relay_stop", HiveError::Other("hivectl refused".into()));
        sm.handle_command(ServiceCommand::Quit {
            finish_first: false,
        })
        .await
        .unwrap();

        for crash in [true, false] {
            hive.crash.store(crash, std::sync::atomic::Ordering::Relaxed);
            sm.poll_relay().await;
            assert!(sm.relay.is_some(), "the supervised relay was orphaned");
            assert!(stop_failed(sm.state.mode, &sm.state.reason), "crash: {crash}");
            assert!(sm.named[0].stop_failed(), "crash: {crash}");
        }
    }

    #[tokio::test]
    async fn a_reserve_above_100_in_the_settings_file_is_held_at_100() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let text = "{\"start_at_login\": false, \"quota_reserve_percent\": 150}";
        std::fs::write(&path, text).unwrap();
        let (tx, _rx) = broadcast::channel(16);
        let sm = ServiceStateMachine::new(AuthToken::new(), tx).with_settings_file(path.clone());
        // The value hivectl is started with comes from here, so it is 100 too.
        assert_eq!(sm.settings.quota_reserve_percent, 100);
        assert!(!dir.path().join("settings.json.unreadable").exists());

        let text = "{\"start_at_login\": false, \"quota_reserve_percent\": 300}";
        std::fs::write(&path, text).unwrap();
        let (tx, _rx) = broadcast::channel(16);
        let sm = ServiceStateMachine::new(AuthToken::new(), tx).with_settings_file(path.clone());
        assert_eq!(sm.settings.quota_reserve_percent, 20);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("settings.json.unreadable")).unwrap(),
            text
        );
    }

    #[tokio::test]
    async fn an_unreadable_settings_file_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let broken = "{\n  \"quota_reserve_percent\": 50,\n  \"consent_rec";
        std::fs::write(&path, broken).unwrap();
        let (tx, _rx) = broadcast::channel(16);
        let sm = ServiceStateMachine::new(AuthToken::new(), tx).with_settings_file(path.clone());
        assert_eq!(sm.settings.quota_reserve_percent, 20);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("settings.json.unreadable")).unwrap(),
            broken
        );
    }

    #[tokio::test]
    async fn a_save_that_cannot_finish_leaves_the_old_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let (tx, _rx) = broadcast::channel(16);
        let mut sm = ServiceStateMachine::new(AuthToken::new(), tx).with_settings_file(path.clone());
        sm.settings.quota_reserve_percent = 50;
        sm.save_settings().unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();

        // A directory stands where the temporary file goes.
        std::fs::create_dir(dir.path().join("settings.json.tmp")).unwrap();
        sm.settings.quota_reserve_percent = 60;
        assert!(sm.save_settings().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
    }

    #[tokio::test]
    async fn choosing_another_hive_stops_the_relay_started_for_the_old_one() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        // A ready relay with no task: the mode is Idle, so the switch is allowed.
        assert_eq!(sm.state.mode, Mode::Idle);
        assert_eq!(fake.get_relay_status().status, "ready");

        sm.handle_command(join("other-hive")).await.unwrap();
        assert_eq!(
            sm.state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("other-hive")
        );
        assert_eq!(fake.get_relay_status().status, "stopped");
        assert!(sm.relay.is_none());

        sm.handle_command(consent()).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(
            sm.relay.as_ref().map(|r| r.profile()),
            Some("other-hive")
        );
    }

    #[tokio::test]
    async fn choosing_another_hive_is_refused_when_the_old_relay_cannot_stop() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        fake.set_fail("relay_stop", HiveError::Other("hivectl refused".into()));

        let events = sm.handle_command(join("other-hive")).await.unwrap();
        assert!(has_error(&events, "RELAY_STOP_FAILED"), "{events:?}");
        assert_eq!(
            sm.state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("test-hive")
        );
        assert_eq!(
            sm.relay.as_ref().map(|r| r.profile()),
            Some("test-hive")
        );
    }

    #[tokio::test]
    async fn a_pause_that_fails_is_withdrawn() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        fake.set_fail(
            "relay_pause",
            HiveError::HivectlFailed {
                command: "hivectl relay pause test-hive -o json".into(),
                code: -1,
                stderr: "timed out after 10s".into(),
            },
        );
        // hivectl wrote the pause request before it timed out, and the
        // request stands: the relay freezes the agent anyway.
        fake.set_relay_paused(true);

        let events = sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert!(has_error(&events, "RELAY_PAUSE_FAILED"), "{events:?}");
        assert!(
            !fake.is_relay_paused(),
            "the standing pause request was not withdrawn"
        );
        assert_eq!(sm.state.mode, Mode::Working);
    }

    #[tokio::test]
    async fn resume_continues_a_pause_forager_did_not_make() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        // The relay reports a pause Forager did not record: one made with
        // hivectl directly, or a request Forager could not withdraw.
        fake.set_relay_paused(true);
        with_task(&fake, "paused");
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Paused);

        sm.handle_command(ServiceCommand::Resume).await.unwrap();
        assert!(!fake.is_relay_paused());
        assert_eq!(fake.get_relay_status().status, "working");
    }

    #[tokio::test]
    async fn no_new_tasks_can_be_turned_off_again_after_a_release_that_failed() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Idle);
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_eq!(fake.get_relay_status().status, "draining");

        // hivectl cannot resume the relay, so the relay stays drained.
        fake.set_fail("relay_resume", HiveError::Other("hivectl refused".into()));
        let events = sm
            .handle_command(ServiceCommand::SetNoNewTasks { enabled: false })
            .await
            .unwrap();
        assert!(has_error(&events, "RELAY_RESUME_FAILED"), "{events:?}");
        assert_eq!(fake.get_relay_status().status, "draining");
        let shown_after_the_failure = sm.state.mode;

        // hivectl works again: turning "No new tasks" off once more must
        // let the relay take work.
        fake.clear_fail("relay_resume");
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false })
            .await
            .unwrap();
        assert_eq!(
            fake.get_relay_status().status,
            "working",
            "the relay is still drained after \"No new tasks\" was turned off again"
        );
        assert_eq!(sm.state.mode, Mode::Idle);
        // While the relay was still drained, the window kept showing it.
        assert_eq!(shown_after_the_failure, Mode::Draining);
    }

    #[tokio::test]
    async fn no_new_tasks_can_be_turned_off_again_after_a_failed_release_with_a_task_running() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_eq!(fake.get_relay_status().status, "draining");

        // hivectl cannot resume the relay, so the relay stays drained.
        fake.set_fail("relay_resume", HiveError::Other("hivectl refused".into()));
        let events = sm
            .handle_command(ServiceCommand::SetNoNewTasks { enabled: false })
            .await
            .unwrap();
        assert!(has_error(&events, "RELAY_RESUME_FAILED"), "{events:?}");
        assert_eq!(fake.get_relay_status().status, "draining");
        let shown_after_the_failure = sm.state.mode;

        // hivectl works again: turning "No new tasks" off once more must
        // let the relay take work.
        fake.clear_fail("relay_resume");
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false })
            .await
            .unwrap();
        assert_eq!(
            fake.get_relay_status().status,
            "working",
            "the relay is still drained after \"No new tasks\" was turned off again"
        );
        assert_eq!(sm.state.mode, Mode::Working);
        // While the relay was still drained, the window kept showing it.
        assert_eq!(shown_after_the_failure, Mode::Draining);
    }

    #[tokio::test]
    async fn no_new_tasks_is_shown_again_once_the_status_can_be_read() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);

        // The status cannot be read for about a minute: the window says so.
        fake.set_fail(
            "relay_status",
            HiveError::Other("status unavailable".into()),
        );
        for _ in 0..POLL_FAILURES_BEFORE_ATTENTION {
            sm.poll_relay().await;
        }
        assert_eq!(sm.state.reason, Some(Reason::relay_status_unreadable()));
        let shown_during_the_outage = sm.state.mode;

        // The status can be read again: "No new tasks" is shown as before.
        fake.clear_fail("relay_status");
        sm.poll_relay().await;
        assert_eq!(
            sm.state.mode,
            Mode::Draining,
            "\"No new tasks\" is not shown again after the status could be read"
        );
        assert_eq!(sm.state.reason, Some(Reason::no_work()));
        // The box stayed ticked while the status could not be read.
        assert_eq!(shown_during_the_outage, Mode::Draining);
    }

    #[tokio::test]
    async fn a_paused_task_can_be_resumed_while_the_status_cannot_be_read() {
        let fake = Arc::new(FakeHiveClient::new());
        let (mut sm, _now) = paused_machine(fake.clone()).await;

        // The status cannot be read for about a minute, then it can again:
        // the pause is shown as before.
        fake.set_fail(
            "relay_status",
            HiveError::Other("status unavailable".into()),
        );
        for _ in 0..POLL_FAILURES_BEFORE_ATTENTION {
            sm.poll_relay().await;
        }
        assert_eq!(sm.state.reason, Some(Reason::relay_status_unreadable()));
        fake.clear_fail("relay_status");
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Paused);
        assert_eq!(sm.state.reason, Some(Reason::paused()));

        // It cannot be read again. Resume still continues the frozen task.
        fake.set_fail(
            "relay_status",
            HiveError::Other("status unavailable".into()),
        );
        for _ in 0..POLL_FAILURES_BEFORE_ATTENTION {
            sm.poll_relay().await;
        }
        assert_eq!(sm.state.reason, Some(Reason::relay_status_unreadable()));
        sm.handle_command(ServiceCommand::Resume).await.unwrap();
        assert!(
            !fake.is_relay_paused(),
            "Resume was ignored while the status could not be read: the task is still frozen"
        );
        assert_eq!(sm.state.mode, Mode::Working);
    }

    #[tokio::test]
    async fn a_settings_file_that_cannot_be_read_as_text_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        // Not valid UTF-8, the usual look of a damaged file: reading it as
        // text fails before any JSON is parsed.
        let broken: &[u8] = b"\xff\xfe{\"quota_reserve_percent\": 50}";
        std::fs::write(&path, broken).unwrap();
        let (tx, _rx) = broadcast::channel(16);
        let sm = ServiceStateMachine::new(AuthToken::new(), tx).with_settings_file(path.clone());
        assert_eq!(sm.settings.quota_reserve_percent, 20);
        let kept = dir.path().join("settings.json.unreadable");
        assert!(
            kept.exists(),
            "a settings file that could not be read was not kept aside"
        );
        assert_eq!(std::fs::read(&kept).unwrap(), broken);
        assert!(!path.exists(), "the unreadable file is still in place");
    }

    #[tokio::test]
    async fn pause_on_an_idle_relay_pauses_it() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        // The relay waits for a task from the hive.
        assert_eq!(sm.state.mode, Mode::Idle);

        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert!(
            fake.is_relay_paused(),
            "Pause was ignored: the idle relay can still take a task"
        );
        assert_eq!(sm.state.mode, Mode::Paused);
        assert_eq!(sm.state.reason, Some(Reason::paused()));

        // Resume lets the relay take work again.
        sm.handle_command(ServiceCommand::Resume).await.unwrap();
        assert!(!fake.is_relay_paused());
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Idle);

        // A relay that needs attention (here: an expired login) is paused
        // the same way.
        let mut status = fake.get_relay_status();
        status.status = "held".to_string();
        status.idle_reason = Some("login_expired".to_string());
        fake.set_relay_status(status);
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::NeedsAttention);
        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert!(fake.is_relay_paused());
        assert_eq!(sm.state.mode, Mode::Paused);
    }

    #[tokio::test]
    async fn pause_while_no_new_tasks_is_refused_out_loud() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);
        let before = sm.state.clone();

        let events = sm.handle_command(ServiceCommand::Pause).await.unwrap();
        let refusal = Event::Error {
            code: "PAUSE_WHILE_NO_NEW_TASKS".to_string(),
            text: "Turn off \"No new tasks\" before pausing".to_string(),
        };
        assert_eq!(
            events,
            vec![refusal],
            "Pause while \"No new tasks\" is on must be refused with an error"
        );
        // Nothing changed: the task still runs and no new one is taken.
        assert_eq!(sm.state, before);
        assert!(!fake.is_relay_paused());
        assert_eq!(fake.get_relay_status().status, "draining");
    }

    /// The status `relay status <name>` answers with for a named relay,
    /// with or without a task in flight.
    fn named_status(fake: &crate::hive::fake::FakeHiveClient, name: &str, status: &str, task: bool) {
        let mut relay_status = fake.get_relay_status();
        relay_status.status = status.to_string();
        relay_status.current_task = task.then(|| crate::hive::RelayTask {
            repository: "hivecommons/forager".into(),
            issue_or_pr: "#70".into(),
            started_at: "2026-12-17T10:00:00Z".into(),
            hold_deadline: None,
        });
        fake.set_named_relay_status(name, relay_status);
    }

    fn add_relay(name: &str, role: Option<&str>) -> ServiceCommand {
        ServiceCommand::AddRelay {
            name: name.into(),
            role: role.map(str::to_string),
            model: "claude-opus-5-5".into(),
            effort: "high".into(),
            tool: None,
        }
    }

    /// The model the tests save a relay with outside Forager.
    const SHELL_MODEL: crate::hive::RelayModel<'static> = crate::hive::RelayModel {
        model: "claude-opus-5-5",
        effort: "high",
    };

    /// A relay saved in a terminal with a tool Forager cannot lend is not
    /// started. Nor is one whose tool cannot be read.
    #[tokio::test]
    async fn a_saved_relay_starts_only_with_a_known_tool() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        fake.hive_add_relay("test-hive", "scan", "no-such-tool", SHELL_MODEL)
            .unwrap();
        let start = || ServiceCommand::StartNamed { name: "scan".into() };
        let events = sm.handle_command(start()).await.unwrap();
        assert!(has_error(&events, "UNKNOWN_TOOL"), "{events:?}");
        fake.set_fail("joined_hives", HiveError::Other("no answer".into()));
        let events = sm.handle_command(start()).await.unwrap();
        assert!(has_error(&events, "RELAY_START_FAILED"), "{events:?}");
        assert!(sm.named.is_empty());
    }

    /// A named relay ends after the number of tasks saved for the tool it
    /// runs, whichever tool the hive's own relay has.
    #[tokio::test]
    async fn a_named_relay_has_the_task_limit_of_its_own_tool() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.settings.give_consent(1_798_000_000);
        sm.settings.task_limits.insert("pi".into(), 5);
        for (name, tool) in [("scan", "pi"), ("docs", "claude")] {
            fake.hive_add_relay("test-hive", name, tool, SHELL_MODEL).unwrap();
            let start = ServiceCommand::StartNamed { name: name.into() };
            let events = sm.handle_command(start).await.unwrap();
            assert!(!has_error(&events, "CONSENT_NEEDED"), "{events:?}");
        }
        assert_eq!(fake.relay_start_task_limits(), [Some(5), None]);
    }

    /// hivectl requires a model for a named relay: the add passes on the one
    /// the window sent, falls back to the hive's own relay's for a window
    /// that sends none, and is refused when there is neither.
    #[tokio::test]
    async fn a_relay_is_added_with_a_model_and_effort() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let without_model = |name: &str| ServiceCommand::AddRelay {
            name: name.into(),
            role: None,
            model: String::new(),
            effort: String::new(),
            tool: None,
        };

        let events = sm.handle_command(without_model("scan")).await.unwrap();
        assert!(has_error(&events, "MODEL_REQUIRED"), "{events:?}");
        assert!(fake.relay_adds().is_empty());

        let events = sm
            .handle_command(ServiceCommand::AddRelay {
                name: "scan".into(),
                role: None,
                model: "claude-opus-5-5".into(),
                effort: "turbo".into(),
                tool: None,
            })
            .await
            .unwrap();
        assert!(has_error(&events, "INVALID_MODEL"), "{events:?}");
        assert!(fake.relay_adds().is_empty());

        sm.handle_command(add_relay("review", None)).await.unwrap();
        sm.handle_command(set_model("test-hive", "claude-sonnet-5-5", "low"))
            .await
            .unwrap();
        sm.handle_command(without_model("scan")).await.unwrap();
        assert_eq!(
            fake.relay_add_models(),
            [
                ("claude-opus-5-5".to_string(), "high".to_string()),
                ("claude-sonnet-5-5".to_string(), "low".to_string()),
            ]
        );
    }

    /// The state names the role of a saved relay before it is started, and
    /// forgets it with the relay.
    #[tokio::test]
    async fn the_state_carries_the_role_of_a_relay_that_is_not_running() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", Some("reviewer")))
            .await
            .unwrap();
        assert!(sm.state.relays.is_empty());
        assert_eq!(
            sm.state.relay_roles.get("test-hive-review").map(String::as_str),
            Some("reviewer")
        );

        sm.handle_command(ServiceCommand::RemoveRelay {
            name: "test-hive-review".into(),
        })
        .await
        .unwrap();
        assert!(sm.state.relay_roles.is_empty());
    }

    fn start_named(name: &str) -> ServiceCommand {
        ServiceCommand::StartNamed { name: name.into() }
    }

    /// A second relay is saved under its own name, started with its own
    /// role, and listed beside the hive's own — whose row repeats the
    /// single-relay fields a window written before the list reads.
    #[tokio::test]
    async fn a_second_relay_is_added_started_and_listed_beside_the_first() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(fake.is_relay_started());

        let events = sm
            .handle_command(add_relay("test-hive-review", Some("reviewer")))
            .await
            .unwrap();
        assert!(
            !events.iter().any(|e| matches!(e, Event::Error { .. })),
            "{events:?}"
        );
        assert_eq!(
            fake.relay_adds(),
            [("test-hive".to_string(), "test-hive-review".to_string())]
        );
        assert_eq!(sm.settings.relay_role("test-hive-review"), Some("reviewer"));

        named_status(&fake, "test-hive-review", "ready", false);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        assert_eq!(
            fake.relay_starts().last(),
            Some(&("test-hive-review".to_string(), Some("reviewer".to_string())))
        );
        let rows = &sm.state.relays;
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0].name, "test-hive");
        assert_eq!(rows[1].name, "test-hive-review");
        assert_eq!(rows[1].role.as_deref(), Some("reviewer"));
        assert_eq!(rows[1].mode, Mode::Idle);
    }

    /// Both relays are checked on the same poll, each under its own name,
    /// and each row shows what its own relay is doing.
    #[tokio::test]
    async fn both_relays_are_polled_on_the_same_tick() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", Some("reviewer")))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "ready", false);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();

        named_status(&fake, "test-hive-review", "working", true);
        with_task(&fake, "working");
        sm.poll_relay().await;

        let asked = fake.relay_status_names();
        assert!(asked.contains(&"test-hive".to_string()), "{asked:?}");
        assert!(asked.contains(&"test-hive-review".to_string()), "{asked:?}");
        let rows = &sm.state.relays;
        assert_eq!(rows[0].mode, Mode::Working);
        assert_eq!(rows[1].mode, Mode::Working);
        assert!(rows[1].task.is_some(), "the named relay's task is shown");
    }

    /// A machine supervising only a named relay, which is working on a task.
    async fn working_named_machine(fake: Arc<FakeHiveClient>) -> ServiceStateMachine {
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        sm.poll_relay().await;
        assert_eq!(sm.named[0].view.mode, Mode::Working);
        sm
    }

    /// A named relay counts its own unreadable polls, as the hive's own
    /// relay does, and its row recovers on the first good read.
    #[tokio::test]
    async fn a_named_relay_asks_for_attention_after_persistent_read_failures() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_named_machine(fake.clone()).await;
        fake.set_fail(
            "relay_status",
            HiveError::Other("status unavailable".into()),
        );

        for _ in 0..(POLL_FAILURES_BEFORE_ATTENTION - 1) {
            sm.poll_relay().await;
            assert_eq!(sm.named[0].view.mode, Mode::Working);
        }
        sm.poll_relay().await;
        assert_eq!(sm.named[0].view.mode, Mode::NeedsAttention);
        assert_eq!(
            sm.named[0].view.reason,
            Some(Reason::relay_status_unreadable())
        );

        fake.clear_fail("relay_status");
        sm.poll_relay().await;
        assert_eq!(sm.named[0].view.mode, Mode::Working);
        assert_ne!(
            sm.named[0].view.reason,
            Some(Reason::relay_status_unreadable())
        );

        // The count restarted: one failed read is not enough to ask again.
        fake.set_fail(
            "relay_status",
            HiveError::Other("status unavailable".into()),
        );
        sm.poll_relay().await;
        assert_eq!(sm.named[0].view.mode, Mode::Working);
    }

    /// A pause the contributor chose stays on the named relay's row while
    /// its status cannot be read, so Resume is still offered for it.
    #[tokio::test]
    async fn a_paused_named_relay_stays_paused_while_its_status_cannot_be_read() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_named_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::PauseNamed {
            name: "test-hive-review".into(),
        })
        .await
        .unwrap();
        assert_eq!(sm.named[0].view.mode, Mode::Paused);

        fake.set_fail(
            "relay_status",
            HiveError::Other("status unavailable".into()),
        );
        for _ in 0..POLL_FAILURES_BEFORE_ATTENTION {
            sm.poll_relay().await;
        }
        assert_eq!(sm.named[0].view.mode, Mode::Paused);
        assert_eq!(
            sm.named[0].view.reason,
            Some(Reason::relay_status_unreadable())
        );

        fake.clear_fail("relay_status");
        sm.poll_relay().await;
        assert_eq!(sm.named[0].view.mode, Mode::Paused);
        assert_eq!(sm.named[0].view.reason, Some(Reason::paused()));
    }

    /// A crash while polling a named relay keeps it supervised and asks for
    /// attention at once; the next good check recovers the row.
    #[tokio::test]
    async fn a_crashed_poll_re_adopts_a_named_relay() {
        let hive = Arc::new(PanickingPoll {
            inner: FakeHiveClient::new(),
            crash: std::sync::atomic::AtomicBool::new(false),
        });
        let mut sm = ready_machine().with_hive(hive.clone());
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent()).await.unwrap();
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&hive.inner, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        sm.poll_relay().await;
        assert_eq!(sm.named[0].view.mode, Mode::Working);

        hive.crash.store(true, std::sync::atomic::Ordering::Relaxed);
        sm.poll_relay().await;
        assert_eq!(sm.named.len(), 1, "the named relay was orphaned");
        assert_eq!(sm.named[0].view.mode, Mode::NeedsAttention);
        assert_eq!(
            sm.named[0].view.reason,
            Some(Reason::relay_supervision_crashed())
        );

        hive.crash.store(false, std::sync::atomic::Ordering::Relaxed);
        let asked = hive.inner.relay_status_names().len();
        sm.poll_relay().await;
        assert!(hive.inner.relay_status_names().len() > asked);
        assert_eq!(sm.named[0].view.mode, Mode::Working);
        assert_ne!(
            sm.named[0].view.reason,
            Some(Reason::relay_supervision_crashed())
        );
    }

    /// Pause and Resume name the relay they act on: the named relay is
    /// paused and resumed, and the hive's own relay is left alone.
    #[tokio::test]
    async fn pause_and_resume_name_the_relay_they_act_on() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        with_task(&fake, "working");
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Working);

        sm.handle_command(ServiceCommand::PauseNamed {
            name: "test-hive-review".into(),
        })
        .await
        .unwrap();
        assert!(fake.is_relay_paused());
        let row = sm.state.relays.iter().find(|r| r.name == "test-hive-review").unwrap();
        assert_eq!(row.mode, Mode::Paused);
        // The hive's own relay is not paused with it.
        assert_eq!(sm.state.mode, Mode::Working);

        sm.handle_command(ServiceCommand::ResumeNamed {
            name: "test-hive-review".into(),
        })
        .await
        .unwrap();
        assert!(!fake.is_relay_paused());
        let row = sm.state.relays.iter().find(|r| r.name == "test-hive-review").unwrap();
        assert_eq!(row.mode, Mode::Working);
    }

    /// A quit that finishes first drains the named relay too, and the poll
    /// stops it once its task is done; its row goes with it.
    #[tokio::test]
    async fn a_finish_first_quit_drains_a_named_relay_and_the_poll_stops_it() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();

        sm.handle_command(ServiceCommand::QuitNamed {
            name: "test-hive-review".into(),
            finish_first: true,
        })
        .await
        .unwrap();
        let row = sm.state.relays.iter().find(|r| r.name == "test-hive-review").unwrap();
        assert_eq!(row.mode, Mode::Draining);
        // The task still runs: the relay is kept supervised until it is done.
        assert!(sm.named.iter().any(|entry| entry.name == "test-hive-review"));

        // Once the task is done, the poll stops the relay and its row goes.
        named_status(&fake, "test-hive-review", "draining", false);
        sm.poll_relay().await;
        assert!(sm.state.relays.iter().all(|r| r.name != "test-hive-review"));
    }

    /// Turning "no new tasks" off on a named relay restores what the drain
    /// replaced — and without a drain of its own to undo it does nothing,
    /// as the hive's own relay's arm does: it must not undo the hold a
    /// quit that finishes first put on.
    #[tokio::test]
    async fn allow_new_tasks_on_a_named_relay_restores_and_leaves_a_quit_alone() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        fn row(sm: &ServiceStateMachine) -> &RelaySummary {
            sm.state
                .relays
                .iter()
                .find(|r| r.name == "test-hive-review")
                .unwrap()
        }

        // A contributor's drain and its release: the row goes back to
        // working and the relay takes work again. The fake answers a
        // drain or a release for any relay name through the one status it
        // keeps, so that reading says whether the named relay was held
        // and released.
        sm.handle_command(ServiceCommand::SetNoNewTasksNamed {
            name: "test-hive-review".into(),
            enabled: true,
        })
        .await
        .unwrap();
        assert_eq!(row(&sm).mode, Mode::Draining);
        assert_eq!(fake.get_relay_status().status, "draining");
        sm.handle_command(ServiceCommand::SetNoNewTasksNamed {
            name: "test-hive-review".into(),
            enabled: false,
        })
        .await
        .unwrap();
        assert_eq!(row(&sm).mode, Mode::Working);
        assert_eq!(fake.get_relay_status().status, "working");

        // A quit that finishes first drains again. Turning "no new tasks"
        // off now has no drain of its own to undo, so the quit's hold
        // stays: the relay is still drained, and the poll stops it once
        // its task is done.
        sm.handle_command(ServiceCommand::QuitNamed {
            name: "test-hive-review".into(),
            finish_first: true,
        })
        .await
        .unwrap();
        assert_eq!(row(&sm).mode, Mode::Draining);
        assert_eq!(fake.get_relay_status().status, "draining");
        sm.handle_command(ServiceCommand::SetNoNewTasksNamed {
            name: "test-hive-review".into(),
            enabled: false,
        })
        .await
        .unwrap();
        assert_eq!(row(&sm).mode, Mode::Draining);
        // The quit's drain is still in place: the relay was not released.
        assert_eq!(fake.get_relay_status().status, "draining");
        assert!(
            sm.named
                .iter()
                .any(|entry| entry.name == "test-hive-review" && entry.quitting)
        );
    }

    /// A Resume that reaches the own relay's start while a named relay's
    /// start is in flight outside the lock is refused: it would take over
    /// the in-flight start's marker and mix the two relays up.
    #[tokio::test]
    async fn the_own_relay_does_not_start_while_a_named_start_is_in_flight() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.starting = Some(StartKind::Named);
        let StartPlan::Done(events) = sm.begin_start().await else {
            panic!("the own relay's start went ahead beside a named one");
        };
        assert!(has_error(&events, "START_IN_PROGRESS"), "{events:?}");
        assert!(!fake.is_relay_started());
        assert_eq!(sm.starting, Some(StartKind::Named));
    }

    /// The hive's own profile is refused as a named start whatever its
    /// case, so the own relay is not supervised a second time.
    #[tokio::test]
    async fn starting_the_hives_own_profile_by_name_is_refused_in_any_case() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        for name in ["test-hive", "TEST-HIVE"] {
            let events = sm.handle_command(start_named(name)).await.unwrap();
            assert!(has_error(&events, "RELAY_EXISTS"), "{name}: {events:?}");
        }
        assert!(sm.named.is_empty());
        assert!(!fake.is_relay_started());
    }

    /// Starting a named relay Forager already supervises takes it out of a
    /// pause instead of starting it again.
    #[tokio::test]
    async fn starting_a_supervised_named_relay_again_takes_it_out_of_a_pause() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        sm.handle_command(ServiceCommand::PauseNamed {
            name: "test-hive-review".into(),
        })
        .await
        .unwrap();
        assert!(sm.named.iter().any(|e| e.view.mode == Mode::Paused));

        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        assert_eq!(sm.named.len(), 1);
        assert_eq!(sm.named[0].view.mode, Mode::Working);
        assert!(sm.named[0].paused_at.is_none());
    }

    /// A named pause handed back without the relay stopping shows Idle, as
    /// the hive's own relay does for the same outcome.
    #[tokio::test]
    async fn a_named_hand_back_that_leaves_the_relay_running_shows_idle() {
        let fake = Arc::new(FakeHiveClient::new());
        let (clock, now) = manual_clock();
        let mut sm = consenting_machine(fake.clone()).await.with_clock(clock);
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        sm.handle_command(ServiceCommand::PauseNamed {
            name: "test-hive-review".into(),
        })
        .await
        .unwrap();
        fake.set_fail("relay_stop", HiveError::Other("cannot stop".into()));

        advance(&now, 26);
        let events = sm.poll_relay().await;
        assert_eq!(hand_back_notices(&events).len(), 1, "{events:?}");
        let entry = &sm.named[0];
        assert_eq!(entry.view.mode, Mode::Idle);
        assert_eq!(entry.view.reason, Some(Reason::handed_back()));
        assert!(entry.view.task.is_none());
        assert!(entry.paused_at.is_none());
    }

    /// Quitting the service stops the named relays too, so none is left
    /// running unsupervised.
    #[tokio::test]
    async fn quitting_stops_the_named_relays_too() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "ready", false);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(sm.state.relays.len(), 2);

        sm.handle_command(ServiceCommand::Quit { finish_first: false })
            .await
            .unwrap();
        assert_eq!(sm.state.mode, Mode::Idle);
        // The hive's own relay's row stays, shown as stopped; the named
        // relay's row is gone.
        assert_eq!(sm.state.relays.len(), 1, "{:?}", sm.state.relays);
        assert_eq!(sm.state.relays[0].name, "test-hive");
        assert_eq!(sm.state.relays[0].relay.as_ref().unwrap().status, RelayStatus::Stopped);
    }

    /// Removing a named relay stops it first and takes its role setting
    /// with it.
    #[tokio::test]
    async fn removing_a_named_relay_stops_it_and_takes_its_role_with_it() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", Some("reviewer")))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "ready", false);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();

        sm.handle_command(ServiceCommand::RemoveRelay {
            name: "test-hive-review".into(),
        })
        .await
        .unwrap();
        assert_eq!(fake.relay_removes(), ["test-hive-review".to_string()]);
        assert_eq!(sm.settings.relay_role("test-hive-review"), None);
        assert!(sm.state.relays.iter().all(|r| r.name != "test-hive-review"));
    }

    /// A relay saved with capitals in a shell is removed under the name
    /// hivectl has, and its role, kept under the lowercase name, goes too.
    #[tokio::test]
    async fn removing_a_relay_saved_with_capitals_takes_its_role_with_it() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        fake.hive_add_relay("test-hive", "Test-Hive-Scan", "claude", SHELL_MODEL)
            .unwrap();
        sm.settings
            .set_relay_role("test-hive-scan", Some("scanner".into()));

        sm.handle_command(ServiceCommand::RemoveRelay {
            name: "Test-Hive-Scan".into(),
        })
        .await
        .unwrap();
        assert_eq!(fake.relay_removes(), ["Test-Hive-Scan".to_string()]);
        assert_eq!(sm.settings.relay_role("test-hive-scan"), None);
        assert!(sm.state.relay_roles.is_empty());
    }

    /// A named relay with a task in flight holds a hive switch back, as the
    /// hive's own relay does.
    #[tokio::test]
    async fn switching_hives_is_refused_while_a_named_relay_works() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();

        // The hive's own relay is idle: only the named relay works.
        assert_eq!(sm.state.mode, Mode::Idle);
        let events = sm.handle_command(join("other-hive")).await.unwrap();
        assert!(has_error(&events, "SWITCH_WHILE_WORKING"), "{events:?}");
        assert_eq!(
            sm.state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("test-hive")
        );
    }

    /// Joining a hive named like a supervised named relay is refused:
    /// hivectl would command the new hive's profile instead of the relay,
    /// so the relay would be left running unsupervised.
    #[tokio::test]
    async fn joining_a_hive_named_like_a_supervised_relay_is_refused() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("beta", None)).await.unwrap();
        named_status(&fake, "beta", "ready", false);
        sm.handle_command(start_named("beta")).await.unwrap();
        assert!(sm.state.relays.iter().any(|r| r.name == "beta"));

        for name in ["beta", "Beta", " beta "] {
            let events = sm.handle_command(join(name)).await.unwrap();
            assert!(has_error(&events, "RELAY_EXISTS"), "{name}: {events:?}");
            assert_eq!(
                sm.state.hive.as_ref().map(|h| h.hive_name.as_str()),
                Some("test-hive")
            );
        }
        // The relay was never stopped under the colliding name.
        assert!(sm.state.relays.iter().any(|r| r.name == "beta"));

        // Once it is removed, the hive can be joined.
        sm.handle_command(ServiceCommand::RemoveRelay {
            name: "beta".into(),
        })
        .await
        .unwrap();
        let events = sm.handle_command(join("beta")).await.unwrap();
        assert!(!has_error(&events, "RELAY_EXISTS"), "{events:?}");
    }

    /// Adding a relay needs a joined hive, a plain name, and a name that is
    /// neither the hive's own relay's nor a joined hive's profile's.
    #[tokio::test]
    async fn adding_a_relay_needs_a_hive_and_a_name_of_its_own() {
        let mut sm = ready_machine_with_hive();
        let events = sm
            .handle_command(add_relay("review", None))
            .await
            .unwrap();
        assert!(
            matches!(&events[..], [Event::Error { code, .. }] if code == "NO_HIVE"),
            "{events:?}"
        );

        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let events = sm
            .handle_command(add_relay("test-hive", None))
            .await
            .unwrap();
        assert!(
            matches!(&events[..], [Event::Error { code, .. }] if code == "RELAY_EXISTS"),
            "{events:?}"
        );
        let events = sm
            .handle_command(add_relay("review; rm -rf", None))
            .await
            .unwrap();
        assert!(
            matches!(&events[..], [Event::Error { code, .. }] if code == "INVALID_RELAY_NAME"),
            "{events:?}"
        );
        let events = sm
            .handle_command(add_relay("Kuckle-Claude-Sonnet-5.6-High", None))
            .await
            .unwrap();
        match &events[..] {
            [Event::Error { code, text }] => {
                assert_eq!(code, "INVALID_RELAY_NAME");
                assert!(text.starts_with("A relay name can have only"), "{text}");
                assert!(text.contains("\".\"") && !text.contains("role"), "{text}");
            }
            other => panic!("{other:?}"),
        }
        let events = sm
            .handle_command(add_relay("-scan", None))
            .await
            .unwrap();
        assert!(
            matches!(&events[..], [Event::Error { code, .. }] if code == "INVALID_RELAY_NAME"),
            "{events:?}"
        );
        // A name another joined hive uses as its profile is refused:
        // hivectl resolves the profiles before relay names, so the relay
        // would be commanded as that hive.
        fake.add_joined_externally("other-hive", "https://other.example");
        let events = sm
            .handle_command(add_relay("other-hive", None))
            .await
            .unwrap();
        assert!(
            matches!(&events[..], [Event::Error { code, .. }] if code == "RELAY_EXISTS"),
            "{events:?}"
        );
        let events = sm
            .handle_command(add_relay("Other-Hive", None))
            .await
            .unwrap();
        assert!(has_error(&events, "RELAY_EXISTS"), "{events:?}");
        assert!(fake.relay_adds().is_empty());
    }

    /// A relay is not saved when the joined hives cannot be read to check
    /// the name against their profiles: the check fails closed.
    #[tokio::test]
    async fn adding_a_relay_fails_closed_when_the_hives_cannot_be_listed() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        fake.set_fail("joined_hives", HiveError::Other("hives list failed".into()));
        let events = sm
            .handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        assert!(has_error(&events, "ADD_RELAY_FAILED"), "{events:?}");
        assert!(fake.relay_adds().is_empty());
    }

    /// A relay named like another hive's profile is not removed through
    /// Forager, even when saved for the joined hive: hivectl resolves the
    /// profiles first, so the removal would delete that hive's profile
    /// and registration token instead of the relay.
    #[tokio::test]
    async fn removing_a_relay_named_like_a_hive_profile_is_refused() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        // Saved for the joined hive the way the shell workaround does;
        // Forager's own add refuses the name.
        fake.hive_add_relay("test-hive", "other-hive", "claude", SHELL_MODEL).unwrap();
        fake.add_joined_externally("other-hive", "https://other.example");

        let events = sm
            .handle_command(ServiceCommand::RemoveRelay {
                name: "other-hive".into(),
            })
            .await
            .unwrap();
        assert!(has_error(&events, "NO_RELAY"), "{events:?}");
        assert!(fake.relay_removes().is_empty());
        assert!(
            fake.joined_hives()
                .unwrap()
                .iter()
                .any(|j| j.relays.iter().any(|r| r == "other-hive")),
            "the relay is still saved"
        );
    }

    #[tokio::test]
    async fn an_idle_relay_paused_for_a_long_time_is_not_handed_back_or_stopped() {
        let fake = Arc::new(FakeHiveClient::new());
        let (clock, now) = manual_clock();
        let mut sm = consenting_machine(fake.clone()).await.with_clock(clock);
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Idle);
        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert!(
            fake.is_relay_paused(),
            "Pause was ignored: there is no paused idle relay to check"
        );

        // Past the 25 minutes after which a paused task is handed back:
        // this relay holds no task, so there is nothing to hand back.
        advance(&now, 26);
        let events = sm.poll_relay().await;
        assert!(
            hand_back_notices(&events).is_empty(),
            "a hand-back was announced for a relay that held no task"
        );
        assert_eq!(
            fake.get_relay_status().status,
            "paused",
            "the paused idle relay was stopped"
        );
        assert_eq!(sm.state.mode, Mode::Paused);

        // Resume still works afterwards.
        sm.handle_command(ServiceCommand::Resume).await.unwrap();
        assert!(!fake.is_relay_paused());
    }

    /// A change of the share of the quota kept for the contributor, as the
    /// window sends it.
    fn set_reserve(percent: u8) -> ServiceCommand {
        ServiceCommand::UpdateSettings {
            quota_reserve_percent: Some(percent),
            start_at_login: None,
            skin: None,
        }
    }

    /// The reserve in the state as the window reads it, from the JSON.
    fn sent_reserve(state: &ForagerState) -> serde_json::Value {
        serde_json::to_value(state).unwrap()["quota_reserve_percent"].clone()
    }

    /// The window shows the reserve before anything is started, so the state
    /// carries the saved one while there is no relay and no quota reading.
    #[tokio::test]
    async fn the_reserve_is_in_the_state_while_no_relay_runs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let (tx, _rx) = broadcast::channel(16);
        let mut sm = ServiceStateMachine::new(AuthToken::new(), tx).with_settings_file(path.clone());
        assert!(sm.state.relay.is_none() && sm.state.quota.is_none());
        assert_eq!(sent_reserve(&sm.state), 20, "the reserve nobody has changed yet");

        let events = sm.handle_command(set_reserve(0)).await.unwrap();
        assert!(
            matches!(&events[..], [Event::State(sent)] if sent_reserve(sent) == 0),
            "{events:?}"
        );

        // A restarted service sends the saved one.
        let (tx, _rx) = broadcast::channel(16);
        let restarted = ServiceStateMachine::new(AuthToken::new(), tx).with_settings_file(path);
        assert_eq!(sent_reserve(&restarted.state), 0);
    }

    /// The window goes back to the saved reserve when a save fails, so the
    /// service must not go on with the one it could not save.
    #[tokio::test]
    async fn a_reserve_that_cannot_be_saved_is_not_applied() {
        let dir = tempfile::tempdir().unwrap();
        let mut sm = consenting_machine(Arc::new(FakeHiveClient::new()))
            .await
            .with_settings_file(dir.path().join("settings.json"));
        sm.handle_command(consent()).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(sm.relay.as_ref().map(Relay::reserve_percent), Some(20));

        // A directory stands where the temporary file goes.
        std::fs::create_dir(dir.path().join("settings.json.tmp")).unwrap();
        assert!(sm.handle_command(set_reserve(60)).await.is_err());
        assert_eq!(sm.relay.as_ref().map(Relay::reserve_percent), Some(20));
        assert_eq!(sm.settings.quota_reserve_percent, 20);
        assert_eq!(sent_reserve(&sm.state), 20);
    }

    /// A named relay's first quota reading may come late too.
    #[tokio::test]
    async fn a_named_relay_waits_for_its_first_quota_reading() {
        let fake = Arc::new(FakeHiveClient::new());
        fake.set_late_reading(
            std::time::Duration::from_secs(2),
            crate::hive::RelayQuota {
                source: "automatic".into(),
                left_percent: Some(80),
                reserve_percent: Some(20),
                ..Default::default()
            },
        );
        let mut sm = consenting_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None)).await.unwrap();

        let events = sm.handle_command(start_named("test-hive-review")).await.unwrap();
        assert!(
            !has_error(&events, "QUOTA_UNMEASURABLE"),
            "the named relay was stopped before its first quota reading"
        );
        assert_eq!(sm.named.len(), 1);
        assert_eq!(
            sm.named[0].view.quota.as_ref().map(|quota| quota.percent_remaining),
            Some(80)
        );
        assert_eq!(fake.open_waits(), 0, "the relay could take a task while Forager waited");
    }

    /// "No new tasks" and a quit that finishes first both show Draining with
    /// the same reason. The state, and the line on the tray icon, tell them
    /// apart, also while the relay's status cannot be read.
    #[tokio::test]
    async fn a_quit_that_waits_for_its_task_differs_from_no_new_tasks() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true })
            .await
            .unwrap();
        assert_eq!(sm.state.after_task, None);
        assert_eq!(
            crate::status::surface(&sm.state).summary,
            "Forager: Finishing the current task: hivecommons/forager #70"
        );

        sm.handle_command(ServiceCommand::Quit { finish_first: true })
            .await
            .unwrap();
        assert_eq!(sm.state.after_task, Some(AfterTask::Stop));
        assert_eq!(
            crate::status::surface(&sm.state).summary,
            "Forager: Finishing the current task: hivecommons/forager #70 (stopping when the task is done)"
        );

        // Four polls that cannot read the status change the reason only.
        fake.set_fail("relay_status", HiveError::Other("no answer".into()));
        for _ in 0..POLL_FAILURES_BEFORE_ATTENTION {
            sm.poll_relay().await;
        }
        assert_eq!(sm.state.reason, Some(Reason::relay_status_unreadable()));
        assert_eq!(sm.state.after_task, Some(AfterTask::Stop));
        fake.clear_fail("relay_status");

        // The task ends: the relay stops and nothing waits any more.
        with_task(&fake, "draining");
        let mut done = fake.get_relay_status();
        done.current_task = None;
        fake.set_relay_status(done);
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::Idle);
        assert_eq!(sm.state.after_task, None);
    }

    /// Taking back a quit that waits lets every relay it drained take tasks
    /// again, and the task's end then stops nothing.
    #[tokio::test]
    async fn keep_contributing_takes_back_a_quit_that_waits() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review"))
            .await
            .unwrap();
        sm.handle_command(ServiceCommand::Quit { finish_first: true })
            .await
            .unwrap();
        let modes = |sm: &ServiceStateMachine| -> Vec<Mode> {
            sm.state.relays.iter().map(|row| row.mode).collect()
        };
        assert_eq!(modes(&sm), [Mode::Draining, Mode::Draining]);

        sm.handle_command(ServiceCommand::KeepContributing)
            .await
            .unwrap();
        assert_eq!(modes(&sm), [Mode::Working, Mode::Working]);
        assert_eq!(sm.state.after_task, None);
        assert_eq!(sm.state.reason, None);
        assert_eq!(fake.get_relay_status().status, "working");

        named_status(&fake, "test-hive-review", "ready", false);
        let mut done = fake.get_relay_status();
        done.status = "ready".into();
        done.current_task = None;
        fake.set_relay_status(done);
        sm.poll_relay().await;
        assert_eq!(modes(&sm), [Mode::Idle, Mode::Idle]);
        assert_eq!(fake.get_relay_status().status, "ready");
    }

    /// A relay that cannot take work again is still drained, so its quit
    /// keeps waiting, and the contributor is told.
    #[tokio::test]
    async fn keep_contributing_that_fails_keeps_the_quit_waiting() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Quit { finish_first: true })
            .await
            .unwrap();
        fake.set_fail("relay_resume", HiveError::Other("hivectl refused".into()));

        let events = sm
            .handle_command(ServiceCommand::KeepContributing)
            .await
            .unwrap();
        assert!(has_error(&events, "RELAY_RESUME_FAILED"), "{events:?}");
        assert_eq!(sm.state.mode, Mode::Draining);
        assert_eq!(sm.state.after_task, Some(AfterTask::Stop));
    }

    /// A poll has the hive's own relay out of the machine while its status
    /// is read. Taking a quit back then must not pretend to release that
    /// relay: the quit stands — with its drain — until the poll is done,
    /// and the take-back works once the relay is back.
    #[tokio::test]
    async fn keep_contributing_waits_for_a_poll_that_holds_the_relay() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Quit { finish_first: true })
            .await
            .unwrap();
        assert_eq!(sm.state.after_task, Some(AfterTask::Stop));

        let plan = sm.begin_poll().expect("the relay is out for the poll");
        let events = sm
            .handle_command(ServiceCommand::KeepContributing)
            .await
            .unwrap();
        assert!(has_error(&events, "POLL_IN_PROGRESS"), "{events:?}");
        // The quit stands: the state still says the relay stops when its
        // task is done, and the drain the quit put on it is untouched.
        assert_eq!(sm.state.after_task, Some(AfterTask::Stop));
        assert_eq!(sm.state.mode, Mode::Draining);
        assert_eq!(fake.get_relay_status().status, "draining");

        sm.finish_poll(plan.run().await).await;
        assert_eq!(sm.state.after_task, Some(AfterTask::Stop));
        assert_eq!(fake.get_relay_status().status, "draining");

        sm.handle_command(ServiceCommand::KeepContributing)
            .await
            .unwrap();
        assert_eq!(sm.state.after_task, None);
        assert_eq!(sm.state.mode, Mode::Working);
        assert_eq!(fake.get_relay_status().status, "working");
    }

    /// One relay's refusal must not hide the stop the other relays still
    /// wait on: the state keeps saying Forager stops, so the take-back can
    /// be tried again, and it finishes once hivectl lets it.
    #[tokio::test]
    async fn keep_contributing_that_one_relay_refuses_keeps_the_stop_in_sight() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review"))
            .await
            .unwrap();
        sm.handle_command(ServiceCommand::Quit { finish_first: true })
            .await
            .unwrap();
        let modes = |sm: &ServiceStateMachine| -> Vec<Mode> {
            sm.state.relays.iter().map(|row| row.mode).collect()
        };
        assert_eq!(modes(&sm), [Mode::Draining, Mode::Draining]);

        // The hive's own relay takes work again; the named relay cannot.
        fake.set_fail_relay(
            "relay_resume",
            "test-hive-review",
            HiveError::Other("hivectl refused".into()),
        );
        let events = sm
            .handle_command(ServiceCommand::KeepContributing)
            .await
            .unwrap();
        assert!(has_error(&events, "RELAY_RESUME_FAILED"), "{events:?}");
        assert_eq!(modes(&sm), [Mode::Working, Mode::Draining]);
        assert_eq!(sm.state.after_task, Some(AfterTask::Stop));

        fake.clear_fail_relay("relay_resume", "test-hive-review");
        sm.handle_command(ServiceCommand::KeepContributing)
            .await
            .unwrap();
        assert_eq!(modes(&sm), [Mode::Working, Mode::Working]);
        assert_eq!(sm.state.after_task, None);
    }

    /// Quit Forager with "finish first": the service may end only once every
    /// relay's task is done and the relay stopped.
    #[tokio::test]
    async fn quitting_forager_after_the_tasks_waits_for_every_relay() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();

        sm.handle_command(ServiceCommand::Exit {
            finish_first: true,
            anyway: false,
        })
        .await
        .unwrap();
        assert_eq!(sm.state.after_task, Some(AfterTask::Quit));
        assert_eq!(
            crate::status::surface(&sm.state).summary,
            "Forager: Finishing the current task: hivecommons/forager #70 (quitting when the task is done)"
        );
        assert!(!sm.leaving());

        // The hive's own relay is done first; the named one still works.
        let mut done = fake.get_relay_status();
        done.current_task = None;
        fake.set_relay_status(done);
        sm.poll_relay().await;
        assert_eq!(sm.state.after_task, Some(AfterTask::Quit));
        assert!(!sm.leaving());

        named_status(&fake, "test-hive-review", "draining", false);
        sm.poll_relay().await;
        assert!(sm.leaving());
        assert_eq!(sm.state.after_task, None);

        // Nothing may start a relay the service would not outlive.
        let events = sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(has_error(&events, "QUITTING"), "{events:?}");
    }

    /// The task is done but its relay does not stop: the service stays, says
    /// so, and asks again at the next poll.
    #[tokio::test]
    async fn quitting_forager_tries_a_relay_that_did_not_stop_again() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Exit {
            finish_first: true,
            anyway: false,
        })
        .await
        .unwrap();
        fake.set_fail("relay_stop", HiveError::Other("hivectl refused".into()));
        let mut done = fake.get_relay_status();
        done.current_task = None;
        fake.set_relay_status(done);
        for _ in 0..2 {
            sm.poll_relay().await;
            assert!(!sm.leaving());
            assert_eq!(sm.state.mode, Mode::NeedsAttention);
            assert_eq!(
                crate::status::surface(&sm.state).summary,
                "Forager: Needs attention (cannot quit: a relay did not stop)"
            );
        }

        fake.clear_fail("relay_stop");
        sm.poll_relay().await;
        assert!(sm.leaving());
        assert_eq!(fake.get_relay_status().status, "stopped");
    }

    /// Keep contributing, and Start, take back a quit of Forager that waits.
    #[tokio::test]
    async fn quitting_forager_after_the_task_can_be_taken_back() {
        for back in [ServiceCommand::KeepContributing, ServiceCommand::Start] {
            let fake = Arc::new(FakeHiveClient::new());
            let mut sm = working_machine(fake.clone()).await;
            sm.handle_command(ServiceCommand::Exit {
                finish_first: true,
                anyway: false,
            })
            .await
            .unwrap();
            assert_eq!(sm.state.after_task, Some(AfterTask::Quit));

            sm.handle_command(back.clone()).await.unwrap();
            assert_eq!(sm.state.after_task, None, "{back:?}");
            assert_eq!(sm.state.mode, Mode::Working, "{back:?}");
            let mut done = fake.get_relay_status();
            done.status = "ready".into();
            done.current_task = None;
            fake.set_relay_status(done);
            sm.poll_relay().await;
            assert!(!sm.leaving(), "{back:?}");
            assert_eq!(fake.get_relay_status().status, "ready", "{back:?}");
        }
    }

    /// Forager can be quit before the service has looked for a relay that an
    /// earlier service lost. The one it then finds is stopped: the service
    /// that would watch it is ending.
    #[tokio::test]
    async fn quitting_forager_before_a_lost_relay_is_found_stops_it() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        orphaned_relay(&fake);
        sm.handle_command(ServiceCommand::Exit {
            finish_first: false,
            anyway: false,
        })
        .await
        .unwrap();
        assert!(sm.leaving());

        adopt_at_startup(&mut sm).await;
        assert_eq!(fake.get_relay_status().status, "stopped");
        assert!(sm.relay.is_none());
    }

    /// A relay start runs outside the state lock, so a quit of Forager must
    /// wait for it: the service would end under a relay about to run.
    #[tokio::test]
    async fn quitting_forager_during_a_relay_start_is_refused() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = consenting_machine(fake.clone()).await;
        let plan = sm.begin_start().await;
        for anyway in [false, true] {
            let events = sm
                .handle_command(ServiceCommand::Exit {
                    finish_first: false,
                    anyway,
                })
                .await
                .unwrap();
            assert!(has_error(&events, "START_IN_PROGRESS"), "{events:?}");
            assert!(!sm.leaving());
        }
        finish_planned_start(&mut sm, plan).await;
        assert!(sm.relay.is_some());
    }

    /// Keep contributing that only some relays take back ends the quit of
    /// Forager: the relay that works again must not be stopped by the next
    /// poll. The one still drained keeps its own stop, in sight.
    #[tokio::test]
    async fn a_relay_taken_back_from_a_quit_of_forager_is_not_stopped_later() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        sm.handle_command(ServiceCommand::Exit {
            finish_first: true,
            anyway: false,
        })
        .await
        .unwrap();
        assert_eq!(sm.state.after_task, Some(AfterTask::Quit));

        // The hive's own relay takes work again; the named relay cannot.
        fake.set_fail_relay(
            "relay_resume",
            "test-hive-review",
            HiveError::Other("hivectl refused".into()),
        );
        let events = sm
            .handle_command(ServiceCommand::KeepContributing)
            .await
            .unwrap();
        assert!(has_error(&events, "RELAY_RESUME_FAILED"), "{events:?}");
        assert_eq!(sm.state.after_task, Some(AfterTask::Stop));

        // Its task ends while the named relay still finishes its own.
        let mut done = fake.get_relay_status();
        done.status = "ready".into();
        done.current_task = None;
        fake.set_relay_status(done);
        for _ in 0..2 {
            sm.poll_relay().await;
            assert!(!sm.leaving());
            assert!(sm.relay.is_some());
            assert_eq!(fake.get_relay_status().status, "ready");
            assert_eq!(sm.state.after_task, Some(AfterTask::Stop));
        }
    }

    /// The last task a quit waits for can also end by a command, such as
    /// Stop on the page of named relays. No poll follows it: there is no
    /// relay left to read.
    #[tokio::test]
    async fn quitting_forager_ends_when_the_last_relay_is_stopped_by_hand() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(add_relay("test-hive-review", None))
            .await
            .unwrap();
        named_status(&fake, "test-hive-review", "working", true);
        sm.handle_command(start_named("test-hive-review")).await.unwrap();
        sm.handle_command(ServiceCommand::Exit {
            finish_first: true,
            anyway: false,
        })
        .await
        .unwrap();
        let mut done = fake.get_relay_status();
        done.current_task = None;
        fake.set_relay_status(done);
        sm.poll_relay().await;
        assert!(sm.relay.is_none());
        assert!(!sm.leaving());

        sm.handle_command(ServiceCommand::QuitNamed {
            name: "test-hive-review".into(),
            finish_first: false,
        })
        .await
        .unwrap();
        assert!(sm.named.is_empty());
        for _ in 0..2 {
            sm.poll_relay().await;
        }
        assert!(sm.leaving(), "Forager is still running although no relay is left");
    }

    /// Only lending that was interrupted asks to be resumed. A contributor
    /// who agreed and never started, or who stopped, is not contributing.
    #[tokio::test]
    async fn a_restart_asks_to_resume_only_lending_that_was_interrupted() {
        let quit = |finish_first| ServiceCommand::Quit { finish_first };
        let exit = ServiceCommand::Exit {
            finish_first: false,
            anyway: false,
        };
        let start = ServiceCommand::Start;
        let interrupted = Some(Reason::lending_paused_after_restart());
        for (what, commands, reason) in [
            ("never started", vec![], None),
            ("died while lending", vec![start.clone()], interrupted.clone()),
            (
                "ended by a logout",
                vec![start.clone(), ServiceCommand::StopForShutdown],
                interrupted.clone(),
            ),
            ("stopped", vec![start.clone(), quit(false)], None),
            (
                "stopped after the task, and a logout before that",
                vec![start.clone(), quit(true), ServiceCommand::StopForShutdown],
                None,
            ),
            ("quit", vec![start.clone(), exit], None),
            (
                "started again",
                vec![start.clone(), quit(false), start],
                interrupted,
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            let fake = Arc::new(FakeHiveClient::new());
            let mut sm = ready_machine()
                .with_hive(fake.clone())
                .with_settings_file(path.clone());
            sm.handle_command(join("test-hive")).await.unwrap();
            sm.handle_command(consent()).await.unwrap();
            for command in commands {
                sm.handle_command(command).await.unwrap();
            }

            let mut restarted = ready_machine()
                .with_hive(fake.clone())
                .with_settings_file(path);
            restarted.finish_restore(restore_from(&fake)).await;
            assert_eq!(restarted.state.reason, reason, "{what}");
            let mode = match reason {
                Some(_) => Mode::NeedsAttention,
                None => Mode::Idle,
            };
            assert_eq!(restarted.state.mode, mode, "{what}");
        }
    }

    /// A stop that waits for its task counts once the relay is stopped, and
    /// so does a stop after the relay ended by itself.
    #[tokio::test]
    async fn a_stop_that_comes_later_is_not_taken_for_an_interruption() {
        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = working_machine(fake.clone()).await;
        sm.handle_command(ServiceCommand::Quit { finish_first: true })
            .await
            .unwrap();
        assert_eq!(sm.settings.lending_for.as_deref(), Some("test-hive"));
        let mut done = fake.get_relay_status();
        done.current_task = None;
        fake.set_relay_status(done);
        sm.poll_relay().await;
        assert_eq!(sm.settings.lending_for, None);

        sm.handle_command(ServiceCommand::Start).await.unwrap();
        let mut ended = fake.get_relay_status();
        ended.status = "stopped".into();
        fake.set_relay_status(ended);
        sm.poll_relay().await;
        assert_eq!(sm.state.mode, Mode::NeedsAttention);
        assert_eq!(sm.settings.lending_for.as_deref(), Some("test-hive"));
        sm.handle_command(ServiceCommand::Quit { finish_first: false })
            .await
            .unwrap();
        assert_eq!(sm.settings.lending_for, None);
    }
}
