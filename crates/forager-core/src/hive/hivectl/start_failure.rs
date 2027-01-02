//! Classify a failed relay start from what hivectl printed on stderr.
//!
//! hivectl ends its report of a failed start with the end of the relay's
//! launch log, so what that says names why the start failed. The sentences
//! this reads are the ones hive's own programs write, and the checks it
//! builds on ([`super::role_refusal`] and [`super::contains_token`]) stay
//! in the module that runs hivectl, so the layers above [`crate::hive`]
//! match a type instead of the words.

use super::{contains_token, role_refusal};
use crate::reason::RoleRefusal;

/// Whether `hivectl relay start` failed only because its `--wait` ran out:
/// the relay is still being started, and another `relay start` goes on
/// waiting for it (hive's `waitRelayStarted`). `Some(true)` when what holds it
/// up is the download of its container image: hive's launcher prints `Pulling
/// <image>` before it, and its next line only afterwards.
fn still_starting(stderr: &str) -> Option<bool> {
    if !stderr.contains("its supervisor is still starting it") {
        return None;
    }
    let last = stderr.lines().rev().map(str::trim).find(|line| !line.is_empty());
    Some(last.is_some_and(|line| line.starts_with("Pulling ")))
}

/// What hive's container says before it ends because its AI tool is not signed
/// in (bin/contributor-agent.sh in hivecommons/hive), and what hivectl says
/// when Cline has no keys (src/pkg/hivectl/relay_launch.go).
const NOT_SIGNED_IN: [&str; 2] = ["is installed but not authenticated", "is not signed in: "];

/// What hive's launcher prints when an AI tool does not start without a model
/// (bin/pi-backend.js and src/crux/cline/worker.go in hivecommons/hive).
const NEEDS_MODEL: [&str; 2] = ["AGENT_MODEL is required", "requires model provider/model"];

/// A cause of a failed relay start that what hivectl printed names. hivectl
/// ends its report of a failed start with the end of the relay's launch log,
/// and what that says names the cause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartCause {
    /// What hivectl printed carries something that looks like a GitHub
    /// token, so it can be neither shown nor logged.
    TokenLeaked,
    /// The hive refused the agent role the relay asked for: why, and the
    /// role the hive named, when it names one.
    RoleRefused {
        why: RoleRefusal,
        named: Option<String>,
    },
    /// The relay's AI tool is installed but not signed in.
    NotSignedIn,
    /// The relay's AI tool does not start without a model.
    NeedsModel,
}

/// Why the start of a relay failed, classified from what hivectl printed on
/// stderr, so the layers above [`crate::hive`] match a type instead of the
/// words hivectl and the relay's launch log happen to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartFailure {
    /// hivectl's `--wait` ran out while the relay's supervisor still starts
    /// it: the start is not over, and another `relay start` goes on waiting
    /// for it. `downloading` says whether what holds it up is the download
    /// of its container image. `cause` is what the launch log below already
    /// names, when it names one, so the reason for the failure can show it
    /// once the wait is over or given up.
    StillStarting {
        downloading: bool,
        cause: Option<StartCause>,
    },
    /// The start failed, and what hivectl printed names the cause.
    Cause(StartCause),
    /// The start failed in a way this knows nothing of: hivectl's own
    /// failure text is what there is to show.
    Unknown,
}

impl StartFailure {
    /// Why the start of a relay failed, from what hivectl printed on stderr.
    /// A start whose cause the output does not name is [`Self::Unknown`],
    /// not a failure to classify: hivectl's text is then the reason to show.
    pub fn from_stderr(stderr: &str) -> Self {
        match still_starting(stderr) {
            Some(downloading) => Self::StillStarting { downloading, cause: start_cause(stderr) },
            None => start_cause(stderr).map_or(Self::Unknown, Self::Cause),
        }
    }

    /// What the output names, when it names a known cause, whether or not
    /// the relay is still being started.
    pub fn cause(&self) -> Option<&StartCause> {
        match self {
            Self::StillStarting { cause, .. } => cause.as_ref(),
            Self::Cause(cause) => Some(cause),
            Self::Unknown => None,
        }
    }
}

/// The cause a failed start's output names, in the order the reason for the
/// failure follows: output that carries a token is withheld before anything
/// else, and a role the hive refused comes before what the relay's own log
/// says, since hivectl's last line is then the launcher's, not the hive's.
fn start_cause(stderr: &str) -> Option<StartCause> {
    if contains_token(stderr) {
        return Some(StartCause::TokenLeaked);
    }
    if let Some((why, named)) = role_refusal(stderr) {
        return Some(StartCause::RoleRefused { why, named });
    }
    if NOT_SIGNED_IN.iter().any(|text| stderr.contains(text)) {
        return Some(StartCause::NotSignedIn);
    }
    if NEEDS_MODEL.iter().any(|text| stderr.contains(text)) {
        return Some(StartCause::NeedsModel);
    }
    None
}

/// The `idle_reason`s hivectl gives an `error` status when it could not read
/// what a relay does. Its answer then has no task and no quota, whatever the
/// relay has.
const STATUS_NOT_READ: [&str; 4] =
    ["status_unavailable", "status_unreadable", "status_stale", "pid_record_unreadable"];

/// Whether `idle_reason` is one of the reasons hivectl gives when it could
/// not read what a relay does, so a status carrying it says nothing about
/// the relay: no task, no quota, whatever the relay has.
pub fn status_unreadable(idle_reason: &str) -> bool {
    STATUS_NOT_READ.contains(&idle_reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a failed start is classified as, from what hivectl and the
    /// relay's launch log print. The sentences are the ones hive's own
    /// programs write (bin/contributor-agent.sh, relay_launch.go,
    /// bin/pi-backend.js and src/crux/cline/worker.go in hivecommons/hive),
    /// and this classification is Forager's only copy of them.
    #[test]
    fn a_failed_start_is_classified_from_hivectls_output() {
        for (printed, cause) in [
            ("ERROR: codex CLI is installed but not authenticated.\n", StartCause::NotSignedIn),
            (
                "cline is not signed in: /home/me/.cline/data/settings/providers.json does not exist\n",
                StartCause::NotSignedIn,
            ),
            (
                "AGENT_MODEL is required for the Pi backend; use provider/model\n",
                StartCause::NeedsModel,
            ),
            (
                "cline-turn: Cline requires model provider/model (for example openrouter/anthropic/claude-sonnet-4-6)\n",
                StartCause::NeedsModel,
            ),
            (
                "Authentication with wss://h.example failed: supervisor is not delegatable\n",
                StartCause::RoleRefusal { why: RoleRefusal::UnknownRole, named: None },
            ),
        ] {
            assert_eq!(
                StartFailure::from_stderr(&format!("Error: {printed}")),
                StartFailure::Cause(cause),
                "{printed}"
            );
        }
        // A start that failed in a way this knows nothing of keeps
        // hivectl's own text as what there is to show.
        assert_eq!(StartFailure::from_stderr("Error: no such host"), StartFailure::Unknown);
        assert_eq!(StartFailure::from_stderr(""), StartFailure::Unknown);
    }

    /// Output that carries a token names the cause before anything else, so
    /// it is withheld whatever else the launch log says.
    #[test]
    fn output_that_carries_a_token_names_the_cause_first() {
        let token = format!("ghp_{}", "a".repeat(36));
        let printed = format!(
            "Error: relay did not start\nERROR: codex CLI is installed but not \
             authenticated.\nrefused {token}\n"
        );
        assert_eq!(
            StartFailure::from_stderr(&printed),
            StartFailure::Cause(StartCause::TokenLeaked)
        );
    }

    /// A start that is still being started is told apart from one that
    /// failed, and a download from another slow step, while what the log
    /// below names is kept for the reason the failure ends with.
    #[test]
    fn a_start_that_is_still_going_keeps_the_cause_its_log_names() {
        let wait = "Error: start relay bees: the relay wrote no status within 1m40s; \
                    its supervisor is still starting it; see relay-launch.log\n";
        assert_eq!(
            StartFailure::from_stderr(&format!("{wait}Pulling the relay's container image")),
            StartFailure::StillStarting { downloading: true, cause: None }
        );
        assert_eq!(
            StartFailure::from_stderr(wait),
            StartFailure::StillStarting { downloading: false, cause: None }
        );
        // The log below the wait can already name why the relay is not
        // coming up: the reason shows it once the wait is over or given up.
        assert_eq!(
            StartFailure::from_stderr(&format!(
                "{wait}ERROR: codex CLI is installed but not authenticated.\n"
            )),
            StartFailure::StillStarting {
                downloading: false,
                cause: Some(StartCause::NotSignedIn)
            }
        );
        // A start that is not still going, with the same log, is a failure.
        assert_eq!(
            StartFailure::from_stderr("ERROR: codex CLI is installed but not authenticated.\n"),
            StartFailure::Cause(StartCause::NotSignedIn)
        );
    }

    /// The reasons hivectl gives when it could not read what a relay does.
    /// Its answer then says nothing about the relay, whatever it does.
    #[test]
    fn the_reasons_hivectl_could_not_read_a_status_with_are_named() {
        for reason in [
            "status_unavailable",
            "status_unreadable",
            "status_stale",
            "pid_record_unreadable",
        ] {
            assert!(status_unreadable(reason), "{reason} is not read as unreadable");
        }
        assert!(!status_unreadable("drained"));
        assert!(!status_unreadable("error"));
        assert!(!status_unreadable(""));
    }
}
