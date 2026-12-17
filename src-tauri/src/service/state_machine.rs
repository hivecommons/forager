//! Service state machine - manages Forager state and handles commands.

use crate::core::{
    protocol::{Command, Event, PROTOCOL_VERSION, EventExt},
    reason::{Reason, LoginType},
    state::{Capabilities, CheckResult, ForagerState, HiveRef, Mode, QuotaView, RelayStatus, RelayView, SetupChecks, TaskView},
};
use crate::service::ServiceCommand;
use anyhow::Result;
use tracing::debug;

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
}

impl ServiceStateMachine {
    pub fn new(
        _auth_token: crate::core::protocol::AuthToken,
        shutdown_tx: tokio::sync::broadcast::Sender<()>,
    ) -> Self {
        Self {
            state: Self::initial_state(),
            before_no_new_tasks: None,
            shutdown_tx,
            outbox: Vec::new(),
        }
    }

    pub fn initial_state() -> ForagerState {
        ForagerState {
            protocol: crate::core::protocol::PROTOCOL_VERSION,
            mode: Mode::Idle,
            hive: None,
            relay: None,
            task: None,
            reason: None,
            quota: None,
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
        self.enter_working().await;
        Ok(())
    }

    async fn enter_working(&mut self) {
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
            return;
        }
        self.before_no_new_tasks = None;
        self.state.mode = Mode::Working;
        self.state.reason = None;
        self.broadcast_state().await;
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
            if let Some(quota) = &mut self.state.quota {
                quota.reserve_percent = p.clamp(0, 100);
            }
        }
        // start_at_login handled in settings
        self.broadcast_state().await;
        Ok(())
    }

    async fn handle_join_hive(&mut self, hub: String, hive: String) -> Result<()> {
        self.state.hive = Some(HiveRef {
            hub_url: hub,
            hive_name: hive,
            description: None,
            open_work_count: 0,
        });
        self.state.setup.consent = CheckResult::Missing {
            fix: "Review and confirm the consent statement".to_string(),
        };
        self.broadcast_state().await;
        Ok(())
    }

    async fn handle_give_consent(&mut self, hive: String, tool: String) -> Result<()> {
        self.state.setup.consent = CheckResult::Ok;
        // In real implementation: save to settings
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
    use crate::core::protocol::AuthToken;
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

    fn machine_with_setup() -> ServiceStateMachine {
        let (tx, _) = tokio::sync::broadcast::channel(16);
        let mut sm = ServiceStateMachine::new(AuthToken::new(), tx);
        sm.state.setup.container_runtime = CheckResult::Ok;
        sm.state.setup.hivectl = CheckResult::Ok;
        sm.state.setup.github_signin = CheckResult::Ok;
        sm.state.setup.claude_signin = CheckResult::Ok;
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
}
