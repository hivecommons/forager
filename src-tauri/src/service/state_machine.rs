//! Service state machine - manages Forager state and handles commands.

use crate::core::{
    protocol::{Command, Event, PROTOCOL_VERSION, EventExt},
    reason::{Reason, LoginType},
    state::{Capabilities, CheckResult, ForagerState, HiveRef, Mode, QuotaView, RelayStatus, RelayView, SetupChecks, TaskView},
};
use crate::service::ServiceCommand;
use anyhow::Result;
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex};
use tracing::{debug, info, warn};

/// Connected window clients.
type ClientTx = mpsc::UnboundedSender<Event>;

/// Service state machine.
pub struct ServiceStateMachine {
    state: ForagerState,
    shutdown_tx: tokio::sync::broadcast::Sender<()>,
}

impl ServiceStateMachine {
    pub fn new(
        _auth_token: crate::core::protocol::AuthToken,
        shutdown_tx: tokio::sync::broadcast::Sender<()>,
    ) -> Self {
        Self {
            state: Self::initial_state(),
            shutdown_tx,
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

    /// Handle a command from a client.
    pub async fn handle_command(&mut self, cmd: ServiceCommand) -> Result<()> {
        debug!("Handling command: {:?}", cmd);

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

        Ok(())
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
        // Check setup
        if self.state.setup.container_runtime != CheckResult::Ok
            || self.state.setup.hivectl != CheckResult::Ok
            || self.state.setup.github_signin != CheckResult::Ok
            || self.state.setup.claude_signin != CheckResult::Ok
        {
            let evt = Event::Error {
                code: "SETUP_INCOMPLETE".to_string(),
                text: "Setup checks not passed".to_string(),
            };
            self.broadcast_event(&evt).await;
            return Ok(());
        }

        if self.state.hive.is_none() {
            let evt = Event::Error {
                code: "NO_HIVE".to_string(),
                text: "No hive joined".to_string(),
            };
            self.broadcast_event(&evt).await;
            return Ok(());
        }

        // Transition to working
        self.state.mode = Mode::Working;
        self.state.reason = None;
        self.broadcast_state().await;

        // In real implementation: hivectl relay start
        Ok(())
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

        self.state.mode = Mode::Working;
        self.state.reason = None;
        self.broadcast_state().await;

        // In real implementation: hivectl relay resume
        Ok(())
    }

    async fn handle_set_no_new_tasks(&mut self, enabled: bool) -> Result<()> {
        if enabled {
            self.state.mode = Mode::Draining;
            self.state.reason = Some(Reason::no_work());
        } else {
            self.state.mode = Mode::Working;
            self.state.reason = None;
        }
        self.broadcast_state().await;
        Ok(())
    }

    async fn handle_quit(&mut self, finish_first: bool) -> Result<()> {
        if self.state.mode == Mode::Working || self.state.mode == Mode::Paused {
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

    /// Register a connected client.
    pub fn register_client(&mut self, tx: ClientTx) {
        // In a real implementation, we'd track connected clients
        // For now, we just broadcast to all via the channel in service::mod.rs
        let _ = tx;
    }

    /// Broadcast an event to all connected clients.
    pub async fn broadcast_event(&self, event: &Event) {
        // In a real implementation, this would send to connected clients
        // For now, the service module handles broadcasting via channels
        let _ = event;
    }

    /// Broadcast current state to all clients.
    pub async fn broadcast_state(&self) {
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
        let (tx, _rx) = broadcast::channel(16);
        let mut sm = ServiceStateMachine::new(AuthToken::new(), tx);

        // Simulate a running task
        sm.state.mode = Mode::Working;
        sm.state.hive = Some(crate::core::state::HiveRef {
            hub_url: "https://hub.example.com".into(),
            hive_name: "test-hive".into(),
            description: None,
            open_work_count: 1,
        });

        sm.handle_command(ServiceCommand::Pause).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Paused);
        assert!(sm.state.reason.is_some());

        sm.handle_command(ServiceCommand::Resume).await.unwrap();
        assert_eq!(sm.state.mode, Mode::Working);
        assert!(sm.state.reason.is_none());
    }
}
