//! Stop only after the task has finished or Hive has acknowledged hand-back.

use crate::hive::{Hive, HiveError};

/// Returns false while a drained relay still has a task. Hand-back quit
/// requires the release acknowledgement even though local stop could work
/// without it: disconnecting alone is not proof that the lease is gone.
pub fn stop(hive: &dyn Hive, profile: &str, finish_first: bool) -> Result<bool, HiveError> {
    let mut status = hive.relay_status(profile)?;
    if !finish_first && status.current_task.is_none() && status.status != "stopped" {
        // Fence assignments before stopping a relay that appeared idle.
        hive.relay_drain(profile)?;
        status = hive.relay_status(profile)?;
    }
    if status.current_task.is_some() {
        if finish_first {
            return Ok(false);
        }
        hive.relay_hand_back(profile)?;
    }
    hive.relay_stop(profile)?;
    let status = hive.relay_status(profile)?;
    if status.status != "stopped" || status.current_task.is_some() {
        return Err(HiveError::Other(
            "hivectl has not confirmed that the relay stopped with no task".into(),
        ));
    }
    Ok(true)
}
