//! Service state machine - manages Forager state and handles commands.

use crate::{
    protocol::{Command, Event, PROTOCOL_VERSION, EventExt},
    reason::{Reason, LoginType},
    state::{Capabilities, CheckResult, ForagerState, HiveRef, Mode, QuotaView, RelayStatus, RelayView, SetupChecks, TaskView},
};
use crate::hive::{Hive, HiveError};
use crate::join::{self, DEFAULT_TOOL};
use crate::service::notify::LoginExpiryNotifier;
use crate::service::relay::{Observation, Poll, Relay};
use crate::settings::Settings;
use crate::service::ServiceCommand;
use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::{debug, warn};

/// What Start must still do once its checks have run.
pub enum StartPlan {
    /// Nothing: a check refused the Start, or there is no relay to start.
    /// The command's events are returned with the plan.
    Done(Vec<Event>),
    /// hivectl must start the relay for this profile and reserve; the
    /// outcome is recorded with
    /// [`ServiceStateMachine::finish_start`]. This part runs outside the
    /// state lock: it launches a container and reads the relay's first
    /// status, which outlasts a window's ordinary wait.
    Relay {
        client: Arc<dyn Hive>,
        profile: String,
        reserve: u8,
    },
}

/// Service state machine.
pub struct ServiceStateMachine {
    state: ForagerState,
    /// Mode and reason from before "no new tasks" started a drain, restored
    /// when it is turned off. `None` when the drain did not come from it.
    before_no_new_tasks: Option<(Mode, Option<Reason>)>,
    shutdown_tx: tokio::sync::broadcast::Sender<()>,
    /// Events produced by the command being handled. `handle_command` hands
    /// them to the caller, which separates replies from observer updates.
    outbox: Vec<Event>,
    /// The way to hivectl. Without one, joining is recorded only here.
    hive_client: Option<Arc<dyn Hive>>,
    /// Forager's own settings, where consent is recorded.
    settings: Settings,
    /// Where `settings` is saved. Without one, settings live in memory only.
    settings_file: Option<PathBuf>,
    /// The relay Forager started through hivectl and supervises.
    relay: Option<Relay>,
    /// Announces an expired login once.
    login_notifier: LoginExpiryNotifier,
}

impl ServiceStateMachine {
    pub fn new(
        _auth_token: crate::protocol::AuthToken,
        shutdown_tx: tokio::sync::broadcast::Sender<()>,
    ) -> Self {
        Self {
            state: Self::initial_state(),
            before_no_new_tasks: None,
            shutdown_tx,
            outbox: Vec::new(),
            hive_client: None,
            settings: Settings::new(),
            settings_file: None,
            relay: None,
            login_notifier: LoginExpiryNotifier::default(),
        }
    }

    /// Join hives through `client`, so they are hivectl's profiles.
    pub fn with_hive(mut self, client: Arc<dyn Hive>) -> Self {
        self.hive_client = Some(client);
        self
    }

    /// Load and save settings, consent records among them, at `path`.
    pub fn with_settings_file(mut self, path: PathBuf) -> Self {
        self.settings = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                warn!("Ignoring unreadable settings {}: {}", path.display(), e);
                Settings::new()
            }),
            Err(_) => Settings::new(),
        };
        self.settings_file = Some(path);
        self
    }

    /// Test-only: mark the setup checks as passed, so a Start driven from
    /// outside the state machine (the service's own tests) reaches the
    /// relay.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_setup_passed(&mut self) {
        self.state.setup.container_runtime = CheckResult::Ok;
        self.state.setup.hivectl = CheckResult::Ok;
        self.state.setup.github_signin = CheckResult::Ok;
        self.state.setup.claude_signin = CheckResult::Ok;
    }

    fn save_settings(&self) -> Result<()> {
        if let Some(path) = &self.settings_file {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, serde_json::to_string_pretty(&self.settings)?)?;
        }
        Ok(())
    }

    pub fn initial_state() -> ForagerState {
        ForagerState {
            protocol: crate::protocol::PROTOCOL_VERSION,
            mode: Mode::Idle,
            hive: None,
            relay: None,
            task: None,
            reason: None,
            quota: None,
            update_available: None,
            hold_deadline: None,
            setup: SetupChecks {
                container_runtime: CheckResult::Missing { fix: "Checking…".to_string() },
                hivectl: CheckResult::Missing { fix: "Checking…".to_string() },
                github_signin: CheckResult::Missing { fix: "Checking…".to_string() },
                claude_signin: CheckResult::Missing { fix: "Checking…".to_string() },
                consent: CheckResult::Missing { fix: "Checking…".to_string() },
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
        debug!("Handling command: {:?}", cmd);
        self.outbox.clear();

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
                self.handle_quit(finish_first).await?;
            }
            ServiceCommand::UpdateSettings {
                quota_reserve_percent,
                start_at_login,
            } => {
                self.handle_update_settings(quota_reserve_percent, start_at_login).await?;
            }
            ServiceCommand::JoinHive { hub, hive } => {
                self.handle_join_hive(hub, hive).await?;
            }
            ServiceCommand::GiveConsent { hive, tool } => {
                self.handle_give_consent(hive, tool).await?;
            }
            ServiceCommand::Shutdown => {
                self.handle_shutdown().await?;
            }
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

    async fn handle_start(&mut self) -> Result<()> {
        let plan = self.begin_start().await;
        self.run_start_plan(plan).await;
        Ok(())
    }

    /// Run Start's checks and say what is left to do. Refusals (no setup, no
    /// hive, no consent) are answered here; starting the relay is not.
    pub async fn begin_start(&mut self) -> StartPlan {
        self.outbox.clear();
        let setup = &self.state.setup;
        let failure = if setup.container_runtime != CheckResult::Ok
            || setup.hivectl != CheckResult::Ok
            || setup.github_signin != CheckResult::Ok
            || setup.claude_signin != CheckResult::Ok
        {
            Some(("SETUP_INCOMPLETE", "Setup checks not passed"))
        } else if self.state.hive.is_none() {
            Some(("NO_HIVE", "No hive joined"))
        } else if setup.consent != CheckResult::Ok {
            Some(("CONSENT_NEEDED", "Consent required before starting work"))
        } else {
            None
        };
        if let Some((code, text)) = failure {
            self.outbox.push(Event::Error {
                code: code.into(),
                text: text.into(),
            });
            return StartPlan::Done(std::mem::take(&mut self.outbox));
        }
        if let (Some(client), None) = (self.hive_client.clone(), self.relay.as_ref()) {
            let profile = self
                .state
                .hive
                .as_ref()
                .map(|h| h.hive_name.clone())
                .unwrap_or_default();
            return StartPlan::Relay {
                client,
                profile,
                reserve: self.settings.quota_reserve_percent,
            };
        }
        self.before_no_new_tasks = None;
        self.state.mode = Mode::Working;
        self.state.reason = None;
        self.broadcast_state().await;
        StartPlan::Done(std::mem::take(&mut self.outbox))
    }

    /// Record the outcome of the relay start [`Self::begin_start`] asked
    /// for. A refusal (hive too old, no container, unreadable quota) leaves
    /// no relay running and says why. Returns the events to publish.
    pub async fn finish_start(
        &mut self,
        started: Result<Result<(Relay, Observation), Reason>, tokio::task::JoinError>,
    ) -> Vec<Event> {
        self.outbox.clear();
        match started {
            Ok(Ok((relay, observation))) => {
                self.relay = Some(relay);
                self.before_no_new_tasks = None;
                self.state.mode = Mode::Working;
                self.apply_observation(observation);
                self.broadcast_state().await;
            }
            Ok(Err(reason)) => {
                self.state.mode = Mode::NeedsAttention;
                let error = Event::Error {
                    code: reason.code().to_string(),
                    text: reason.text().to_string(),
                };
                self.state.reason = Some(reason);
                self.broadcast_state().await;
                self.outbox.push(error);
            }
            Err(e) => self.outbox.push(Event::Error {
                code: "RELAY_START_FAILED".to_string(),
                text: e.to_string(),
            }),
        }
        self.announce_expired_login();
        std::mem::take(&mut self.outbox)
    }

    /// Run the relay start `plan` asks for and record its outcome, the way
    /// a Start handled inside one command does (Resume, "no new tasks"
    /// turned off). The window's own Start runs this part outside the state
    /// lock, in the app's `Shared::start`.
    async fn run_start_plan(&mut self, plan: StartPlan) {
        match plan {
            // The refusal, or the plain change to Working, is in the events.
            StartPlan::Done(events) => self.outbox.extend(events),
            StartPlan::Relay { client, profile, reserve } => {
                let started = tokio::task::spawn_blocking(move || {
                    let capabilities = client.capabilities().map_err(|e| e.to_reason())?;
                    Relay::start(client.as_ref(), &capabilities, &profile, reserve)
                })
                .await;
                let events = self.finish_start(started).await;
                self.outbox.extend(events);
            }
        }
    }

    async fn enter_working(&mut self) {
        let plan = self.begin_start().await;
        self.run_start_plan(plan).await;
    }

    /// Show what the relay is doing. A pause or "no new tasks" the
    /// contributor chose keeps its mode and reason.
    fn apply_observation(&mut self, observation: Observation) {
        self.state.relay = Some(observation.relay);
        self.state.task = observation.task;
        self.state.quota = observation.quota;
        if self.before_no_new_tasks.is_none() && self.state.mode != Mode::Paused {
            self.state.mode = observation.mode;
            self.state.reason = observation.reason;
        }
    }

    /// Check on the supervised relay: hold or release new work by the quota
    /// and stop a relay outside a container. Returns the events to publish.
    pub async fn poll_relay(&mut self) -> Vec<Event> {
        self.outbox.clear();
        let (Some(client), Some(mut relay)) = (self.hive_client.clone(), self.relay.take()) else {
            return Vec::new();
        };
        let may_release = self.before_no_new_tasks.is_none();
        let polled = tokio::task::spawn_blocking(move || {
            let poll = relay.poll(client.as_ref(), may_release);
            (relay, poll)
        })
        .await;
        let before = self.state.clone();
        match polled {
            Ok((relay, Ok(Poll::Running(observation)))) => {
                self.relay = Some(relay);
                self.apply_observation(observation);
            }
            Ok((_, Ok(Poll::Stopped { reason, relay_stopped }))) => {
                self.state.mode = Mode::NeedsAttention;
                self.state.reason = Some(reason);
                self.state.task = None;
                // A relay whose stop failed may still take work: it must not
                // be shown as stopped.
                if relay_stopped {
                    if let Some(view) = &mut self.state.relay {
                        view.status = RelayStatus::Stopped;
                    }
                }
            }
            Ok((relay, Err(e))) => {
                warn!("Cannot read the relay's status: {}", e);
                self.relay = Some(relay);
            }
            Err(e) => warn!("Checking the relay failed: {}", e),
        }
        if self.state != before {
            self.broadcast_state().await;
        }
        self.announce_expired_login();
        std::mem::take(&mut self.outbox)
    }

    /// Queue a notice when a login has newly expired.
    fn announce_expired_login(&mut self) {
        if let Some(reason) = self.login_notifier.observe(self.state.reason.as_ref()) {
            self.outbox.push(Event::Notice { reason });
        }
    }

    /// Record that a newer Forager release is published. Returns the events
    /// to publish.
    pub async fn set_update_available(&mut self, version: String) -> Vec<Event> {
        self.outbox.clear();
        if self.state.update_available.as_deref() != Some(version.as_str()) {
            self.state.update_available = Some(version);
            self.broadcast_state().await;
        }
        std::mem::take(&mut self.outbox)
    }

    async fn handle_pause(&mut self) -> Result<()> {
        if self.state.mode != Mode::Working {
            return Ok(());
        }

        self.state.mode = Mode::Paused;
        self.state.reason = Some(Reason::paused());
        self.broadcast_state().await;

        // In real implementation: hivectl relay pause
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
        if enabled && self.state.mode != Mode::Draining {
            self.before_no_new_tasks = Some((self.state.mode, self.state.reason.take()));
            self.state.mode = Mode::Draining;
            self.state.reason = Some(Reason::no_work());
            self.broadcast_state().await;
        } else if !enabled {
            match self.before_no_new_tasks.take() {
                // Go back to work only if Forager was working before; the
                // setup, hive and consent checks still apply.
                Some((Mode::Working, reason)) => {
                    self.before_no_new_tasks = Some((Mode::Working, reason));
                    self.enter_working().await;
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

    async fn handle_quit(&mut self, finish_first: bool) -> Result<()> {
        if matches!(self.state.mode, Mode::Working | Mode::Paused | Mode::Draining) {
            self.before_no_new_tasks = None;
            if finish_first {
                self.state.mode = Mode::Draining;
                // In real implementation: hivectl relay drain
            } else {
                self.state.mode = Mode::Idle;
                self.state.reason = Some(Reason::no_work());
                // In real implementation: hivectl relay hand-back
            }
        }
        self.broadcast_state().await;
        Ok(())
    }

    async fn handle_update_settings(
        &mut self,
        quota_reserve_percent: Option<u8>,
        start_at_login: Option<bool>,
    ) -> Result<()> {
        if let Some(p) = quota_reserve_percent {
            let p = p.min(100);
            if let Some(quota) = &mut self.state.quota {
                quota.reserve_percent = p;
            }
            if let Some(relay) = &mut self.relay {
                relay.set_reserve_percent(p);
            }
            self.settings.quota_reserve_percent = p;
            self.save_settings()?;
        }
        // start_at_login handled in settings
        self.broadcast_state().await;
        Ok(())
    }

    /// Why joining `hive` must wait, if it must: switching hives while a
    /// task may be running would carry work on without the new hive's
    /// consent.
    pub fn join_refusal(&self, hive: &str) -> Option<Event> {
        // A drain that "no new tasks" started from an idle service has no
        // task to carry on.
        let idle_drain = matches!(self.before_no_new_tasks, Some((Mode::Idle | Mode::NeedsAttention, _)));
        let busy = match self.state.mode {
            Mode::Working | Mode::Paused => true,
            Mode::Draining => !idle_drain,
            Mode::Idle | Mode::NeedsAttention => false,
        };
        let current = self.state.hive.as_ref().map(|h| h.hive_name.as_str());
        if busy && current.is_some_and(|name| !name.eq_ignore_ascii_case(hive)) {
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

    /// The way to hivectl, for running a join outside the state lock.
    pub fn hive_client(&self) -> Option<Arc<dyn Hive>> {
        self.hive_client.clone()
    }

    /// Record the outcome of joining `hive` on `hub`, made with
    /// [`join::join_hive`] or, without a hivectl client, taken as given.
    /// Re-checks [`Self::join_refusal`], since the state may have changed
    /// while hivectl ran.
    pub async fn finish_join(
        &mut self,
        hub: String,
        hive: String,
        result: Option<Result<HiveRef, HiveError>>,
    ) -> Vec<Event> {
        self.outbox.clear();
        if let Some(refusal) = self.join_refusal(&hive) {
            self.outbox.push(refusal);
            return std::mem::take(&mut self.outbox);
        }
        let joined = match result {
            Some(Ok(joined)) => joined,
            Some(Err(e)) => {
                self.outbox.push(Event::Error {
                    code: "JOIN_FAILED".to_string(),
                    text: e.to_string(),
                });
                return std::mem::take(&mut self.outbox);
            }
            None => HiveRef {
                hub_url: hub,
                hive_name: hive,
                description: None,
                open_work_count: 0,
            },
        };

        // Consent is per hive and tool: joining another hive needs it again.
        self.state.setup.consent = if self.settings.has_consent(&joined.hive_name, DEFAULT_TOOL) {
            CheckResult::Ok
        } else {
            CheckResult::Missing {
                fix: "Review and confirm the consent statement".to_string(),
            }
        };
        self.state.hive = Some(joined);
        self.broadcast_state().await;
        std::mem::take(&mut self.outbox)
    }

    async fn handle_join_hive(&mut self, hub: String, hive: String) -> Result<()> {
        if let Some(refusal) = self.join_refusal(&hive) {
            self.outbox.push(refusal);
            return Ok(());
        }
        let result = match self.hive_client.clone() {
            Some(client) => {
                let (hub, hive) = (hub.clone(), hive.clone());
                Some(tokio::task::spawn_blocking(move || join::join_hive(client.as_ref(), &hub, &hive)).await?)
            }
            None => None,
        };
        let events = self.finish_join(hub, hive, result).await;
        self.outbox = events;
        Ok(())
    }

    async fn handle_give_consent(&mut self, hive: String, tool: String) -> Result<()> {
        let joined = self.state.hive.as_ref().map(|h| h.hive_name.as_str());
        if joined != Some(hive.as_str()) {
            self.outbox.push(Event::Error {
                code: "CONSENT_NOT_JOINED".to_string(),
                text: format!("Join {hive} before agreeing to work for it"),
            });
            return Ok(());
        }

        self.settings.set_consent(&hive, &tool, true);
        self.save_settings()?;
        if tool == DEFAULT_TOOL {
            self.state.setup.consent = CheckResult::Ok;
        }
        self.broadcast_state().await;
        Ok(())
    }

    async fn handle_shutdown(&mut self) -> Result<()> {
        self.broadcast_event(&Event::Notice {
            reason: "Service shutting down".to_string(),
        }).await;
        Ok(())
    }

    /// Queue an event produced by the current command.
    pub async fn broadcast_event(&mut self, event: &Event) {
        self.outbox.push(event.clone());
    }

    /// Queue the current state for all connected clients.
    pub async fn broadcast_state(&mut self) {
        let event = Event::State(self.state.clone());
        self.broadcast_event(&event).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

    fn ready_machine() -> ServiceStateMachine {
        let (tx, _rx) = broadcast::channel(16);
        let mut sm = ServiceStateMachine::new(AuthToken::new(), tx);
        sm.state.setup.container_runtime = CheckResult::Ok;
        sm.state.setup.hivectl = CheckResult::Ok;
        sm.state.setup.github_signin = CheckResult::Ok;
        sm.state.setup.claude_signin = CheckResult::Ok;
        sm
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
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false }).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Idle);
    }

    #[tokio::test]
    async fn every_work_entry_requires_consent() {
        for (mode, command) in [
            (Mode::Idle, ServiceCommand::Start),
            (Mode::Paused, ServiceCommand::Resume),
            (Mode::Draining, ServiceCommand::SetNoNewTasks { enabled: false }),
        ] {
            let mut sm = machine_with_setup();
            if mode == Mode::Draining {
                sm.state.mode = Mode::Working;
                sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true }).await.unwrap();
            } else {
                sm.state.mode = mode;
            }
            let events = sm.handle_command(command.clone()).await.unwrap();
            assert!(events.iter().any(|e| matches!(e, Event::Error { code, .. } if code == "CONSENT_NEEDED")), "{mode:?}: {events:?}");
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
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true }).await.unwrap();
        sm.handle_command(ServiceCommand::Quit { finish_first: true }).await.unwrap();
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true }).await.unwrap();
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false }).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);
    }

    async fn toggle_no_new_tasks(sm: &mut ServiceStateMachine) {
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true }).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: false }).await.unwrap();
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
    async fn no_new_tasks_round_trip_leaves_paused_service_paused() {
        let mut sm = machine_with_setup();
        sm.state.setup.consent = CheckResult::Ok;
        sm.state.mode = Mode::Working;
        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        let paused_reason = sm.state.reason.clone();
        assert_eq!(paused_reason, Some(Reason::paused()));
        toggle_no_new_tasks(&mut sm).await;
        assert_eq!(sm.state.mode, Mode::Paused);
        assert_eq!(sm.state.reason, paused_reason);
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
            hive: hive.into(),
        }
    }

    fn consent(hive: &str) -> ServiceCommand {
        ServiceCommand::GiveConsent {
            hive: hive.into(),
            tool: DEFAULT_TOOL.into(),
        }
    }

    fn has_error(events: &[Event], code: &str) -> bool {
        events.iter().any(|e| matches!(e, Event::Error { code: c, .. } if c == code))
    }

    #[tokio::test]
    async fn start_is_refused_until_consent_is_given() {
        let mut sm = ready_machine();
        sm.handle_command(join("test-hive")).await.unwrap();

        let events = sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert!(has_error(&events, "CONSENT_NEEDED"));
        assert_ne!(sm.state.mode, Mode::Working);

        sm.handle_command(consent("test-hive")).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Working);
    }

    #[tokio::test]
    async fn consent_is_only_for_the_joined_hive() {
        let mut sm = ready_machine();
        let events = sm.handle_command(consent("test-hive")).await.unwrap();
        assert!(has_error(&events, "CONSENT_NOT_JOINED"));

        sm.handle_command(join("test-hive")).await.unwrap();
        let events = sm.handle_command(consent("other-hive")).await.unwrap();
        assert!(has_error(&events, "CONSENT_NOT_JOINED"));
        assert_ne!(sm.state.setup.consent, CheckResult::Ok);
    }

    #[tokio::test]
    async fn joining_goes_through_hivectl() {
        use crate::hive::fake::FakeHiveClient;

        let fake = Arc::new(FakeHiveClient::new());
        let mut sm = ready_machine().with_hive(fake.clone());
        sm.handle_command(join("test-hive")).await.unwrap();

        assert_eq!(fake.join_calls(), 1);
        assert!(fake.joined_hives().unwrap().iter().any(|j| j.name == "test-hive"));
        let joined = sm.state.hive.clone().unwrap();
        assert_eq!(joined.description.as_deref(), Some("A test hive"));
    }

    #[tokio::test]
    async fn failed_join_is_reported_and_changes_nothing() {
        use crate::hive::{fake::FakeHiveClient, HiveError};

        let fake = Arc::new(FakeHiveClient::new());
        fake.set_fail("join", HiveError::Other("hub refused".into()));
        let mut sm = ready_machine().with_hive(fake);
        let events = sm.handle_command(join("test-hive")).await.unwrap();
        assert!(has_error(&events, "JOIN_FAILED"));
        assert!(sm.state.hive.is_none());
    }

    #[tokio::test]
    async fn consent_is_remembered_per_hive_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        let mut sm = ready_machine().with_settings_file(path.clone());
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent("test-hive")).await.unwrap();
        assert!(path.exists());

        let mut restarted = ready_machine().with_settings_file(path.clone());
        restarted.handle_command(join("test-hive")).await.unwrap();
        assert_eq!(restarted.state.setup.consent, CheckResult::Ok);

        restarted.handle_command(join("other-hive")).await.unwrap();
        assert_ne!(restarted.state.setup.consent, CheckResult::Ok);
    }

    #[tokio::test]
    async fn switching_hives_while_working_is_refused() {
        let mut sm = ready_machine();
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent("test-hive")).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Working);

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
        let mut sm = ready_machine();
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent("test-hive")).await.unwrap();
        sm.handle_command(ServiceCommand::Start).await.unwrap();

        let joined = HiveRef {
            hub_url: "https://hub.example.com".into(),
            hive_name: "other-hive".into(),
            description: None,
            open_work_count: 0,
        };
        let events = sm.finish_join("https://hub.example.com".into(), "other-hive".into(), Some(Ok(joined))).await;
        assert!(has_error(&events, "SWITCH_WHILE_WORKING"));
        assert_eq!(sm.state.hive.as_ref().unwrap().hive_name, "test-hive");
    }

    /// A machine joined to "test-hive" with consent, working through `fake`.
    async fn consenting_machine(fake: Arc<crate::hive::fake::FakeHiveClient>) -> ServiceStateMachine {
        let mut sm = ready_machine().with_hive(fake);
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(consent("test-hive")).await.unwrap();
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
        assert_eq!(sm.state.relay.as_ref().map(|r| r.isolation.as_str()), Some("podman"));
        assert_eq!(sm.state.reason, Some(Reason::no_work()));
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

    #[tokio::test]
    async fn a_newer_release_is_shown_once() {
        let mut sm = ready_machine();
        let events = sm.set_update_available("0.2.0".into()).await;
        assert_eq!(sm.state.update_available.as_deref(), Some("0.2.0"));
        assert_eq!(events.len(), 1);
        assert!(sm.set_update_available("0.2.0".into()).await.is_empty());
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

    #[tokio::test]
    async fn an_idle_no_new_tasks_drain_does_not_hold_the_hive() {
        let mut sm = ready_machine();
        sm.handle_command(join("test-hive")).await.unwrap();
        sm.handle_command(ServiceCommand::SetNoNewTasks { enabled: true }).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Draining);

        let events = sm.handle_command(join("other-hive")).await.unwrap();
        assert!(!has_error(&events, "SWITCH_WHILE_WORKING"));
        assert_eq!(sm.state.hive.as_ref().unwrap().hive_name, "other-hive");
        assert_ne!(sm.state.setup.consent, CheckResult::Ok);
    }
}
