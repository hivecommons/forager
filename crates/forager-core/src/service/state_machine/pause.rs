//! Pausing the hive's own relay. In a file of its own because
//! `state_machine.rs` is at its entry in `scripts/file-size-baseline.txt`.

use super::{Event, Mode, Reason, RelayStatus, Result, ServiceStateMachine, warn};

impl ServiceStateMachine {
    pub(super) async fn handle_pause(&mut self) -> Result<()> {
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
            // A pause of a pause says nothing new.
            Mode::Paused => return Ok(()),
            // Without a relay there is nothing to pause: a start may still
            // be under way, or none was started. Answering success here
            // would have a page say "Paused" for a relay that is not.
            _ => {
                let (code, text) = if self.starting.is_some() {
                    (
                        "PAUSE_WHILE_STARTING",
                        "The relay is still starting; pause it once it runs",
                    )
                } else {
                    ("NO_RELAY_TO_PAUSE", "No relay is running to pause")
                };
                self.outbox.push(Event::Error {
                    code: code.to_string(),
                    text: text.to_string(),
                });
                return Ok(());
            }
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
}
