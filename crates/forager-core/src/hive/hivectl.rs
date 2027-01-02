//! hivectl runner with machine-readable output and capability checks.

use crate::hive::{
    http, Admission, Capabilities, Hive, HiveError, HiveListing, HiveRef, JoinedHive, RelayModel,
    RelayQuota, RelayStatus, RelayTask, Repeat, STILL_STARTING, TaskCount, MIN_HIVECTL_VERSION,
};
use crate::hive::openrouter;
use crate::keys::{hide, Secret, ToolKeys};
use crate::host::podman_maps_subordinate_ids;
use crate::reason::RoleRefusal;
use crate::settings::RelayLimits;
use crate::state::{BesideKind, ImagePull};
use crate::version::{compare_versions, version_at_least};
use serde_json::Value;
use std::cmp::Ordering;
use std::io::Read;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub mod auth;
pub mod download;
mod saved_tool;

/// Real hivectl implementation.
pub struct HivectlClient {
    hivectl_path: String,
    /// The limits of the relays it starts.
    limits: RelayLimits,
    /// The API keys a relay start gives to the tool it is for.
    tool_keys: Option<Arc<ToolKeys>>,
}

/// How long one hivectl call may run before it is killed. Calls run on a
/// blocking worker (`with_hivectl` in the Tauri app), so a hung hivectl must
/// not hold it forever.
const HIVECTL_TIMEOUT: Duration = Duration::from_secs(60);

/// How long `hivectl relay start` may take. hivectl waits up to
/// `RELAY_START_WAIT` for the relay's first status; the call gets a little
/// longer, so hivectl reports its own outcome before it is killed.
const RELAY_START_TIMEOUT: Duration = Duration::from_secs(110);

/// The `--wait` Forager passes to `hivectl relay start`.
const RELAY_START_WAIT: &str = "100s";

/// The same two for [`Hive::relay_start_step`], which is asked again until
/// the relay has started. The wait is `START_STEP_SECONDS` in
/// service/relay.rs.
const RELAY_START_STEP_TIMEOUT: Duration = Duration::from_secs(20);
const RELAY_START_STEP_WAIT: &str = "10s";

/// How long `hivectl relay pause` may take. The contract targets the
/// agent's activity stopped within ten seconds
/// (docs/hive-changes/hivectl-relay-control.md), so a pause that takes
/// longer is a pause that did not happen: it must not be shown as one.
const RELAY_PAUSE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a hive has to answer about one of the models Forager offers.
/// They are asked about together, so the Model list waits no longer than
/// this for all of them.
const MODEL_ANSWER_LIMIT: Duration = Duration::from_secs(10);

/// The environment that names Forager as the client a registration is made
/// through (hivecommons/hive#24544). hivectl reads it when `hives add`
/// registers; without it the hive records the join as made by hivectl.
const REGISTERING_CLIENT: [(&str, &str); 2] = [
    ("HIVE_CLIENT_NAME", "forager"),
    ("HIVE_CLIENT_VERSION", env!("CARGO_PKG_VERSION")),
];

/// The environment variable a relay reads the agent role it asks its hive
/// for from. `hivectl relay start` passes it on to the relay it launches
/// (hive's `relayLaunchEnvNames`), so setting it on that one call gives
/// that one relay its role.
const AGENT_ROLE_ENV: &str = "HIVE_AGENT_ROLE";

/// The environment variable hivectl reads the container runtime for a
/// relay from (`docker` or `podman`). Without it hivectl runs the relay
/// under Docker whenever a `docker` program is installed, and does not ask
/// whether Docker's daemon answers.
const CONTAINER_RUNTIME_ENV: &str = "HIVE_CONTAINER_RUNTIME";

/// The environment variables hivectl reads the limits of a relay's container
/// from: the memory with its unit, and the number of CPUs.
const CONTAINER_MEMORY_ENV: &str = "HIVE_CONTAINER_MEMORY";
const CONTAINER_CPUS_ENV: &str = "HIVE_CONTAINER_CPUS";
/// The environment variable hivectl hands the address of an AI tool's server
/// on in.
const TOOL_ADDRESS_ENV: &str = "HIVE_LITELLM_ENDPOINT";

/// What a relay is given as the key of a server that asks for none. Without
/// any, Claude Code says that it is not logged in and sends nothing. It also
/// keeps a key in hivectl's own environment, which is for another server, from
/// going to this one.
const NO_KEY: &str = "unused";

/// Where Claude Code reads the key it sends as `x-api-key`.
const API_KEY_ENV: &str = "ANTHROPIC_API_KEY";

/// The key of the server in hive's own setup. hivectl hands it on too, and the
/// relay sends it to the address it is given, to ask what the models are.
const OWN_SERVER_KEY_ENV: &str = "HIVE_LITELLM_API_KEY";

/// The environment variables hivectl reads a relay's AI tool, model and
/// reasoning effort from, for each of the three that the profile it starts
/// does not save itself (hive's `relayLaunchEnv.value`). A value the
/// profile saves wins over the one given here.
const AGENT_BACKEND_ENV: &str = "AGENT_BACKEND";
const AGENT_MODEL_ENV: &str = "AGENT_MODEL";
const AGENT_EFFORT_ENV: &str = "AGENT_REASONING_EFFORT";

/// The variable goose itself reads its model from. hive tells the hub the
/// value of `AGENT_MODEL`, but does not give it to goose, so goose gets the
/// same model this way.
const GOOSE_MODEL_ENV: &str = "GOOSE_MODEL";

/// The variable OpenHands reads its model from. hive sets it to the value of
/// `AGENT_MODEL`, unless hivectl's own environment has one already.
const OPENHANDS_MODEL_ENV: &str = "LLM_MODEL";

/// OpenHands takes these two over what its own setup has, each by itself: with an
/// address alone it sends that server the key of its own setup.
const OPENHANDS_OTHER_ENV: [&str; 2] = ["LLM_API_KEY", "LLM_BASE_URL"];

/// The name Bob 1 read its key from. hivectl hands it on too, and Bob 2 refuses to
/// run when it has another key than `BOB_API_KEY`.
const OLD_BOB_KEY_ENV: &str = "BOBSHELL_API_KEY";

/// The environment variable that has hivectl keep the Google sign-in made in
/// an agy relay's container, in that relay's own folder on this computer, and
/// give it to the relay's next container. hivectl does not save this setting
/// in a profile, so every start gives it.
const AGY_PERSIST_AUTH_ENV: &str = "HIVE_AGY_PERSIST_AUTH";

/// The environment variables of a relay whose AI tool does not say how much is
/// left. `off` has the relay work without a usage reading, and the other one
/// has it end after that many new tasks.
const QUOTA_GUARD_ENV: &str = "HIVE_CONTRIBUTOR_QUOTA_GUARD";
const MAX_NEW_TASKS_ENV: &str = "HIVE_MAX_NEW_TASKS";

/// The first hivectl whose `relay start` tells the relay its monthly spending
/// cap.
const CAP_HIVECTL: &str = "6.432.0";

/// How long each of the two runtime questions asked before a relay start
/// may take. A runtime that has not answered by then counts as one that
/// cannot run containers. Both questions and `RELAY_START_TIMEOUT`
/// together stay far under the 300 s a window waits for Start.
const RUNTIME_PROBE_TIMEOUT: Duration = Duration::from_secs(4);

/// How long, after hivectl exits, its pipes may stay open before the output
/// read so far is taken as the whole. A process hivectl started (such as a
/// detached `hivectl relay supervise`) can inherit the pipes and hold them
/// open for as long as it lives; the call must not wait on it.
const PIPE_GRACE: Duration = Duration::from_millis(250);

/// Prefixes of GitHub tokens. hivectl output carrying one followed by a
/// token body is a leak; a plain mention of the word "token" (as in "token
/// expired") or a name such as `laughs_hive` is not.
const TOKEN_PREFIXES: &[&str] = &["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"];

/// The shortest token body after the prefix. Classic tokens carry 36 base62
/// characters; fine-grained `github_pat_` tokens are longer.
const MIN_TOKEN_BODY: usize = 36;

/// Whether `text` contains something that looks like a GitHub token: a
/// prefix at a word boundary followed by at least `MIN_TOKEN_BODY` token
/// characters.
pub(crate) fn contains_token(text: &str) -> bool {
    let bytes = text.as_bytes();
    TOKEN_PREFIXES.iter().any(|prefix| {
        // Fine-grained tokens separate their two parts with `_`.
        let allows_underscore = *prefix == "github_pat_";
        text.match_indices(prefix).any(|(start, _)| {
            let at_boundary = start == 0 || {
                let before = bytes[start - 1];
                !(before.is_ascii_alphanumeric() || before == b'_')
            };
            let body = bytes[start + prefix.len()..]
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || (allows_underscore && **b == b'_'))
                .count();
            at_boundary && body >= MIN_TOKEN_BODY
        })
    })
}

/// What a finished hivectl call printed.
struct RunOutput {
    status: ExitStatus,
    stdout: String,
    stderr: String,
}

/// Whether a failed call means hivectl is missing on the host. The spawned
/// program is the shell that looks for hivectl ([`crate::host::command`]), or
/// `flatpak-spawn` inside Flatpak. Both always start, so a missing host
/// program shows as a failed exit with this message on stderr rather than as
/// a spawn error. `may_be` is whether the exit can mean that.
fn host_program_missing(may_be: bool, stderr: &str) -> bool {
    may_be && stderr.contains("No such file or directory")
}

/// Why a hivectl call produced no output.
enum RunError {
    /// The program could not be started.
    Spawn(std::io::Error),
    /// Waiting on or reading from the child failed.
    Io(std::io::Error),
    /// The child ran past the timeout and was killed.
    TimedOut,
}

/// The one way Forager runs hivectl synchronously: stdin closed, output
/// captured, killed once `limit` passes. The call returns within `limit`
/// even when a process hivectl started keeps its output pipes open: once
/// hivectl has exited, the pipes are read for at most `PIPE_GRACE` more,
/// and never past `limit`. Output is not scanned here; see
/// `HivectlClient::run_raw`.
fn run_hivectl(program: &str, args: &[&str], limit: Duration) -> Result<RunOutput, RunError> {
    run_hivectl_with_env(program, args, &[], &[], limit)
}

/// [`run_hivectl`] with `env` and `secrets` added to hivectl's environment.
fn run_hivectl_with_env(
    program: &str,
    args: &[&str],
    env: &[(&str, &str)],
    secrets: &[(String, Secret)],
    limit: Duration,
) -> Result<RunOutput, RunError> {
    let mut command = crate::host::command_with_secrets(program, env, secrets).map_err(RunError::Spawn)?;
    keep_start_place_and_shell_out(&mut command, env, secrets);
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(RunError::Spawn)?;

    // Drain both pipes on their own threads so a child that fills one pipe
    // cannot block while we wait on it.
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());

    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                // Not joined: a process hivectl started may still hold the
                // pipes open. The readers end when it closes them.
                return Err(RunError::TimedOut);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::Io(e));
            }
        }
    };

    // hivectl has exited. Its pipes normally close with it, but a process
    // it started may hold them open; stop reading at the grace period or
    // the deadline, whichever comes first.
    let until = deadline.min(Instant::now() + PIPE_GRACE);
    let text = |reader: Drain| String::from_utf8_lossy(&reader.collect(until)).into_owned();
    Ok(RunOutput {
        status,
        stdout: text(stdout),
        stderr: text(stderr),
    })
}

/// Hive's settings for relays started by hand. Each one changes how a relay
/// judges its quota or how much work it takes, so one set in the shell Forager
/// was started from would defeat Forager's own limits. They are not handed on
/// unless Forager gives them itself (`env`).
const HAND_STARTED_RELAY_ENV: &[&str] = &[
    QUOTA_GUARD_ENV,
    MAX_NEW_TASKS_ENV,
    "HIVE_RELAY_QUOTA_RESERVE_PCT",
    "HIVE_CONTRIBUTOR_QUOTA_HIVE_RESERVES",
    "HIVE_CONTRIBUTOR_QUOTA_PUBLISH",
    "HIVE_CONTRIBUTOR_QUOTA_READING_FILE",
    "HIVE_CONTRIBUTOR_QUOTA_READING_JSON",
    "HIVE_CONTRIBUTOR_QUOTA_UNPROVISIONED",
    "HIVE_CONTRIBUTOR_QUOTA_POOL_DIR",
    "HIVE_CONTRIBUTOR_QUOTA_POOL_ACCOUNT",
    "HIVE_CONTRIBUTOR_QUOTA_MIN_REMAINING_PCT",
    "HIVE_CONTRIBUTOR_QUOTA_WEEKLY_MIN_REMAINING_PCT",
    "HIVE_CONTRIBUTOR_QUOTA_SHORT_MIN_REMAINING_PCT",
    "HIVE_CONTRIBUTOR_QUOTA_SIMPLE_MIN_REMAINING_PCT",
    "HIVE_CONTRIBUTOR_QUOTA_MEDIUM_MIN_REMAINING_PCT",
    "HIVE_CONTRIBUTOR_QUOTA_COMPLEX_MIN_REMAINING_PCT",
    "HIVE_CONTRIBUTOR_QUOTA_UNKNOWN_MIN_REMAINING_PCT",
];

/// `stderr` of a refused version check, with the folder that is behind and how
/// to update it when the person chose that folder's recipe with `HIVE_JUSTFILE`.
fn behind_checkout_hint(stderr: String, justfile: Option<std::ffi::OsString>) -> String {
    let Some(justfile) = justfile.filter(|_| stderr.contains("Version check failed")) else {
        return stderr;
    };
    let justfile = std::path::Path::new(&justfile);
    let folder = justfile.parent().unwrap_or(justfile).display();
    format!(
        "{}\nThe checkout in {folder} (HIVE_JUSTFILE) is behind the newest hive. \
         Update it with `git -C {folder} pull`, or unset HIVE_JUSTFILE to use hivectl's own launcher.",
        stderr.trim_end()
    )
}

/// Make hivectl run the same wherever Forager was started. It looks for hive's
/// relay recipe in its working folder and above, and runs the relay from a
/// checkout it finds there, which has to be the newest. So it starts in the
/// home folder, where it finds none and uses its built-in launcher (a person's
/// own `HIVE_JUSTFILE` still decides). Hive's settings for relays started by
/// hand are not handed on either.
fn keep_start_place_and_shell_out(
    command: &mut Command,
    env: &[(&str, &str)],
    secrets: &[(String, Secret)],
) {
    for name in HAND_STARTED_RELAY_ENV {
        if !env.iter().any(|(given, _)| given == name) && !secrets.iter().any(|(given, _)| given.as_str() == *name) {
            command.env_remove(name);
        }
    }
    // Inside Flatpak the program starts on the host, in its own folder.
    if !crate::host::in_flatpak() {
        let home = std::env::var_os("HOME").filter(|home| std::path::Path::new(home).is_dir());
        command.current_dir(home.unwrap_or_else(|| "/".into()));
    }
}

/// What a host program printed when it ran and exited 0 within
/// `RUNTIME_PROBE_TIMEOUT`: `None` when it failed, did not answer in time
/// or is not installed.
fn host_output(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    run_hivectl(program, args, RUNTIME_PROBE_TIMEOUT)
        .ok()
        .filter(|output| output.status.success())
        .map(|output| output.stdout.into_bytes())
}

/// Refuse a model or effort that must not go into a relay's environment:
/// an empty one, or one with a character hivectl refuses in the model a
/// profile saves (hive's `validateEnvValue`). hivectl does not make that
/// check on a value that comes from the environment, and the relay puts
/// the model into a command line as it is. `field` is `model` or `effort`,
/// for the message.
pub(crate) fn check_relay_env_value(field: &str, value: &str) -> Result<(), HiveError> {
    if value.is_empty() {
        return Err(HiveError::Other(format!(
            "the {field} for this relay start is empty"
        )));
    }
    let refused =
        |c: &char| c.is_ascii_control() || matches!(c, ' ' | '"' | '\'' | '$' | '`' | '\\' | ',');
    match value.chars().find(refused) {
        Some(c) => Err(HiveError::Other(format!(
            "the {field} for this relay start contains {c:?}, which a relay's environment cannot carry"
        ))),
        None => Ok(()),
    }
}

/// Whether Podman is the only runtime on the host that can run a
/// container, asked the way the setup check asks (`container_runtime_with`
/// in the Tauri app's `setup` module): Docker's daemon does not answer,
/// and Podman can map the IDs an image needs. `run` gives what a host
/// command printed when it ran and exited 0.
fn only_podman_runs_containers(run: impl Fn(&str, &[&str]) -> Option<Vec<u8>>) -> bool {
    // `docker info` with a format exits 0 without a daemon and prints an
    // empty line, so an empty answer is no answer.
    let docker_answers = run("docker", &["info", "--format", "{{.ServerVersion}}"])
        .is_some_and(|version| !version.trim_ascii().is_empty());
    if docker_answers {
        return false;
    }
    let podman = run("podman", &["info", "--format", "json"]);
    podman.as_deref().and_then(podman_maps_subordinate_ids) == Some(true)
}

/// A child's pipe being read on a thread of its own. The bytes are shared
/// as they arrive, so what was read can be taken without waiting for the
/// pipe to close.
struct Drain {
    bytes: Arc<Mutex<Vec<u8>>>,
    done: mpsc::Receiver<()>,
}

impl Drain {
    /// The bytes read once the pipe closes, or by `until` if it is still
    /// open then. A reader still running is left to end on its own when
    /// the last holder closes the pipe.
    fn collect(self, until: Instant) -> Vec<u8> {
        let _ = self.done.recv_timeout(until.saturating_duration_since(Instant::now()));
        let mut bytes = self.bytes.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *bytes)
    }
}

/// Read a child's pipe to the end on a thread of its own.
fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> Drain {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let (done_tx, done) = mpsc::channel();
    let sink = Arc::clone(&bytes);
    std::thread::spawn(move || {
        if let Some(mut pipe) = pipe {
            let mut buf = [0u8; 8192];
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => sink
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .extend_from_slice(&buf[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        }
        let _ = done_tx.send(());
    });
    Drain { bytes, done }
}

impl HivectlClient {
    /// Create a client that resolves the executable each time a command runs.
    pub fn lazy(hivectl_path: Option<String>) -> Self {
        Self {
            hivectl_path: auth::hivectl_program(hivectl_path.as_deref()).to_owned(),
            limits: RelayLimits::default(),
            tool_keys: None,
        }
    }

    /// Give the relays this client starts the API keys saved for their tool.
    pub fn with_tool_keys(mut self, keys: Arc<ToolKeys>) -> Self {
        self.tool_keys = Some(keys);
        self
    }

    /// Create a hivectl client and verify that the executable responds.
    pub fn new(hivectl_path: Option<String>) -> Result<Self, HiveError> {
        let client = Self::lazy(hivectl_path);
        let path = &client.hivectl_path;

        // Verify hivectl exists and answers `version`, with `-o json` or,
        // for older versions, without it.
        let probe = |args: &[&str]| {
            run_hivectl(path, args, HIVECTL_TIMEOUT).map_err(|e| {
                HiveError::HivectlNotFound(match e {
                    RunError::Spawn(e) | RunError::Io(e) => format!("{}: {}", path, e),
                    RunError::TimedOut => format!(
                        "{}: 'version' did not answer within {}s",
                        path,
                        HIVECTL_TIMEOUT.as_secs()
                    ),
                })
            })
        };

        if !probe(&["version", "-o", "json"])?.status.success() {
            let output = probe(&["version"])?;
            if !output.status.success() {
                return Err(HiveError::HivectlNotFound(format!(
                    "hivectl 'version' command failed: {}",
                    output.stderr
                )));
            }
        }

        Ok(client)
    }

    /// Run a hivectl command with `-o json` and parse its reply. hivectl
    /// prints the object itself (`{"schema": "hive.version/v1", …}`); a
    /// `{"success": …, "data": …}` wrapper is accepted as a fallback.
    fn run_json<T: serde::de::DeserializeOwned>(&self, args: &[&str]) -> Result<T, HiveError> {
        let mut json_args = args.to_vec();
        json_args.extend(["-o", "json"]);
        let stdout = self.run_raw(&json_args)?;
        let command = format!("hivectl {}", args.join(" "));
        let payload = reply_payload(&stdout, &command)?;
        serde_json::from_value(payload)
            .map_err(|e| HiveError::JsonParseFailed(format!("{command}: {e}: {stdout}")))
    }

    /// Run a hivectl command and return its stdout, failing on a non-zero
    /// exit, a timeout, or output carrying a token. stderr is returned in
    /// the error for the contributor to read. Tokens are never passed on
    /// the command line.
    fn run_raw(&self, args: &[&str]) -> Result<String, HiveError> {
        self.run_raw_within(HIVECTL_TIMEOUT, args)
    }

    /// [`Self::run_raw`] with a call-specific `limit`.
    fn run_raw_within(&self, limit: Duration, args: &[&str]) -> Result<String, HiveError> {
        self.run_raw_with_env(limit, args, &[], &[])
    }

    /// [`Self::run_raw_within`] with `env` and `secrets` added to hivectl's
    /// environment. A secret hivectl prints is hidden in what is returned.
    fn run_raw_with_env(
        &self,
        limit: Duration,
        args: &[&str],
        env: &[(&str, &str)],
        secrets: &[(String, Secret)],
    ) -> Result<String, HiveError> {
        let command = || format!("hivectl {}", args.join(" "));
        let output = match run_hivectl_with_env(&self.hivectl_path, args, env, secrets, limit) {
            Ok(output) => RunOutput {
                status: output.status,
                stdout: hide(output.stdout, secrets),
                stderr: hide(output.stderr, secrets),
            },
            Err(RunError::Spawn(e)) => {
                let details = format!("{}: {e}", self.hivectl_path);
                return Err(if e.kind() == std::io::ErrorKind::NotFound {
                    HiveError::HivectlNotFound(details)
                } else {
                    HiveError::Io(details)
                });
            }
            Err(RunError::Io(e)) => return Err(HiveError::Io(e.to_string())),
            Err(RunError::TimedOut) => {
                return Err(HiveError::HivectlFailed {
                    command: command(),
                    code: -1,
                    stderr: format!("timed out after {}s", limit.as_secs()),
                });
            }
        };

        if contains_token(&output.stdout) || contains_token(&output.stderr) {
            return Err(HiveError::TokenLeaked);
        }

        if !output.status.success() {
            let may_be = crate::host::in_flatpak() || output.status.code() == Some(127);
            if host_program_missing(may_be, &output.stderr) {
                return Err(HiveError::HivectlNotFound(format!(
                    "{}: {}",
                    self.hivectl_path,
                    output.stderr.trim()
                )));
            }
            return Err(HiveError::HivectlFailed {
                command: command(),
                code: output.status.code().unwrap_or(-1),
                stderr: behind_checkout_hint(output.stderr, std::env::var_os("HIVE_JUSTFILE")),
            });
        }
        Ok(output.stdout)
    }

    /// Run a hivectl command that changes state, where only success matters.
    fn run_checked(&self, args: &[&str]) -> Result<(), HiveError> {
        self.run_raw(args).map(|_| ())
    }

    /// [`Self::run_checked`] with a call-specific `limit`.
    fn run_checked_within(&self, limit: Duration, args: &[&str]) -> Result<(), HiveError> {
        self.run_raw_within(limit, args).map(|_| ())
    }

    /// hivectl refuses a backend it has not checked on this machine, which
    /// joining a hive does not do, so ask for that check first, before a
    /// backend is handed to hivectl. It looks for the tool's program on this
    /// computer, also for a tool that runs only in the relay's container. That
    /// program can have another name than the backend, so hivectl's words name
    /// it. Any other failure is not reported here: the command that follows
    /// says why it refuses, and an older hivectl may not have the command.
    /// Answers the program it did not find, when it did not.
    fn missing_backend_program(&self, backend: &str) -> Option<String> {
        let Err(HiveError::HivectlFailed { stderr, .. }) =
            self.run_checked(&["backends", "check", backend, "-o", "json"])
        else {
            return None;
        };
        stderr
            .split_once(" not found on PATH")
            .map(|(before, _)| before.split_whitespace().last().unwrap_or(backend).to_string())
    }

    /// [`Self::run_checked_within`] with `env` and `secrets` added to
    /// hivectl's environment.
    fn run_checked_with_env(
        &self,
        limit: Duration,
        args: &[&str],
        env: &[(&str, &str)],
        secrets: &[(String, Secret)],
    ) -> Result<(), HiveError> {
        self.run_raw_with_env(limit, args, env, secrets).map(|_| ())
    }

    /// [`Hive::relay_start`] with the host's container runtimes given, for
    /// tests. `runtime_chosen` is whether `HIVE_CONTAINER_RUNTIME` is set
    /// in Forager's own environment. `run` gives what a host command
    /// printed when it ran and exited 0.
    #[allow(clippy::too_many_arguments)]
    fn relay_start_on_host(
        &self,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
        model: Option<RelayModel<'_>>,
        max_new_tasks: Option<u32>,
        runtime_chosen: bool,
        run: impl Fn(&str, &[&str]) -> Option<Vec<u8>>,
    ) -> Result<(), HiveError> {
        let limits = (RELAY_START_TIMEOUT, RELAY_START_WAIT);
        self.relay_start_within(
            limits,
            profile,
            reserve_percent,
            role,
            tool,
            model,
            max_new_tasks,
            runtime_chosen,
            run,
            &mut |ask| ask(),
        )
    }

    /// [`Self::relay_start_on_host`] with the time the call may take, and the
    /// `--wait` it passes. `repeat` is given the call and says how often it is
    /// made; what it hands on is read once, before the first.
    #[allow(clippy::too_many_arguments)]
    fn relay_start_within(
        &self,
        (limit, wait): (Duration, &str),
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
        model: Option<RelayModel<'_>>,
        max_new_tasks: Option<u32>,
        runtime_chosen: bool,
        run: impl Fn(&str, &[&str]) -> Option<Vec<u8>>,
        repeat: Repeat<'_>,
    ) -> Result<(), HiveError> {
        // docs/hive-changes/hivectl-relay-control.md: the relay holds new
        // work itself once quota left falls to the reserve. Until hivectl
        // prints its `hive.result/v1` object, exit code 0 is success and the
        // stderr text explains a refusal.
        //
        // The role is not an argument: the relay reads it from its
        // environment, and hivectl hands the variable on to the relay it
        // launches. Without a role no role is added.
        let mut env = Vec::from_iter(role.map(|role| (AGENT_ROLE_ENV, role)));
        // The model and effort go the same way, with the AI tool they are
        // for. They are checked first, so a refused one starts nothing.
        // Without them none of the three is added, except that a tool other
        // than hivectl's default always has to be named.
        if model.is_some() || tool != crate::join::DEFAULT_TOOL {
            env.push((AGENT_BACKEND_ENV, crate::tools::backend_of(tool)));
        }
        if tool == crate::join::AGY_TOOL {
            env.push((AGY_PERSIST_AUTH_ENV, "1"));
        }
        let max_new_tasks = max_new_tasks.map(|tasks| tasks.to_string());
        let model = model.filter(|_| !crate::tools::chooses_model(tool));
        if let Some(RelayModel { model, effort }) = model {
            check_relay_env_value("model", model)?;
            check_relay_env_value("effort", effort)?;
            env.push((AGENT_MODEL_ENV, model));
            match crate::tools::backend_of(tool) {
                "goose" => env.push((GOOSE_MODEL_ENV, model)),
                "openhands" => env.push((OPENHANDS_MODEL_ENV, model)),
                _ => {}
            }
            env.push((AGENT_EFFORT_ENV, crate::tools::effort_for(tool, effort)));
        }
        // hivectl hands on what the service's own environment has for these two:
        // it is not what the contributor set up for the relay, so it is emptied.
        match crate::tools::backend_of(tool) {
            "bob" => env.push((OLD_BOB_KEY_ENV, "")),
            "openhands" => env.extend(OPENHANDS_OTHER_ENV.map(|name| (name, ""))),
            _ => {}
        }
        // Without a chosen limit none is added, so hivectl's own applies.
        let memory = self.limits.memory_gb.map(|gb| format!("{gb}g"));
        let cpus = self.limits.cpus.map(|cpus| cpus.to_string());
        env.extend(memory.as_deref().map(|memory| (CONTAINER_MEMORY_ENV, memory)));
        env.extend(cpus.as_deref().map(|cpus| (CONTAINER_CPUS_ENV, cpus)));
        if let Some(minimum) = crate::tools::min_hivectl(tool) {
            self.refuse_an_older_hivectl("this AI tool", minimum)?;
        }
        let listed = self.refuse_another_saved_tool(profile, tool)?;
        // Without a reading to judge, the relay would hold every task, or
        // work with no bound at all. `off` switches a spending cap off too,
        // and a relay with one works without a reading by itself.
        if !crate::tools::usage_is_readable(tool) {
            if has_spending_cap(&listed, profile) {
                self.refuse_an_older_hivectl("this relay has a monthly spending cap, which", CAP_HIVECTL)?;
            } else {
                env.push((QUOTA_GUARD_ENV, "off"));
            }
            env.extend(max_new_tasks.as_deref().map(|tasks| (MAX_NEW_TASKS_ENV, tasks)));
        }
        // hivectl hands these on to the relay's container by name. They are
        // read for each start, so a key changed since is the one used.
        let (secrets, saved_address) = match &self.tool_keys {
            Some(keys) => keys.for_start(tool).map_err(|e| HiveError::HivectlFailed {
                command: "hivectl relay start".to_string(),
                code: 1,
                stderr: format!("Error: {e}"),
            })?,
            None => (Vec::new(), None),
        };
        let bearer = secrets.iter().any(|(saved, _)| saved == crate::tools::BEARER_KEY);
        if crate::tools::optional_key(tool).is_some() && secrets.is_empty() {
            env.push((API_KEY_ENV, NO_KEY));
        }
        // hivectl hands both variables on. The one without a key of Forager's is
        // emptied: a key in the service's own environment is for another server.
        if crate::tools::backend_of(tool) == "litellm" {
            env.push((if bearer { API_KEY_ENV } else { crate::tools::BEARER_KEY }, ""));
            env.push((OWN_SERVER_KEY_ENV, ""));
        }
        if let Some(address) = crate::tools::fixed_address(tool).or(saved_address.as_deref()) {
            env.push((TOOL_ADDRESS_ENV, address));
        }
        // hivectl picks Docker whenever a `docker` program is installed.
        // Where Docker's daemon does not answer and Podman can run
        // containers, that start fails on a host whose setup check passed,
        // so Forager names Podman. Where Docker answers, or the
        // contributor set the variable, hivectl's choice is left alone.
        if !runtime_chosen && only_podman_runs_containers(run) {
            env.push((CONTAINER_RUNTIME_ENV, "podman"));
        }
        repeat(&|| {
            self.run_checked_with_env(
                limit,
                &[
                    "relay",
                    "start",
                    profile,
                    "--quota-reserve",
                    &reserve_percent.to_string(),
                    "--wait",
                    wait,
                    "-o",
                    "json",
                ],
                &env,
                &secrets,
            )
        })
    }
}

impl HivectlClient {
    /// Refuse to start `what` with a hivectl from before `minimum`. One that
    /// does not say its release, such as one built from source, is asked.
    fn refuse_an_older_hivectl(&self, what: &str, minimum: &str) -> Result<(), HiveError> {
        let version: Value = self.run_json(&["version"]).unwrap_or_default();
        let found = version.get("hivectl_version").and_then(Value::as_str).unwrap_or_default();
        let released = compare_versions(found, "0.0.0").is_some_and(Ordering::is_gt);
        if !released || version_at_least(found, minimum) {
            return Ok(());
        }
        Err(HiveError::HivectlFailed {
            command: "hivectl relay start".to_string(),
            code: 1,
            stderr: format!(
                "Error: {what} needs hivectl {minimum} or newer, and this computer has {found}. Update hivectl, then start again"
            ),
        })
    }

    /// Refuse to start `profile` with `tool` when hivectl has another AI
    /// tool saved for it. The saved one would win over the one Forager gives,
    /// and the relay would run a tool the contributor did not agree to.
    /// Claude Code is hivectl's default, so it still starts when the list
    /// cannot be read. Gives the list.
    fn refuse_another_saved_tool(&self, profile: &str, tool: &str) -> Result<Value, HiveError> {
        let args = ["hives", "list"];
        let listed: Value = match self.run_json(&args) {
            Ok(listed) => listed,
            Err(e) if tool == crate::join::DEFAULT_TOOL => {
                tracing::warn!("could not read which AI tool hivectl has saved: {e}");
                return Ok(Value::Null);
            }
            Err(e) => return Err(e),
        };
        let rows = listed.get("hives").unwrap_or(&listed);
        let row_of = |name: &str| {
            let mut rows = rows.as_array().into_iter().flatten();
            rows.find(|row| row.get("name").and_then(Value::as_str) == Some(name))
        };
        // A copy has the tool of its relay. A hive's name can end as a copy's does.
        let relay = crate::settings::copy_of(profile).map_or(profile, |(relay, _)| relay);
        let (profile, row) = match row_of(profile) {
            Some(row) => (profile, Some(row)),
            None => (relay, row_of(relay)),
        };
        let saved = row
            .and_then(|row| row.get("backend")?.as_str())
            .unwrap_or_default();
        if saved.is_empty() || saved == crate::tools::backend_of(tool) {
            return Ok(listed);
        }
        let fix = if crate::tools::find(saved).is_some() {
            format!("Choose {saved} in Forager, or add the hive again without a tool")
        } else {
            "Add the hive again without a tool".to_string()
        };
        Err(HiveError::HivectlFailed {
            command: "hivectl relay start".to_string(),
            code: 1,
            stderr: format!(
                "Error: hivectl has the AI tool {saved} saved for {profile}, so it cannot run {tool}. {fix}"
            ),
        })
    }
}

impl Hive for HivectlClient {
    fn tool_keys(&self) -> Option<Arc<ToolKeys>> {
        self.tool_keys.clone()
    }

    fn key_credit(&self, tool: &str) -> Option<openrouter::KeyCredit> {
        if tool != openrouter::TOOL {
            return None;
        }
        // A key that cannot be read is what the start itself says.
        let (_, key) = self.tool_keys.as_ref()?.load(tool).ok()?.into_iter().next()?;
        openrouter::key_credit(&key)
    }

    fn capabilities(&self) -> Result<Capabilities, HiveError> {
        // `hivectl version -o json` prints a bare `hive.version/v1` object.
        let version: Value = self.run_json(&["version"])?;

        let hivectl_version = version
            .get("hivectl_version")
            .or_else(|| version.get("version"))
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();

        // Check minimum version. A hivectl built from source has no release
        // version: it reports `(devel)`, which cannot be read as numbers, or
        // Go's `v0.0.0-<date>-<commit>`, which reads as 0.0.0. Neither is
        // refused here: the capabilities document below says what it can do.
        let released = compare_versions(&hivectl_version, "0.0.0").is_some_and(Ordering::is_gt);
        if released && !version_at_least(&hivectl_version, MIN_HIVECTL_VERSION) {
            return Err(HiveError::HivectlTooOld {
                found: hivectl_version.clone(),
                minimum: MIN_HIVECTL_VERSION.to_string(),
            });
        }

        // `hivectl capabilities -o json` prints a bare `hive.capabilities/v1`
        // object whose `features` are dotted names (`relay.start`,
        // `github.sign_in_stdin`, …). hivectl has no command for the hive's
        // own capabilities (`hive` is an alias of `hives`), so those stay
        // unset here.
        let report: Value = self.run_json(&["capabilities"])?;
        Ok(parse_capabilities(&report))
    }

    fn hubs_hives(&self, hub: &str) -> Result<Vec<HiveListing>, HiveError> {
        // hivectl has no command that prints a hub's hives; it reads the
        // hub's public registry itself (`DiscoverHubHives`), so Forager does
        // the same: no credentials, no redirects.
        http::block_on_http(hub, |client| async move { client.hubs_hives().await }).map_err(|e| {
            match e {
                HiveError::HttpFailed(text) if text.starts_with("HTTP 404") => HiveError::HttpFailed(format!(
                    "{hub} does not list hives (GET /api/registry and GET /api/hives answered 404); enter the address of a hub that does"
                )),
                other => other,
            }
        })
    }

    fn check_model(
        &self,
        hive: &str,
        tool: &str,
        model: &str,
        effort: &str,
    ) -> Result<Admission, HiveError> {
        // hivectl has no command for this either: ask the joined hive's own
        // `GET /api/contribute/check`, as hivectl's `CheckAdmission` does.
        let profile = self
            .joined_hives()?
            .into_iter()
            .find(|j| j.name == hive)
            .ok_or_else(|| HiveError::Other(format!("{hive} is not one of your hives in hivectl")))?;
        let tool = crate::tools::backend_of(tool);
        let (tool, model, effort) = (tool.to_string(), model.to_string(), effort.to_string());
        http::block_on_hive(&profile.hub, move |client| async move {
            client.check_model(&tool, &model, &effort).await
        })
    }

    fn check_models(
        &self,
        hive: &str,
        tool: &str,
        models: &[&str],
        effort: &str,
    ) -> Result<Vec<Option<bool>>, HiveError> {
        // As in `check_model`, but hivectl is asked for the hive's address
        // once and the hive is asked about every model at the same time.
        let profile = self
            .joined_hives()?
            .into_iter()
            .find(|j| j.name == hive)
            .ok_or_else(|| HiveError::Other(format!("{hive} is not one of your hives in hivectl")))?;
        let models: Vec<String> = models.iter().map(|m| m.to_string()).collect();
        let tool = crate::tools::backend_of(tool);
        let (tool, effort) = (tool.to_string(), effort.to_string());
        http::block_on_hive(&profile.hub, move |client| async move {
            Ok(client.check_models(&tool, &models, &effort, MODEL_ANSWER_LIMIT).await)
        })
    }

    fn join(&self, hub: &str, hive: &str) -> Result<HiveRef, HiveError> {
        // `hives add` registers with the hive and saves the profile in
        // hivectl's own store. Until it prints a JSON result
        // (docs/hive-changes/hivectl-json-and-capabilities.md), exit code 0
        // is success; the caller reads `hives list` back to confirm.
        // A hive that refuses the registration because access has not been
        // granted yet is waiting for its owner, not failing.
        let add = ["hives", "add", hive, "--hub", hub];
        let added = self.run_raw_with_env(HIVECTL_TIMEOUT, &add, &REGISTERING_CLIENT, &[]);
        added.map(|_| ()).map_err(|e| match e {
            HiveError::HivectlFailed { stderr, .. } if access_not_granted(&stderr) => HiveError::AccessPending {
                hive: hive.to_string(),
            },
            other => other,
        })?;

        Ok(HiveRef {
            hub_url: hub.to_string(),
            hive_name: hive.to_string(),
            description: None,
            open_work_count: 0,
        })
    }

    fn joined_hives(&self) -> Result<Vec<JoinedHive>, HiveError> {
        match self.run_raw(&["hives", "list", "-o", "json"]) {
            Ok(stdout) => parse_joined_hives(&stdout),
            // With no profiles yet, hivectl says so and exits 1 rather than
            // printing an empty list.
            Err(HiveError::HivectlFailed { stderr, .. }) if no_hives_yet(&stderr) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    fn hive_version(&self, hive: &str) -> Result<Option<String>, HiveError> {
        // The hive's version comes from the hive itself, not hivectl: there
        // is no `hivectl hive …` command (`hive` is an alias of `hives`), so
        // ask the hive's public `GET /api/contribute/status`, whose
        // `api_version` is the contributor protocol version it serves.
        // `hive` is what a relay is started as: a hive's name, or the name
        // of a relay saved for a hive, which hivectl reads in any case.
        let hives = self.joined_hives()?;
        // A copy belongs to the hive of its relay.
        let hive = if hives.iter().any(|j| j.name == hive) {
            hive
        } else {
            crate::settings::copy_of(hive).map_or(hive, |(relay, _)| relay)
        };
        let is_relay_of = |j: &&JoinedHive| j.relays.iter().any(|r| r.eq_ignore_ascii_case(hive));
        let profile = hives
            .iter()
            .find(|j| j.name == hive)
            .or_else(|| hives.iter().find(is_relay_of))
            .ok_or_else(|| HiveError::Other(format!("{hive} is not one of your hives in hivectl")))?;
        http::block_on_hive(&profile.hub, |client| async move {
            client.hive_api_version().await
        })
    }

    fn with_limits(&self, limits: RelayLimits) -> Option<Arc<dyn Hive>> {
        Some(Arc::new(Self {
            hivectl_path: self.hivectl_path.clone(),
            limits,
            tool_keys: self.tool_keys.clone(),
        }))
    }

    fn relay_start(
        &self,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        model: Option<RelayModel<'_>>,
    ) -> Result<(), HiveError> {
        self.relay_start_with_tool(profile, reserve_percent, role, crate::join::DEFAULT_TOOL, model, None)
    }

    fn relay_start_with_tool(
        &self,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
        model: Option<RelayModel<'_>>,
        max_new_tasks: Option<u32>,
    ) -> Result<(), HiveError> {
        self.relay_start_on_host(
            profile,
            reserve_percent,
            role,
            tool,
            model,
            max_new_tasks,
            runtime_chosen(),
            host_output,
        )
    }

    fn relay_start_step(
        &self,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
        model: Option<RelayModel<'_>>,
        max_new_tasks: Option<u32>,
    ) -> Result<(), HiveError> {
        let once: Repeat<'_> = &mut |ask| ask();
        self.relay_start_steps(profile, reserve_percent, role, tool, model, max_new_tasks, once)
    }

    fn relay_start_steps(
        &self,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
        model: Option<RelayModel<'_>>,
        max_new_tasks: Option<u32>,
        repeat: Repeat<'_>,
    ) -> Result<(), HiveError> {
        self.relay_start_within(
            (RELAY_START_STEP_TIMEOUT, RELAY_START_STEP_WAIT),
            profile,
            reserve_percent,
            role,
            tool,
            model,
            max_new_tasks,
            runtime_chosen(),
            host_output,
            repeat,
        )
    }

    fn relay_status(&self, name: &str) -> Result<RelayStatus, HiveError> {
        // `hivectl relay status <name> -o json` prints the bare
        // `hive.relay.status/v1` object.
        let data: Value = self.run_json(&["relay", "status", name])?;
        Ok(parse_relay_status(&data))
    }

    fn image_pull(&self, name: &str) -> Option<ImagePull> {
        let status: Value = self.run_json(&["relay", "status", name]).ok()?;
        let progress = status.get("image_pull")?.get("progress")?;
        let bytes = |key: &str| progress.get(key).and_then(Value::as_u64);
        let (done, total) = (bytes("bytes_done")?, bytes("bytes_total")?);
        (total > 0).then(|| ImagePull { done: done.min(total), total })
    }

    fn relay_pause(&self, name: &str) -> Result<(), HiveError> {
        // The pause answers once the agent has stopped, which the contract
        // targets within ten seconds; past the limit the agent was not
        // stopped, so the pause is reported as failed rather than faked.
        self.run_checked_within(RELAY_PAUSE_TIMEOUT, &["relay", "pause", name, "-o", "json"])
    }

    fn relay_resume(&self, name: &str) -> Result<(), HiveError> {
        self.run_checked(&["relay", "resume", name, "-o", "json"])
    }

    fn relay_drain(&self, name: &str) -> Result<(), HiveError> {
        self.run_checked(&["relay", "drain", name, "-o", "json"])
    }

    fn relay_intake(&self, name: &str, stop: bool) -> Result<(), HiveError> {
        let verb = if stop { "--stop" } else { "--resume" };
        self.run_checked(&["relay", "intake", name, verb, "-o", "json"])
    }

    fn relay_hand_back(&self, name: &str) -> Result<(), HiveError> {
        self.run_checked(&["relay", "hand-back", name, "-o", "json"])
    }

    fn relay_stop(&self, name: &str) -> Result<(), HiveError> {
        // Without `--only` hivectl stops the copies of the relay too. An older
        // one has neither copies nor the flag.
        match self.run_checked(&["relay", "stop", name, "--only", "-o", "json"]) {
            Err(HiveError::HivectlFailed { stderr, .. }) if stderr.contains("unknown flag") => {
                self.run_checked(&["relay", "stop", name, "-o", "json"])
            }
            done => done,
        }
    }

    fn hive_add_relay(
        &self,
        hive: &str,
        name: &str,
        tool: &str,
        model: RelayModel<'_>,
    ) -> Result<(), HiveError> {
        // `hives add <hive> --relay <name>` saves a second, named relay for
        // a hive that is already joined, the way `hives add <hive> --hub
        // <url>` saves the hive itself. Until it prints a JSON result, exit
        // code 0 is success. Nothing reads `hives list` back here; a name that
        // was not saved is caught at start time by `named_start_refusal`.
        // hivectl refuses a relay without a backend and, for now, one without
        // a model, also for a tool that is given none.
        // It also refuses one whose backend it has not checked on this
        // machine, so ask for that check first.
        let backend = crate::tools::backend_of(tool);
        if let Some(program) = self.missing_backend_program(backend) {
            return Err(HiveError::Other(format!(
                "hivectl adds a relay only for an AI tool that is installed on this computer, and it did not find {program}. Install it, then add the relay again"
            )));
        }
        // The registration environment names Forager here too.
        let mut add = vec!["hives", "add", hive, "--relay", name, "--backend", backend];
        let without_model = crate::tools::chooses_model(tool);
        if !without_model {
            let effort = crate::tools::effort_for(tool, model.effort);
            add.extend(["--model", model.model, "--effort", effort]);
        }
        match self.run_raw_with_env(HIVECTL_TIMEOUT, &add, &REGISTERING_CLIENT, &[]) {
            Err(HiveError::HivectlFailed { stderr, .. })
                if without_model && stderr.contains("needs a model") =>
            {
                Err(HiveError::Other(
                    "this AI tool chooses its model itself, and this hivectl cannot save a relay without a model. A newer hivectl may be able to. Until then, lend the tool with the hive's own relay, on the Hives page".to_string(),
                ))
            }
            done => done.map(|_| ()),
        }
    }

    fn hive_set_ai_tool(&self, name: &str, tool: Option<&str>) -> Result<(), HiveError> {
        self.set_profile_tool(name, tool)
    }

    fn hive_edit_relay(
        &self,
        name: &str,
        tool: &str,
        model: RelayModel<'_>,
    ) -> Result<(), HiveError> {
        let effort = crate::tools::effort_for(tool, model.effort);
        let edit =
            ["hives", "relay", "edit", name, "--model", model.model, "--effort", effort, "-o", "json"];
        match self.run_checked(&edit) {
            // hivectl has the command since 6.268: an older one answers that
            // it does not know it, or a flag of it.
            Err(HiveError::HivectlFailed { stderr, .. })
                if stderr.contains("unknown flag") || stderr.contains("unknown command") =>
            {
                Err(HiveError::Other(
                    "this hivectl cannot change the model of a saved relay. Update hivectl, or remove the relay and add it again".to_string(),
                ))
            }
            done => done,
        }
    }

    fn hive_remove_relay(&self, name: &str) -> Result<(), HiveError> {
        // `--yes`: hivectl asks for confirmation otherwise, and Forager
        // runs it with null stdin, so the prompt would read EOF and leave
        // the relay saved while the removal still reported success.
        self.run_checked(&["hives", "remove", name, "--yes", "-o", "json"])
    }

    fn github_sign_in(&self, token: &str) -> Result<(), HiveError> {
        auth::store_github_sign_in(crate::host::command(&self.hivectl_path), token)
            .inspect_err(|e| crate::signin::log_failure("GitHub", e))
    }
}

/// The payload of a hivectl JSON reply: the object hivectl prints itself,
/// or the `data` of a `{"success": …, "data": …}` wrapper (the shape an
/// earlier stand-in used) when the reply carries one.
fn reply_payload(stdout: &str, command: &str) -> Result<Value, HiveError> {
    let value: Value = serde_json::from_str(stdout.trim())
        .map_err(|e| HiveError::JsonParseFailed(format!("{command}: {e}: {stdout}")))?;
    if value.get("success").is_some() {
        if value.get("success").and_then(Value::as_bool) == Some(true) {
            if let Some(data) = value.get("data") {
                return Ok(data.clone());
            }
        }
        let error = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("hivectl reported failure");
        return Err(HiveError::HivectlFailed {
            command: command.to_string(),
            code: 0,
            stderr: error.to_string(),
        });
    }
    Ok(value)
}

/// Read [`Capabilities`] from the bare `hive.capabilities/v1` object
/// `hivectl capabilities -o json` prints. Feature names are dotted
/// (`relay.start`, `github.sign_in_stdin`, `profiles.preserve_unknown`,
/// `ai_login.claude`, …) per docs/hive-changes/hivectl-json-and-capabilities.md.
pub fn parse_capabilities(report: &Value) -> Capabilities {
    let features: Vec<String> = report
        .get("features")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let has = |feature: &str| features.iter().any(|f| f == feature);

    let mut capabilities = Capabilities::default();
    // Both commands just answered a versioned JSON object, so this hivectl
    // has them, and their replies are machine-readable.
    capabilities.hivectl_version_caps = true;
    capabilities.hivectl_json_output = report.get("features").is_some();

    // The relay verbs Forager drives. `relay.start` is the one the doc
    // promises to advertise when the group lands; a hivectl without it
    // cannot start a relay, so Start refuses with a missing-feature reason.
    capabilities.hivectl_relay_control = has("relay.start");
    // Pausing is its own dotted name: a hivectl that starts and stops
    // relays may still be too old to freeze a task's agent, and a pause it
    // cannot make must be refused, not faked.
    capabilities.hivectl_relay_pause = has("relay.pause");
    capabilities.hivectl_relay_copies = has("relay.copies");
    capabilities.hivectl_set_ai_tool = has("hives.set_ai_tool");
    capabilities.hivectl_relay_intake = has("relay.intake");
    capabilities.hivectl_github_signin = has("github.sign_in_stdin");
    capabilities.profiles_schema_policy = has("profiles.preserve_unknown");
    // hivectl always lists `ai_login.claude`; whether it can run here (the
    // claude CLI is on PATH) is in the separate `feature_availability` report.
    let availability: Vec<auth::FeatureAvailability> = report
        .get("feature_availability")
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default();
    capabilities.claude_signin_in_container = has("ai_login.claude")
        && !auth::reported_unavailable(&availability, "ai_login.claude");
    // No dotted name is documented for relays in `hives list` yet; the
    // legacy name is kept so a stand-in can still advertise it.
    capabilities.hivectl_relays_in_list = has("relays-in-list");

    capabilities
}

/// Parse the `data` of `hivectl relay status -o json`. Accepts the field
/// names of the documented status object (`state`, `reason`, `task`, an
/// isolation object) as well as the earlier flat ones (`status`,
/// `idle_reason`, `current_task`, an isolation string).
pub fn parse_relay_status(data: &Value) -> RelayStatus {
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_string);
    let first = |keys: &[&str]| keys.iter().find_map(|key| text(data.get(*key)));

    let readiness = data
        .get("readiness")
        .and_then(Value::as_object)
        .map(|obj| {
            obj.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                .collect()
        })
        .unwrap_or_default();

    let relay_task = |task: &Value| {
        let field = |keys: &[&str]| keys.iter().find_map(|key| text(task.get(*key))).unwrap_or_default();
        let issue_or_pr = match task.get("number").and_then(Value::as_u64) {
            Some(number) => format!("#{number}"),
            None => field(&["issue_or_pr"]),
        };
        RelayTask {
            repository: field(&["repository", "repo"]),
            issue_or_pr,
            started_at: field(&["started_at"]),
            hold_deadline: text(task.get("hold_deadline")),
        }
    };
    let current_task = ["current_task", "task"]
        .iter()
        .find_map(|key| data.get(*key).filter(|task| task.is_object()))
        .map(relay_task);
    // hivectl lists the current task here too, as `primary`.
    let beside = data.get("tasks").and_then(Value::as_array).into_iter().flatten();
    let beside = beside
        .filter(|task| task.get("state").and_then(Value::as_str) == Some("running"))
        .filter_map(|task| {
            let kind = match task.get("role")?.as_str()? {
                "parallel_fix" => BesideKind::Repair,
                "review_round" => BesideKind::Review,
                _ => return None,
            };
            Some((kind, relay_task(task)))
        })
        .collect();

    let quota = data
        .get("quota")
        .filter(|v| v.is_object())
        .and_then(|v| serde_json::from_value::<RelayQuota>(v.clone()).ok());

    // hivectl calls it a batch. A relay without a limit has none, or one of 0
    // when it takes no new task at all.
    let tasks = data.get("batch").and_then(|batch| {
        let number = |key: &str| u32::try_from(batch.get(key)?.as_u64()?).ok();
        Some(TaskCount {
            taken: number("new_tasks")?,
            limit: number("effective_max_new_tasks").filter(|limit| *limit > 0)?,
            done: batch.get("fix_only")?.as_bool()?,
        })
    });

    // hivectl calls a relay stopped until its container runs. Only the process
    // that starts it says that it will.
    let status = first(&["state", "status"]).unwrap_or_else(|| "unknown".to_string());
    let supervisor = data.pointer("/supervisor/state").and_then(Value::as_str);
    let starts = status == "stopped" && supervisor == Some("running");

    RelayStatus {
        hive: first(&["hive"]).unwrap_or_default(),
        status,
        readiness,
        idle_reason: first(&["reason", "idle_reason"])
            .or_else(|| starts.then(|| STILL_STARTING.to_string())),
        login: first(&["login"]),
        current_task,
        isolation: data.get("isolation").and_then(isolation_text),
        version: first(&["version"]),
        quota,
        tasks,
        beside,
        intake_stopped: data.pointer("/intake/all").and_then(Value::as_bool) == Some(true),
    }
}

/// The isolation a relay reports, as one word for the runtime: the string
/// itself, or the object's `runtime` (`krun` when it runs in a microVM).
fn isolation_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Object(obj) => {
            let microvm = obj.get("isolation_class").and_then(Value::as_str) == Some("microvm-krun")
                || obj.get("mode").and_then(Value::as_str) == Some("krun");
            if microvm {
                return Some("krun".to_string());
            }
            obj.get("runtime").and_then(Value::as_str).map(str::to_string)
        }
        _ => None,
    }
}

/// Whether the contributor chose the container runtime. An empty value is no
/// choice: hivectl reads it as not set.
fn runtime_chosen() -> bool {
    std::env::var_os(CONTAINER_RUNTIME_ENV).is_some_and(|runtime| !runtime.is_empty())
}

/// Whether `hivectl relay start` failed only because its `--wait` ran out:
/// the relay is still being started, and another `relay start` goes on
/// waiting for it (hive's `waitRelayStarted`). `Some(true)` when what holds it
/// up is the download of its container image: hive's launcher prints `Pulling
/// <image>` before it, and its next line only afterwards.
pub fn still_starting(stderr: &str) -> Option<bool> {
    if !stderr.contains("its supervisor is still starting it") {
        return None;
    }
    let last = stderr.lines().rev().map(str::trim).find(|line| !line.is_empty());
    Some(last.is_some_and(|line| line.starts_with("Pulling ")))
}

/// Whether hivectl's error says it has no hive profiles yet.
pub fn no_hives_yet(stderr: &str) -> bool {
    stderr.contains("no hives configured yet")
}

/// Whether `hivectl hives add` failed because the hive refused to register
/// a contributor it has not granted access to. hivectl reports a refused
/// registration as `register with <hub> returned HTTP <status>: <body>`;
/// 401 and 403 mean no access yet, except for a revoked account, which is a
/// refusal the contributor cannot wait out.
pub fn access_not_granted(stderr: &str) -> bool {
    let refused = stderr.contains("returned HTTP 401") || stderr.contains("returned HTTP 403");
    refused && !stderr.to_ascii_lowercase().contains("revoked")
}

/// Whether `hivectl relay start` failed because the hive refused the agent
/// role the relay asked for, and if so why and for which role. The relay
/// prints the hive's refusal as `Authentication with <hub> failed:
/// <reason>` and exits; hivectl prints the end of the relay's launch log,
/// so the reason can be on any line. The sentences are the ones hive's
/// role admission writes. The role is the one the hive names (`agent role
/// "reviewer"`), when it names one.
pub fn role_refusal(stderr: &str) -> Option<(RoleRefusal, Option<String>)> {
    stderr.lines().rev().find_map(|line| {
        let says = |text: &str| line.contains(text);
        let why = if says("max_runners limit") {
            RoleRefusal::RunnerCap
        } else if says("has no grant to run agent role") || says("requires an operator grant") {
            RoleRefusal::NoGrant
        } else if says("is not enabled for contributor delegation")
            || says("is not permitted to be run by a Clanker")
        {
            RoleRefusal::NotAllowed
        } else if says("cannot claim agent role") {
            RoleRefusal::TrustTooLow
        } else if says("unknown agent role")
            || says("is not configured on this hive")
            || says("is never runnable by a Clanker")
            || says("is not delegatable")
            || (says("agent role ") && says(" is disabled"))
        {
            RoleRefusal::UnknownRole
        } else {
            return None;
        };
        let named = line
            .split_once("agent role \"")
            .and_then(|(_, rest)| rest.split_once('"'))
            // Shown to the contributor, so only a name that reads as a role.
            .and_then(|(role, _)| crate::settings::normalize_role(role).ok().flatten());
        Some((why, named))
    })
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
            Some(downloading) => StillStarting { downloading, cause: start_cause(stderr) },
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

/// Parse `hivectl hives list -o json`: an array of profile rows, either bare
/// (as hivectl prints it today) or in a result object's `data`.
pub fn parse_joined_hives(stdout: &str) -> Result<Vec<JoinedHive>, HiveError> {
    let value: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|e| HiveError::JsonParseFailed(format!("hives list: {}", e)))?;
    let rows = match &value {
        serde_json::Value::Array(_) => &value,
        other => other
            .get("data")
            .map(|data| data.get("hives").unwrap_or(data))
            .ok_or_else(|| HiveError::JsonParseFailed("hives list: no rows".to_string()))?,
    };
    let rows = rows
        .as_array()
        .ok_or_else(|| HiveError::JsonParseFailed("hives list: rows are not a list".to_string()))?;

    rows.iter()
        .map(|row| {
            let name = row
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or_else(|| HiveError::JsonParseFailed("hives list: row without name".to_string()))?;
            let text = |key: &str| row.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let flag = |key: &str| row.get(key).and_then(|v| v.as_bool()).unwrap_or(false);
            // A relay row is its name, or an object carrying one; a hivectl
            // that does not report relays has no `relays` at all.
            let relay_name = |value: &serde_json::Value| {
                value
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| value.get("name").and_then(|v| v.as_str()).map(str::to_string))
            };
            let rows = row.get("relays").and_then(|v| v.as_array());
            let relay_tools = rows
                .into_iter()
                .flatten()
                .filter_map(|value| {
                    let tool = crate::tools::name_of_backend(value.get("backend")?.as_str()?);
                    Some((relay_name(value)?, tool.to_string()))
                })
                .collect();
            let relay_models = rows
                .into_iter()
                .flatten()
                .filter_map(|value| {
                    let text = |key: &str| value.get(key).and_then(|v| v.as_str()).unwrap_or("");
                    let model = crate::settings::SavedModel {
                        model: text("model").to_string(),
                        effort: text("effort").to_string(),
                    };
                    Some((relay_name(value)?, model)).filter(|(_, model)| *model != Default::default())
                })
                .collect();
            let relays = row
                .get("relays")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(relay_name).collect())
                .unwrap_or_default();
            Ok(JoinedHive {
                name: name.to_string(),
                hub: text("hub"),
                active: flag("active"),
                disabled: flag("disabled"),
                own_tools: crate::tools::names_of_backend(&text("backend")),
                relays,
                relay_tools,
                relay_models,
            })
        })
        .collect()
}

/// Whether the relay `name`, or the one it is a copy of, has a monthly spending
/// cap in `listed`, which `hives list` printed. Only a relay added beside the
/// hive's own can have one.
fn has_spending_cap(listed: &Value, name: &str) -> bool {
    let name = crate::settings::copy_of(name).map_or(name, |(relay, _)| relay);
    let rows = listed.get("hives").unwrap_or(listed).as_array().into_iter().flatten();
    rows.filter_map(|row| row.get("relays")?.as_array())
        .flatten()
        .filter(|relay| relay["name"].as_str().is_some_and(|saved| saved.eq_ignore_ascii_case(name)))
        .filter_map(|relay| relay.get("budget")?.get("monthly_cap_usd")?.as_f64())
        .any(|cap| cap > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hive::HiveError;

    #[test]
    fn a_github_sign_in_hivectl_cannot_save_is_logged() {
        crate::captured_log::start();
        let client = HivectlClient::lazy(Some("/nonexistent/hivectl".into()));

        let error = client.github_sign_in("oauth-fixture").unwrap_err();

        assert_eq!(
            crate::captured_log::take(&["sign-in"]),
            [format!("WARN GitHub sign-in failed: {error}")]
        );
    }

    #[test]
    fn joined_hives_parse_from_hivectl_rows() {
        let rows = r#"[
          {"scope":"all","disabled":false,"name":"bees","hub":"wss://bees.example/contribute","contributor_id":"c1","active":true},
          {"scope":"all","disabled":true,"name":"wasps","hub":"wss://wasps.example/contribute","active":false}
        ]"#;
        let hives = parse_joined_hives(rows).unwrap();
        assert_eq!(hives.len(), 2);
        assert_eq!(hives[0].name, "bees");
        assert!(hives[0].active);
        assert!(hives[1].disabled);
        assert_eq!(hives[1].hub, "wss://wasps.example/contribute");
    }

    #[test]
    fn joined_hives_parse_from_a_result_object() {
        let wrapped = r#"{"success":true,"data":[{"name":"bees","hub":"h"}]}"#;
        assert_eq!(parse_joined_hives(wrapped).unwrap()[0].name, "bees");
        assert!(parse_joined_hives("[]").unwrap().is_empty());
        assert!(parse_joined_hives("not json").is_err());
    }

    /// A hivectl that reports the `hives.json` feature lists each hive's
    /// named relays; one that does not leaves the list empty.
    #[test]
    fn joined_hives_parse_their_named_relays() {
        let rows = r#"[
          {"name":"bees","hub":"wss://bees.example/contribute","active":true,
           "relays":["bees-review",{"name":"bees-scan","backend":"codex"},
             {"name":"bees-docs","backend":"litellm"}]},
          {"name":"wasps","hub":"wss://wasps.example/contribute","active":false}
        ]"#;
        let hives = parse_joined_hives(rows).unwrap();
        assert_eq!(hives[0].relays, ["bees-review", "bees-scan", "bees-docs"]);
        assert_eq!(hives[0].relay_tool("Bees-Scan"), Some("codex"));
        // The first tool Forager had with this backend.
        assert_eq!(hives[0].relay_tool("bees-docs"), Some("openrouter"));
        assert_eq!(hives[0].relay_tool("bees-review"), None);
        assert_eq!(hives[1].relays, Vec::<String>::new());
        // A row without relays reads the same as before the field existed.
        let before = r#"[{"scope":"all","disabled":false,"name":"bees","hub":"wss://bees.example/contribute","active":true}]"#;
        assert!(parse_joined_hives(before).unwrap()[0].relays.is_empty());
    }

    /// The tool a hive itself has saved wins over the one Forager gives, so the
    /// pages say so before a start. Tools that share a name in hivectl all run.
    #[test]
    fn joined_hives_parse_the_tool_the_hive_itself_has_saved() {
        let rows = r#"[{"name":"bees","backend":"omp"},{"name":"wasps","backend":"litellm"},
          {"name":"ants","backend":"no-such-tool"},{"name":"moths"}]"#;
        let tools: Vec<_> =
            parse_joined_hives(rows).unwrap().into_iter().map(|hive| hive.own_tools.join(" ")).collect();
        assert_eq!(tools[0], "omp");
        assert!(tools[1].contains("litellm") && tools[1].contains("openrouter"), "{}", tools[1]);
        assert_eq!(tools[2..], ["no-such-tool", ""]);
    }

    #[test]
    fn no_profiles_yet_is_recognised() {
        assert!(no_hives_yet("Error: no hives configured yet — run 'hivectl hives add <name> --hub <url>'"));
        assert!(!no_hives_yet("Error: unknown flag: --hub"));
    }

    #[test]
    fn a_registration_refused_for_access_is_recognised() {
        assert!(access_not_granted(
            "Error: register with https://bees.example returned HTTP 403: {\"error\":\"access not approved\"}"
        ));
        assert!(access_not_granted("Error: register with https://bees.example returned HTTP 401: {}"));
        assert!(!access_not_granted(
            "Error: register with https://bees.example returned HTTP 403: {\"error\":\"Account revoked\"}"
        ));
        assert!(!access_not_granted("Error: register with https://bees.example returned HTTP 503: full"));
    }

    #[test]
    fn hivectl_client_creation_fails_on_missing_binary() {
        let result = HivectlClient::new(Some("/nonexistent/path/hivectl".to_string()));
        assert!(result.is_err());
        match result {
            Err(HiveError::HivectlNotFound(_)) => {}
            _ => panic!("Expected HivectlNotFound"),
        }
    }

    #[test]
    fn a_missing_host_program_is_told_from_a_failed_call() {
        let stderr = "Failed to execute child process \"hivectl\" (No such file or directory)";
        assert!(host_program_missing(true, stderr));
        assert!(!host_program_missing(false, stderr));
        assert!(!host_program_missing(true, "boom"));
    }

    #[test]
    fn version_comparison() {
        assert!(version_at_least("0.1.0", "0.1.0"));
        assert!(version_at_least("0.2.0", "0.1.0"));
        assert!(version_at_least("1.0.0", "0.1.0"));
        assert!(!version_at_least("0.0.9", "0.1.0"));
    }

    #[test]
    fn version_comparison_is_numeric() {
        assert!(version_at_least("1.10.0", "1.9.0"));
        assert!(!version_at_least("1.9.0", "1.10.0"));
        assert!(version_at_least("0.10.0", "0.9.5"));
        assert!(version_at_least("v6.261.0-2-g5c43ffade", "0.1.0"));
        assert!(version_at_least("0.1", "0.1.0"));
        assert!(!version_at_least("0.10.0", "0.10.1"));
        assert!(!version_at_least("unknown", "0.1.0"));
        assert!(!version_at_least("", "0.1.0"));
    }

    /// The hivectl floor reads versions as the hive API floor does, so a
    /// four-part version is compared rather than refused.
    #[test]
    fn version_comparison_accepts_four_parts() {
        assert!(version_at_least("6.260.3.1", MIN_HIVECTL_VERSION));
        assert!(version_at_least("1.2.3.4", "1.2.3"));
        assert!(!version_at_least("1.2.3.4", "1.2.4"));
    }

    /// Fake token bodies for the leak tests, built by concatenation so the
    /// source text does not itself look like a bare credential to secret
    /// scanners; at runtime each constant is the token-shaped string the
    /// test needs.
    const FAKE_GHP: &str = concat!("ghp_", "aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789");
    const FAKE_PAT: &str = concat!(
        "github_pat_",
        "11ABCDEFG0123456789abc_",
        "DEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456"
    );

    #[test]
    fn token_scan_looks_for_token_prefixes_only() {
        assert!(contains_token(&format!("leaked {FAKE_GHP}")));
        assert!(contains_token(FAKE_PAT));
        let ghs = FAKE_GHP.replacen("ghp_", "ghs_", 1);
        assert!(contains_token(&format!(r#"{{"token":"{ghs}"}}"#)));
        assert!(contains_token(&FAKE_GHP.replacen("ghp_", "gho_", 1)));
        assert!(!contains_token("Error: token expired, log in again"));
        assert!(!contains_token("tokens remaining: 3"));
    }

    #[test]
    fn token_scan_ignores_names_containing_a_prefix() {
        for name in ["laughs_hive", "highs_team", "coughs_bot", "ghs_", "ghp_short"] {
            assert!(!contains_token(name), "{name} is not a token");
        }
        // A long run glued to a word is part of a name, not a token.
        assert!(!contains_token(&format!("laughs_{}", "a".repeat(40))));
        // One character short of a classic token body.
        assert!(!contains_token(&FAKE_GHP[..FAKE_GHP.len() - 1]));
    }

    /// A stand-in hivectl: a shell script in a fresh temp directory.
    ///
    /// Tests run in parallel threads, so a child forked by another test
    /// while `fs::write` held the script open inherits the write descriptor
    /// until it execs. Executing the script in that window fails with
    /// ETXTBSY ("Text file busy"). The helper therefore runs the script with
    /// `--probe` until an exec succeeds: after that, no process can still
    /// hold the write descriptor, because ours is already closed.
    #[cfg(unix)]
    fn fake_hivectl(name: &str, body: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("forager-hivectl-{}-{}", name, std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hivectl");
        let script = format!("#!/bin/sh\n[ \"$1\" = --probe ] && exit 0\n{}\n", body);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match std::process::Command::new(&path).arg("--probe").status() {
                Ok(_) => break,
                Err(e)
                    if e.kind() == std::io::ErrorKind::ExecutableFileBusy
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => panic!("fake hivectl {} cannot run: {}", path.display(), e),
            }
        }
        path.to_string_lossy().into_owned()
    }

    #[cfg(unix)]
    fn client_for(path: String) -> HivectlClient {
        HivectlClient {
            hivectl_path: path,
            limits: RelayLimits::default(),
            tool_keys: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn stderr_mentioning_token_is_a_failure_not_a_leak() {
        let path = fake_hivectl("expired", "echo 'token expired, log in again' >&2; exit 1");
        let client = client_for(path);
        for result in [
            client
                .run_json::<serde_json::Value>(&["relay", "status"])
                .map(|_| ()),
            client.run_raw(&["hives", "list"]).map(|_| ()),
        ] {
            match result {
                Err(HiveError::HivectlFailed { code, stderr, .. }) => {
                    assert_eq!(code, 1);
                    assert!(stderr.contains("token expired"));
                }
                other => panic!("expected HivectlFailed, got {:?}", other),
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn token_in_output_is_a_leak() {
        let client = client_for(fake_hivectl("leak", &format!("echo {FAKE_GHP}; exit 0")));
        assert!(matches!(
            client.run_json::<serde_json::Value>(&["relay", "status"]),
            Err(HiveError::TokenLeaked)
        ));
        let leak_err = format!("echo {FAKE_PAT} >&2; exit 1");
        let client = client_for(fake_hivectl("leak-err", &leak_err));
        assert!(matches!(
            client.run_raw(&["hives", "list"]),
            Err(HiveError::TokenLeaked)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn hive_named_like_a_token_prefix_still_lists() {
        let client = client_for(fake_hivectl(
            "name-prefix",
            r#"echo '[{"name":"laughs_hive","hub":"wss://h.example/contribute"}]'"#,
        ));
        let hives = client.joined_hives().unwrap();
        assert_eq!(hives.len(), 1);
        assert_eq!(hives[0].name, "laughs_hive");
    }

    #[cfg(unix)]
    #[test]
    fn json_runner_appends_output_flag() {
        let client = client_for(fake_hivectl(
            "json",
            r#"[ "$2 $3" = "-o json" ] && echo '{"success":true,"data":{"ok":1}}'"#,
        ));
        // run_json reads the object hivectl prints; a wrapper reply is
        // unwrapped, so the payload here is the wrapped `data` object.
        let result = client.run_json::<serde_json::Value>(&["version"]).unwrap();
        assert_eq!(result.get("ok"), Some(&serde_json::json!(1)));
    }

    #[cfg(unix)]
    #[test]
    fn hung_hivectl_is_killed_at_the_timeout() {
        let path = fake_hivectl("hang", "exec sleep 30");
        let started = Instant::now();
        let result = run_hivectl(&path, &["relay", "status"], Duration::from_millis(200));
        assert!(matches!(result, Err(RunError::TimedOut)));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// hivectl exits but leaves a process holding its stdout and stderr
    /// open, as a detached `hivectl relay supervise` would. The call must
    /// still return within the limit, with what hivectl printed.
    #[cfg(unix)]
    #[test]
    fn hivectl_leaving_its_pipes_open_returns_within_the_limit() {
        let path = fake_hivectl("pipes-held", "echo started; echo note >&2; sleep 5 & exit 0");
        let limit = Duration::from_millis(500);
        let started = Instant::now();
        let output = match run_hivectl(&path, &["relay", "start"], limit) {
            Ok(output) => output,
            Err(_) => panic!("expected hivectl's output"),
        };
        let elapsed = started.elapsed();
        assert!(elapsed < limit + Duration::from_millis(500), "took {elapsed:?}");
        assert!(output.status.success());
        assert_eq!(output.stdout, "started\n");
        assert_eq!(output.stderr, "note\n");
    }

    /// The objects hivectl v6.260.3 prints for `version -o json` and
    /// `capabilities -o json`: bare, no `{"success": …, "data": …}` wrapper.
    const HIVECTL_VERSION: &str = r#"{"schema":"hive.version/v1","hivectl_version":"6.260.3","commit":"2a5430c","contributor_protocol_version":null}"#;
    const HIVECTL_CAPABILITIES: &str = r#"{"schema":"hive.capabilities/v1","hivectl_version":"6.260.3","schemas":{"hive.profiles":1},"features":["ai_login.claude","github.sign_in_stdin","profiles.preserve_unknown"],"contributor_protocol_version":null}"#;

    #[test]
    fn bare_hivectl_replies_parse() {
        for (text, field) in [
            (HIVECTL_VERSION, "hivectl_version"),
            (HIVECTL_CAPABILITIES, "schema"),
        ] {
            let payload = reply_payload(text, "hivectl test").unwrap();
            assert_eq!(
                payload.get(field).and_then(Value::as_str),
                Some(if field == "schema" {
                    "hive.capabilities/v1"
                } else {
                    "6.260.3"
                })
            );
        }
        // A wrapper is still unwrapped, and its failure is an error.
        let wrapped = reply_payload(
            r#"{"success":true,"data":{"schema":"hive.version/v1","hivectl_version":"6.1.0"}}"#,
            "hivectl test",
        )
        .unwrap();
        assert_eq!(
            wrapped.get("hivectl_version").and_then(Value::as_str),
            Some("6.1.0")
        );
        assert!(reply_payload(r#"{"success":false,"error":"nope"}"#, "hivectl test").is_err());
        assert!(reply_payload("hives help text, no json", "hivectl test").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn changing_the_saved_tool_requires_support_and_a_stopped_relay() {
        for (case, features, state, succeeds) in [
            ("old", "[]", "stopped", false),
            ("running", r#"["hives.set_ai_tool"]"#, "running", false),
            ("stopped", r#"["hives.set_ai_tool"]"#, "stopped", true),
        ] {
            let path = fake_hivectl(
                case,
                &format!(
                    r#"
case "$1 $2" in
  "version -o") echo '{{"hivectl_version":"6.300.0"}}' ;;
  "capabilities -o") echo '{{"schema":"hive.capabilities/v1","features":{features}}}' ;;
  "relay status") echo '{{"state":"{state}"}}' ;;
  "hives set")
    [ "{succeeds}" = true ] || exit 99
    case "$*" in
      "hives set bees -o json --backend claude --model  --effort "|"hives set bees -o json --clear-ai-tool") ;;
      *) exit 98 ;;
    esac ;;
  *) exit 97 ;;
esac
"#
                ),
            );
            let client = client_for(path);
            for tool in [Some("claude"), None] {
                let result = client.hive_set_ai_tool("bees", tool);
                match case {
                    "old" => assert!(matches!(result, Err(HiveError::CapabilityMissing { .. }))),
                    "running" => assert!(matches!(result, Err(HiveError::Other(_)))),
                    _ => result.unwrap(),
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn changing_the_saved_tool_names_the_program_hivectl_did_not_find() {
        // `hives set` refuses a backend that has not passed its check on this
        // machine, so the check runs first and its refusal is put in words.
        // The fake's `hives set` fails: reaching it means the check was not
        // asked for, and the answer is not the translated refusal.
        let path = fake_hivectl(
            "saved-tool-missing",
            r#"
case "$1 $2" in
  "version -o") echo '{"hivectl_version":"6.300.0"}' ;;
  "capabilities -o") echo '{"schema":"hive.capabilities/v1","features":["hives.set_ai_tool"]}' ;;
  "relay status") echo '{"state":"stopped"}' ;;
  "backends check") echo 'hivectl: claude-code not found on PATH' >&2; exit 1 ;;
  "hives set") exit 96 ;;
  *) exit 97 ;;
esac
"#,
        );
        let client = client_for(path);
        let HiveError::Other(text) = client.hive_set_ai_tool("bees", Some("claude")).unwrap_err()
        else {
            panic!("the refusal is not translated");
        };
        assert!(text.contains("claude-code"), "the program is named: {text}");
        assert!(text.contains("Install it"), "the way out is said: {text}");
    }

    #[test]
    fn dotted_feature_names_map_to_capabilities() {
        let report: Value = serde_json::from_str(HIVECTL_CAPABILITIES).unwrap();
        let caps = parse_capabilities(&report);
        // Both commands answered, so the hivectl is new enough to have them.
        assert!(caps.hivectl_version_caps);
        assert!(caps.hivectl_json_output);
        assert!(caps.hivectl_github_signin);
        assert!(caps.profiles_schema_policy);
        assert!(caps.claude_signin_in_container);
        // Today's hivectl has no relay verbs: Start must refuse, not guess.
        assert!(!caps.hivectl_relay_control);
        assert!(!caps.hivectl_relay_pause);
        assert!(!caps.meets_minimum());

        // Once hivecommons/hive#24535 lands, `relay.start` appears and the
        // relay control gate opens.
        let with_relay: Value = serde_json::from_str(
            r#"{"schema":"hive.capabilities/v1","features":["relay.start","relay.pause","relay.drain","relay.hand_back","github.sign_in_stdin","profiles.preserve_unknown"]}"#,
        )
        .unwrap();
        let caps = parse_capabilities(&with_relay);
        assert!(caps.hivectl_relay_control);
        assert!(caps.hivectl_relay_pause);

        // `relay.pause` is its own gate: a hivectl that only starts relays
        // cannot pause one, and Pause must say so rather than fake it.
        let without_pause: Value = serde_json::from_str(
            r#"{"schema":"hive.capabilities/v1","features":["relay.start","relay.drain","github.sign_in_stdin","profiles.preserve_unknown"]}"#,
        )
        .unwrap();
        let caps = parse_capabilities(&without_pause);
        assert!(caps.hivectl_relay_control);
        assert!(!caps.hivectl_relay_pause);
    }

    #[test]
    fn claude_signin_honors_feature_availability() {
        let report: Value = serde_json::from_str(
            r#"{"schema":"hive.capabilities/v1","features":["ai_login.claude","github.sign_in_stdin"],
                "feature_availability":[{"name":"ai_login.claude","available":false,"detail":"claude CLI not found on PATH"}]}"#,
        )
        .unwrap();
        let caps = parse_capabilities(&report);
        assert!(!caps.claude_signin_in_container);
        assert!(caps.hivectl_github_signin);
    }

    /// The object `hivectl relay status <name> -o json` prints
    /// (hive.relay.status/v1): no `readiness` map, no `quota`, `task` null
    /// when it holds none.
    #[test]
    fn the_relay_status_object_hivectl_prints_is_read() {
        let data: Value = serde_json::from_str(
            r#"{"schema":"hive.relay.status/v1","name":"bees","hive":"https://hub.example/bees",
                "state":"working","isolation":{"runtime":"podman","mode":"headless"},
                "task":{"id":"ct-1","repo":"owner/repo","number":123,"kind":"issue",
                        "started_at":"2026-12-16T10:00:00Z","paused_at":null,"hold_deadline":null},
                "updated_at":"2026-12-16T10:05:00Z"}"#,
        )
        .unwrap();
        let status = parse_relay_status(&data);
        assert_eq!(status.status, "working");
        assert_eq!(status.isolation.as_deref(), Some("podman"));
        let task = status.current_task.as_ref().unwrap();
        assert_eq!((task.repository.as_str(), task.issue_or_pr.as_str()), ("owner/repo", "#123"));
        assert_eq!(task.started_at, "2026-12-16T10:00:00Z");
        assert_eq!(task.hold_deadline, None);
        assert!(status.quota.is_none());
        assert_eq!(status.idle_reason, None);

        // A paused task carries the hive's deadline for handing it back.
        let paused: Value = serde_json::from_str(
            r#"{"schema":"hive.relay.status/v1","name":"bees","state":"paused","reason":"user_paused",
                "task":{"id":"ct-1","repo":"owner/repo","number":123,"kind":"issue",
                        "started_at":"2026-12-16T10:00:00Z","paused_at":"2026-12-16T10:02:00Z",
                        "hold_deadline":"2026-12-16T11:02:00Z"}}"#,
        )
        .unwrap();
        let status = parse_relay_status(&paused);
        assert_eq!(status.status, "paused");
        assert_eq!(status.idle_reason.as_deref(), Some("user_paused"));
        let task = status.current_task.as_ref().unwrap();
        assert_eq!(task.hold_deadline.as_deref(), Some("2026-12-16T11:02:00Z"));
    }

    /// `hivectl relay pause` is bounded at ten seconds: a pause that cannot
    /// stop the agent in time is a failure, so it is never shown as taken.
    #[cfg(unix)]
    #[test]
    fn a_relay_pause_that_hangs_fails_at_ten_seconds() {
        let path = fake_hivectl(
            "pause-hang",
            r#"[ "$1 $2" = "relay pause" ] && exec sleep 30
            echo '{"schema":"hive.result/v1"}'"#,
        );
        let client = client_for(path);
        let started = Instant::now();
        match client.relay_pause("bees") {
            Err(HiveError::HivectlFailed { command, stderr, .. }) => {
                assert_eq!(command, "hivectl relay pause bees -o json");
                assert_eq!(stderr, "timed out after 10s");
            }
            other => panic!("expected a failed pause, got {:?}", other),
        }
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn a_relay_start_asks_hivectl_to_answer_within_forager_limit() {
        let path = fake_hivectl(
            "start-args",
            r#"[ "$1 $2" = "relay start" ] && { echo "$*" >&2; exit 1; }
            echo '{"schema":"hive.result/v1"}'"#,
        );
        let client = client_for(path);
        match client.relay_start("bees", 20, None, None) {
            Err(HiveError::HivectlFailed { stderr, .. }) => {
                assert_eq!(
                    stderr.trim(),
                    "relay start bees --quota-reserve 20 --wait 100s -o json"
                );
            }
            other => panic!("expected hivectl's arguments back, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_step_of_a_relay_start_waits_ten_seconds() {
        let path = fake_hivectl(
            "step-args",
            r#"[ "$1 $2" = "relay start" ] && { echo "$*" >&2; exit 1; }
            echo '{"schema":"hive.result/v1"}'"#,
        );
        match client_for(path).relay_start_step("bees", 20, None, "claude", None, None) {
            Err(HiveError::HivectlFailed { stderr, .. }) => assert_eq!(
                stderr.trim(),
                "relay start bees --quota-reserve 20 --wait 10s -o json"
            ),
            other => panic!("expected hivectl's arguments back, got {other:?}"),
        }
    }

    /// A stand-in hivectl whose `relay start <name>` writes the role it
    /// found in its environment to `<script>.<name>.role`, or `no role`
    /// when the variable is not set at all.
    #[cfg(unix)]
    fn role_recording_hivectl(name: &str) -> String {
        fake_hivectl(
            name,
            r#"[ "$1 $2" = "relay start" ] || exit 1
            echo "${HIVE_AGENT_ROLE-no role}" > "$0.$3.role""#,
        )
    }

    #[cfg(unix)]
    fn recorded_role(path: &str, relay: &str) -> String {
        std::fs::read_to_string(format!("{path}.{relay}.role"))
            .unwrap()
            .trim()
            .to_string()
    }

    /// The role reaches the relay through hivectl's environment: hivectl
    /// hands `HIVE_AGENT_ROLE` on to the relay it launches.
    #[cfg(unix)]
    #[test]
    fn a_relay_start_with_a_role_sets_it_in_hivectls_environment() {
        let path = role_recording_hivectl("start-role");
        let client = client_for(path.clone());
        client.relay_start("bees", 20, Some("reviewer"), None).unwrap();
        assert_eq!(recorded_role(&path, "bees"), "reviewer");
    }

    /// Without a role Forager adds nothing to hivectl's environment, so a
    /// relay starts exactly as it did before roles existed. (The test
    /// process itself must not carry the variable, or the stand-in would
    /// inherit it.)
    #[cfg(unix)]
    #[test]
    fn a_relay_start_without_a_role_leaves_the_environment_alone() {
        if std::env::var_os(AGENT_ROLE_ENV).is_some() {
            return;
        }
        let path = role_recording_hivectl("start-no-role");
        let client = client_for(path.clone());
        client.relay_start("bees", 20, None, None).unwrap();
        assert_eq!(recorded_role(&path, "bees"), "no role");
    }

    /// Two relays under one login: each start names its own relay, so
    /// hivectl gives each its own instance directory and session, and each
    /// carries only its own role.
    #[cfg(unix)]
    #[test]
    fn two_relays_start_under_their_own_names_with_their_own_roles() {
        let path = role_recording_hivectl("start-two-roles");
        let client = client_for(path.clone());
        client.relay_start("bees", 20, Some("scanner"), None).unwrap();
        client.relay_start("bees-review", 20, Some("reviewer"), None).unwrap();
        assert_eq!(recorded_role(&path, "bees"), "scanner");
        assert_eq!(recorded_role(&path, "bees-review"), "reviewer");
    }

    /// The limits reach hivectl in its environment, each only when it is
    /// chosen, so that hivectl's own limit applies otherwise.
    #[cfg(unix)]
    #[test]
    fn a_relay_start_sets_only_the_chosen_limits() {
        if [CONTAINER_MEMORY_ENV, CONTAINER_CPUS_ENV].iter().any(|n| std::env::var_os(n).is_some()) {
            return;
        }
        let path = fake_hivectl(
            "start-limits",
            r#"[ "$1 $2" = "relay start" ] || exit 1
            echo "${HIVE_CONTAINER_MEMORY-not set} ${HIVE_CONTAINER_CPUS-not set}" >> "$0.limits""#,
        );
        for (memory_gb, cpus) in [(None, None), (Some(6), None), (Some(16), Some(3))] {
            let client = client_for(path.clone()).with_limits(RelayLimits { memory_gb, cpus }).unwrap();
            client.relay_start("bees", 20, None, None).unwrap();
        }
        let given = std::fs::read_to_string(format!("{path}.limits")).unwrap();
        assert_eq!(given, "not set not set\n6g not set\n16g 3\n");
    }

    /// hivectl refuses a named relay without a backend and a model, so the
    /// add names both, and the effort with them.
    #[cfg(unix)]
    #[test]
    fn adding_a_relay_gives_hivectl_its_backend_model_and_effort() {
        let path = fake_hivectl("add-relay", r#"echo "$*" > "$0.args""#);
        let client = client_for(path.clone());
        let model = RelayModel {
            model: "claude-opus-5-5",
            effort: "high",
        };
        client.hive_add_relay("bees", "bees-review", "claude", model).unwrap();
        assert_eq!(
            std::fs::read_to_string(format!("{path}.args")).unwrap().trim(),
            "hives add bees --relay bees-review --backend claude --model claude-opus-5-5 --effort high"
        );
        let model = RelayModel { model: "gpt-6.2-sol", effort: "high" };
        client.hive_add_relay("bees", "bees-codex", "codex", model).unwrap();
        assert_eq!(
            std::fs::read_to_string(format!("{path}.args")).unwrap().trim(),
            "hives add bees --relay bees-codex --backend codex --model gpt-6.2-sol --effort high"
        );
    }

    #[cfg(unix)]
    #[test]
    fn editing_a_relay_gives_hivectl_its_model_and_effort() {
        let path = fake_hivectl("edit-relay", r#"echo "$*" > "$0.args"; echo '{}'"#);
        let model = RelayModel { model: "anthropic/claude", effort: "max" };
        client_for(path.clone()).hive_edit_relay("bees-docs", "openrouter", model).unwrap();
        assert_eq!(
            std::fs::read_to_string(format!("{path}.args")).unwrap().trim(),
            "hives relay edit bees-docs --model anthropic/claude --effort  -o json"
        );
        let old = fake_hivectl(
            "edit-relay-old",
            r#"echo 'Error: unknown flag: --model' >&2; exit 1"#,
        );
        let refused = client_for(old).hive_edit_relay("bees-docs", "claude", model).unwrap_err();
        assert!(refused.to_string().contains("Update hivectl"), "{refused}");
    }

    /// hivectl stops every copy of a relay unless it is told to stop only it.
    #[cfg(unix)]
    #[test]
    fn a_stop_leaves_the_copies_of_a_relay_running() {
        let path = fake_hivectl("stop-only", r#"echo "$*" >> "$0.args"; echo '{}'"#);
        client_for(path.clone()).relay_stop("bees").unwrap();
        let asked = |path: &str| std::fs::read_to_string(format!("{path}.args")).unwrap();
        assert_eq!(asked(&path), "relay stop bees --only -o json\n");
        let old = fake_hivectl(
            "stop-old",
            r#"echo "$*" >> "$0.args"
case "$*" in *--only*) echo 'Error: unknown flag: --only' >&2; exit 1;; esac; echo '{}'"#,
        );
        client_for(old.clone()).relay_stop("bees").unwrap();
        assert_eq!(asked(&old), "relay stop bees --only -o json\nrelay stop bees -o json\n");
    }

    /// hivectl saves a relay only for a tool whose program it finds on this
    /// computer. What it says names a recipe the contributor does not have.
    #[cfg(unix)]
    #[test]
    fn a_relay_of_a_tool_that_is_not_installed_says_so() {
        let path = fake_hivectl(
            "add-relay-not-installed",
            r#"case "$1 $2" in
                "backends check") echo "Error: backend $3: $3 not found on PATH" >&2; exit 1 ;;
                *) touch "$0.added" ;;
            esac"#,
        );
        let model = RelayModel { model: "gpt-6.2-sol", effort: "high" };
        let refused = client_for(path.clone())
            .hive_add_relay("bees", "bees-codex", "codex", model)
            .unwrap_err()
            .to_string();
        assert!(refused.contains("did not find codex"), "{refused}");
        assert!(!std::path::Path::new(&format!("{path}.added")).exists());
    }

    /// Inside Flatpak the role has to go to `flatpak-spawn` as an `--env=`
    /// argument; the sandbox's own environment does not reach hivectl.
    #[test]
    fn inside_flatpak_the_role_goes_to_flatpak_spawn() {
        let env = [(AGENT_ROLE_ENV, "reviewer")];
        let command = crate::host::command_with_env_for(std::ffi::OsStr::new("hivectl"), &env, true);
        let args: Vec<&str> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        let start = ["--host", "--watch-bus", "--env=HIVE_AGENT_ROLE=reviewer", "sh"];
        assert_eq!(args[..4], start);
    }

    /// The sentences hive's role admission writes, as the relay prints
    /// them into the launch log hivectl shows when a start fails.
    #[test]
    fn a_refused_role_is_recognised_in_hivectls_output() {
        let log = |reason: &str| {
            format!(
                "Error: start relay bees: the relay supervisor exited\nConnected to wss://hub.example/contribute\nAuthentication with wss://hub.example/contribute failed: {reason}\nerror: Recipe `contribute-hive-instance` failed\n"
            )
        };
        let cases = [
            (
                r#"agent role "reviewer" is not enabled for contributor delegation"#,
                RoleRefusal::NotAllowed,
                "reviewer",
            ),
            (
                r#"agent role "reviewer" is not permitted to be run by a Clanker; add it to hub.clanker_agent_roles"#,
                RoleRefusal::NotAllowed,
                "reviewer",
            ),
            (
                r#"contributor "octocat" has no grant to run agent role "reviewer" in a Clanker; add one to hub.clanker_agent_grants"#,
                RoleRefusal::NoGrant,
                "reviewer",
            ),
            (
                r#"agent role "architect" requires an operator grant"#,
                RoleRefusal::NoGrant,
                "architect",
            ),
            (
                r#"contributor "octocat" is already running 2 Clanker runner(s) of agent role "reviewer", at or over the max_runners limit of 2 on its hub.clanker_agent_grants entry; stop a runner or ask an operator to raise the limit"#,
                RoleRefusal::RunnerCap,
                "reviewer",
            ),
            (
                r#"trust tier "newcomer" cannot claim agent role "scanner""#,
                RoleRefusal::TrustTooLow,
                "scanner",
            ),
            (r#"unknown agent role "reviwer""#, RoleRefusal::UnknownRole, "reviwer"),
            (r#"agent role "quality" is disabled"#, RoleRefusal::UnknownRole, "quality"),
        ];
        for (reason, why, role) in cases {
            assert_eq!(
                role_refusal(&log(reason)),
                Some((why, Some(role.to_string()))),
                "{reason}"
            );
        }
        // A refusal that names no role still says why.
        assert_eq!(
            role_refusal("Authentication with wss://h.example failed: supervisor is not delegatable"),
            Some((RoleRefusal::UnknownRole, None))
        );
        // Any other failed start is not a refused role.
        assert_eq!(role_refusal("Error: no such host"), None);
        assert_eq!(role_refusal(&log("Access has been revoked")), None);
        assert_eq!(role_refusal(""), None);
    }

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

    /// A hivectl built from source reports `(devel)` as its version. Its
    /// capabilities document says what it can do, so the version floor must
    /// not refuse it. A version that can be read and is below the floor is
    /// still refused.
    #[cfg(unix)]
    #[test]
    fn a_hivectl_without_a_release_version_is_judged_by_its_capabilities() {
        let below_floor = client_for(fake_hivectl(
            "below-floor-version",
            r#"case "$1" in
                version) echo '{"schema":"hive.version/v1","hivectl_version":"0.0.5"}' ;;
                capabilities) echo '{"schema":"hive.capabilities/v1","features":["relay.start"]}' ;;
                *) exit 1 ;;
            esac"#,
        ));
        match below_floor.capabilities() {
            Err(HiveError::HivectlTooOld { found, .. }) => assert_eq!(found, "0.0.5"),
            other => panic!("expected hivectl 0.0.5 to be refused as too old, got {other:?}"),
        }

        let source_built = client_for(fake_hivectl(
            "devel-version",
            r#"case "$1" in
                version) echo '{"schema":"hive.version/v1","hivectl_version":"(devel)"}' ;;
                capabilities) echo '{"schema":"hive.capabilities/v1","features":["relay.start"]}' ;;
                *) exit 1 ;;
            esac"#,
        ));
        match source_built.capabilities() {
            Ok(capabilities) => assert!(capabilities.hivectl_relay_control),
            Err(error) => panic!("a hivectl that reports relay.start was refused: {error}"),
        }

        // Go stamps a build from a checkout without a usable tag as
        // `v0.0.0-<date>-<commit>`: that is no release either.
        let untagged = client_for(fake_hivectl(
            "untagged-version",
            r#"case "$1" in
                version) echo '{"schema":"hive.version/v1","hivectl_version":"v0.0.0-20261221000000-abcdef123456"}' ;;
                capabilities) echo '{"schema":"hive.capabilities/v1","features":["relay.start"]}' ;;
                *) exit 1 ;;
            esac"#,
        ));
        match untagged.capabilities() {
            Ok(capabilities) => assert!(capabilities.hivectl_relay_control),
            Err(error) => panic!("an untagged hivectl that reports relay.start was refused: {error}"),
        }
    }

    /// The hive records which client a contributor registered through.
    /// hivectl reads the client's name and version from its environment
    /// when `hives add` registers, so a join made in Forager must set them.
    #[cfg(unix)]
    #[test]
    fn a_join_names_forager_as_the_registering_client() {
        let path = fake_hivectl(
            "join-client",
            r#"[ "$1 $2" = "hives add" ] || exit 1
            echo "name=$HIVE_CLIENT_NAME version=$HIVE_CLIENT_VERSION" > "$0.client""#,
        );
        let client = client_for(path.clone());
        client.join("wss://hub.example/contribute", "bees").unwrap();
        let recorded = std::fs::read_to_string(format!("{path}.client")).unwrap();
        assert_eq!(
            recorded.trim(),
            format!("name=forager version={}", env!("CARGO_PKG_VERSION"))
        );
    }

    /// hivectl runs the relay under Docker whenever a `docker` program is
    /// installed, without asking whether its daemon answers. On a host
    /// where only Podman can run containers Forager has to name Podman, or
    /// Start fails on a host whose setup check passed. (The test process
    /// itself must not carry the variable, or the stand-in would inherit
    /// it.)
    #[cfg(unix)]
    #[test]
    fn a_relay_start_names_podman_when_docker_cannot_run_containers() {
        if std::env::var_os("HIVE_CONTAINER_RUNTIME").is_some() {
            return;
        }
        // `podman info --format json` (the part that is read) from rootless
        // Podman with entries in /etc/subuid and /etc/subgid.
        const PODMAN_INFO: &str = r#"{"host":{"idMappings":{
            "gidmap":[{"container_id":0,"host_id":1000,"size":1},{"container_id":1,"host_id":524288,"size":65536}],
            "uidmap":[{"container_id":0,"host_id":1000,"size":1},{"container_id":1,"host_id":524288,"size":65536}]},
            "security":{"rootless":true}}}"#;
        // A host as the setup check asks it: `run` gives what a command
        // prints when it exits 0. `docker info` with a format exits 0
        // without a daemon and prints an empty line.
        fn host(podman: bool, docker: bool) -> impl Fn(&str, &[&str]) -> Option<Vec<u8>> {
            move |program, args| match (program, args) {
                ("podman", ["info", "--format", "json"]) if podman => Some(PODMAN_INFO.into()),
                ("docker", ["info", "--format", _]) if docker => Some(b"29.1.3\n".to_vec()),
                ("docker", ["info", "--format", _]) => Some(b"\n".to_vec()),
                _ => None,
            }
        }
        // A stand-in hivectl whose `relay start <name>` writes the runtime
        // it found in its environment to `<script>.<name>.runtime`, or
        // `not set` when the variable is not set at all.
        let path = fake_hivectl(
            "start-runtime",
            r#"[ "$1 $2" = "relay start" ] || exit 1
            echo "${HIVE_CONTAINER_RUNTIME-not set}" > "$0.$3.runtime""#,
        );
        let client = client_for(path.clone());
        // The runtime hivectl is given when `relay` starts on a host where
        // Podman can run containers (`podman`), Docker's daemon answers
        // (`docker`), and the contributor set the variable (`chosen`).
        let runtime_given = |relay: &str, chosen: bool, podman: bool, docker: bool| {
            client
                .relay_start_on_host(relay, 20, None, "claude", None, None, chosen, host(podman, docker))
                .unwrap();
            std::fs::read_to_string(format!("{path}.{relay}.runtime"))
                .unwrap()
                .trim()
                .to_string()
        };

        // Podman passes the setup check and Docker's daemon is stopped.
        assert_eq!(runtime_given("docker-down", false, true, false), "podman");
        // Docker answers: hivectl's own choice works, so it is left alone.
        assert_eq!(runtime_given("both-run", false, true, true), "not set");
        // Neither can run containers: Forager has no runtime to name.
        assert_eq!(runtime_given("neither-runs", false, false, false), "not set");
        // The contributor set the variable: their choice is left alone.
        assert_eq!(runtime_given("chosen", true, true, false), "not set");
    }

    /// A stand-in hivectl whose `relay start <name>` writes the backend,
    /// model, effort and role it found in its environment to
    /// `<script>.<name>.model`, with `not set` for a variable that is not
    /// set at all.
    #[cfg(unix)]
    fn model_recording_hivectl(name: &str) -> String {
        fake_hivectl(
            name,
            r#"[ "$1 $2" = "relay start" ] || exit 1
            echo "backend=${AGENT_BACKEND-not set} model=${AGENT_MODEL-not set} effort=${AGENT_REASONING_EFFORT-not set} role=${HIVE_AGENT_ROLE-not set}" > "$0.$3.model""#,
        )
    }

    /// Where [`model_recording_hivectl`] writes for the relay `relay`.
    #[cfg(unix)]
    fn model_record(path: &str, relay: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(format!("{path}.{relay}.model"))
    }

    /// The model and effort reach the relay through hivectl's environment,
    /// beside the role: hivectl reads `AGENT_BACKEND`, `AGENT_MODEL` and
    /// `AGENT_REASONING_EFFORT` from it for a profile that saves none.
    #[cfg(unix)]
    #[test]
    fn a_relay_start_with_a_model_and_effort_sets_them_in_hivectls_environment() {
        let path = model_recording_hivectl("start-model");
        let client = client_for(path.clone());
        let model = RelayModel {
            model: "claude-opus-5-5",
            effort: "high",
        };
        client
            .relay_start("bees", 20, Some("reviewer"), Some(model))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(model_record(&path, "bees")).unwrap().trim(),
            "backend=claude model=claude-opus-5-5 effort=high role=reviewer"
        );
    }

    /// Without a model and effort Forager adds none of the three, so a
    /// relay starts exactly as it did before they could be given. (The
    /// test process itself must not carry the variables, or the stand-in
    /// would inherit them.)
    #[cfg(unix)]
    #[test]
    fn a_relay_start_without_a_model_and_effort_adds_none_of_them() {
        let names = ["AGENT_BACKEND", "AGENT_MODEL", "AGENT_REASONING_EFFORT"];
        if names.iter().any(|name| std::env::var_os(name).is_some()) {
            return;
        }
        let path = model_recording_hivectl("start-no-model");
        let client = client_for(path.clone());
        client
            .relay_start("bees", 20, Some("reviewer"), None)
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(model_record(&path, "bees")).unwrap().trim(),
            "backend=not set model=not set effort=not set role=reviewer"
        );
    }

    /// A stand-in hivectl that has the AI tool `saved` in the profile `bees`.
    /// Its `relay start` writes the environment it found to `<script>.env`.
    #[cfg(unix)]
    fn tool_recording_hivectl(name: &str, saved: &str) -> String {
        fake_hivectl(
            name,
            &format!(
                r#"case "$1 $2" in
                "hives list") echo '[{{"name":"bees","hub":"wss://bees.example/contribute","backend":"{saved}"}}]' ;;
                "relay start") echo "${{AGENT_BACKEND-none}} ${{AGENT_MODEL-none}} ${{HIVE_AGY_PERSIST_AUTH-none}}" > "$0.env"
                    echo "${{HIVE_CONTRIBUTOR_QUOTA_GUARD-none}} ${{HIVE_MAX_NEW_TASKS-none}}" > "$0.limit" ;;
                *) exit 1 ;;
                esac"#
            ),
        )
    }

    /// hivectl is told to run agy, whether or not a model was chosen, and to
    /// keep the Google sign-in made in the container. Claude Code gets no such
    /// setting.
    #[cfg(unix)]
    #[test]
    fn an_agy_relay_start_names_agy_and_keeps_its_sign_in() {
        let path = tool_recording_hivectl("start-agy", "");
        let client = client_for(path.clone());
        let start = |tool: &str, model: Option<&str>| {
            let model = model.map(|model| RelayModel { model, effort: "high" });
            client.relay_start_with_tool("bees", 20, None, tool, model, Some(3)).unwrap();
            std::fs::read_to_string(format!("{path}.env")).unwrap().trim().to_string()
        };
        assert_eq!(start("agy", None), "agy none 1");
        assert_eq!(start("agy", Some("gemini-helium-high")), "agy gemini-helium-high 1");
        assert_eq!(start("claude", Some("claude-opus-5-5")), "claude claude-opus-5-5 none");
        assert_eq!(start("codex", None), "codex none none");
    }

    /// What Forager's own hivectl calls keep of the shell it was started in.
    #[test]
    fn hivectl_is_started_in_the_home_folder_without_the_hand_started_settings() {
        let mut command = Command::new("hivectl");
        let given = [(QUOTA_GUARD_ENV, "off")];
        keep_start_place_and_shell_out(&mut command, &given, &[]);
        let removed: Vec<String> = command
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        assert!(!removed.contains(&QUOTA_GUARD_ENV.to_string()), "given by Forager, so kept");
        for name in [
            "HIVE_CONTRIBUTOR_QUOTA_PUBLISH",
            "HIVE_CONTRIBUTOR_QUOTA_READING_FILE",
            "HIVE_CONTRIBUTOR_QUOTA_READING_JSON",
            "HIVE_CONTRIBUTOR_QUOTA_HIVE_RESERVES",
            "HIVE_CONTRIBUTOR_QUOTA_POOL_DIR",
            "HIVE_CONTRIBUTOR_QUOTA_POOL_ACCOUNT",
            "HIVE_RELAY_QUOTA_RESERVE_PCT",
            MAX_NEW_TASKS_ENV,
        ] {
            assert!(removed.contains(&name.to_string()), "{name}");
        }
        assert!(!removed.contains(&"HIVE_JUSTFILE".to_string()));
        let mut command = Command::new("hivectl");
        keep_start_place_and_shell_out(&mut command, &[], &[]);
        assert!(
            command.get_envs().any(|(name, value)| name == QUOTA_GUARD_ENV && value.is_none()),
            "a guard switched off in the shell is not handed on for a measured tool"
        );
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap();
        if !crate::host::in_flatpak() {
            assert_eq!(command.get_current_dir(), Some(home.as_path()));
        }
    }

    #[test]
    fn a_refused_version_check_names_the_folder_behind() {
        let refused = "Version check failed (local: 788841b155, latest: feb4be5e68 on v6)\n".to_string();
        let hint = behind_checkout_hint(refused.clone(), Some("/src/hive/Justfile".into()));
        assert!(hint.contains("/src/hive") && hint.contains("git -C /src/hive pull"), "{hint}");
        assert_eq!(behind_checkout_hint(refused.clone(), None), refused);
        let other = "boom".to_string();
        assert_eq!(behind_checkout_hint(other.clone(), Some("/x/Justfile".into())), other);
    }

    /// Only a tool whose usage hive cannot read is run without hive's check of
    /// it, and only that one gets a number of tasks.
    #[cfg(unix)]
    #[test]
    fn only_a_tool_without_a_usage_reading_gets_a_task_limit() {
        let path = tool_recording_hivectl("start-task-limit", "");
        let client = client_for(path.clone());
        let start = |tool: &str, limit: Option<u32>| {
            client.relay_start_with_tool("bees", 20, None, tool, None, limit).unwrap();
            std::fs::read_to_string(format!("{path}.limit")).unwrap().trim().to_string()
        };
        assert_eq!(start("pi", Some(3)), "off 3");
        assert_eq!(start("pi", None), "off none");
        for tool in ["claude", "agy", "codex"] {
            assert_eq!(start(tool, Some(3)), "none none", "{tool}");
        }
    }

    /// The count as hivectl prints it, and none for a relay without a limit.
    #[test]
    fn the_task_count_of_a_relay_is_read() {
        let status = |batch: Value| {
            parse_relay_status(&serde_json::json!({"state": "idle", "batch": batch})).tasks
        };
        let mut batch = serde_json::json!({
            "max_new_tasks": 3, "effective_max_new_tasks": 4, "new_tasks": 4, "permits": 1,
            "fix_only": true,
        });
        let done = TaskCount { taken: 4, limit: 4, done: true };
        assert_eq!(status(batch.clone()), Some(done));
        batch["effective_max_new_tasks"] = 0.into();
        assert_eq!(status(batch), None);
        assert_eq!(status(Value::Null), None);
    }

    /// The tool a profile saves wins over the one Forager gives, so Forager
    /// does not start a relay that would run another tool than the one the
    /// contributor agreed to.
    #[cfg(unix)]
    #[test]
    fn a_relay_start_is_refused_when_the_profile_saves_another_tool() {
        for (tool, saved) in [("agy", "claude"), ("claude", "agy"), ("claude", "no-such-tool")] {
            let path = tool_recording_hivectl(&format!("start-{tool}-not-{saved}"), saved);
            let refused = client_for(path.clone())
                .relay_start_with_tool("bees", 20, None, tool, None, None)
                .unwrap_err()
                .to_string();
            let why = format!("hivectl has the AI tool {saved} saved for bees");
            assert!(refused.contains(&why), "{refused}");
            // Only a tool Forager can lend is offered as the way out.
            let offered = refused.contains(&format!("Choose {saved} in Forager"));
            assert_eq!(offered, saved != "no-such-tool", "{refused}");
            assert!(!std::path::Path::new(&format!("{path}.env")).exists());
        }
    }

    /// A hive's name can end as the name of a copy does, and has its own tool.
    #[cfg(unix)]
    #[test]
    fn the_saved_tool_is_that_of_the_exact_name_before_that_of_a_copys_relay() {
        let hives = r#"case "$1 $2" in
            "hives list") echo '[{"name":"hive-v1","backend":"claude"},{"name":"hive-v1.2","backend":"codex"}]' ;;
            "relay start") ;;
            *) exit 1 ;;
            esac"#;
        let client = client_for(fake_hivectl("start-dotted-name", hives));
        let start = |name: &str, tool: &str| {
            client.relay_start_with_tool(name, 20, None, tool, None, None).map_err(|e| e.to_string())
        };
        let refused = start("hive-v1.2", "claude").unwrap_err();
        assert!(refused.contains("the AI tool codex saved for hive-v1.2"), "{refused}");
        start("hive-v1.2", "codex").unwrap();
        // The third copy of hive-v1, and the second one of hive-v1.2.
        start("hive-v1.3", "claude").unwrap();
        let refused = start("hive-v1.2.2", "claude").unwrap_err();
        assert!(refused.contains("the AI tool codex saved for hive-v1.2"), "{refused}");
    }

    /// hivectl refuses these characters in the model a profile saves, but
    /// does not make that check on a value that comes from the environment,
    /// and the relay puts the model into a command line as it is. So
    /// Forager refuses them itself, and hivectl is never run.
    #[cfg(unix)]
    #[test]
    fn a_model_and_effort_with_an_unsafe_character_are_refused_before_hivectl_runs() {
        let path = model_recording_hivectl("start-unsafe-model");
        let client = client_for(path.clone());
        let record = model_record(&path, "bees");
        // The field, its value, and the character as the message shows it.
        let cases = [
            ("model", "claude opus", "' '"),
            ("model", "claude\topus", r"'\t'"),
            ("model", "claude\nopus", r"'\n'"),
            ("model", "claude\ropus", r"'\r'"),
            ("model", "claude'opus", r"'\''"),
            ("model", "claude\"opus", r#"'"'"#),
            ("model", "claude$opus", "'$'"),
            ("model", "claude`opus", "'`'"),
            ("model", "claude\\opus", r"'\\'"),
            ("model", "claude,opus", "','"),
            ("model", "claude\u{1}opus", r"'\u{1}'"),
            ("model", "claude\u{7f}opus", r"'\u{7f}'"),
            ("effort", "very high", "' '"),
            ("effort", "$(id)", "'$'"),
        ];
        for (field, value, shown) in cases {
            let model = match field {
                "model" => RelayModel {
                    model: value,
                    effort: "high",
                },
                _ => RelayModel {
                    model: "claude-opus-5-5",
                    effort: value,
                },
            };
            let _ = std::fs::remove_file(&record);
            match client.relay_start("bees", 20, None, Some(model)) {
                Err(HiveError::Other(text)) => assert_eq!(
                    text,
                    format!(
                        "the {field} for this relay start contains {shown}, which a relay's environment cannot carry"
                    )
                ),
                other => panic!("expected the {field} {value:?} to be refused, got {other:?}"),
            }
            assert!(!record.exists(), "hivectl was run for the {field} {value:?}");
        }
    }

    /// An empty model or effort is no choice at all: it is refused, and
    /// hivectl is never run.
    #[cfg(unix)]
    #[test]
    fn an_empty_model_and_effort_are_refused_before_hivectl_runs() {
        let path = model_recording_hivectl("start-empty-model");
        let client = client_for(path.clone());
        let record = model_record(&path, "bees");
        let cases = [("model", "", "high"), ("effort", "claude-opus-5-5", "")];
        for (field, model, effort) in cases {
            let _ = std::fs::remove_file(&record);
            match client.relay_start("bees", 20, None, Some(RelayModel { model, effort })) {
                Err(HiveError::Other(text)) => {
                    assert_eq!(text, format!("the {field} for this relay start is empty"))
                }
                other => panic!("expected the empty {field} to be refused, got {other:?}"),
            }
            assert!(!record.exists(), "hivectl was run for the empty {field}");
        }
    }

    /// A named relay is started under its own name, and the hive whose
    /// version is checked first is the one it is saved for. The hives'
    /// addresses are on this machine, where nothing answers, so each error
    /// says which hive was asked.
    #[cfg(unix)]
    #[test]
    fn the_hive_version_of_a_named_relay_is_asked_of_its_own_hive() {
        // Rows as `hivectl hives list -o json` prints them. hivectl keeps
        // the case a relay's name was saved in and does not mind it later.
        let client = client_for(fake_hivectl(
            "relay-version",
            r#"[ "$1 $2" = "hives list" ] || exit 1
            echo '[
              {"name":"bees","hub":"wss://127.0.0.1:1/bees/contribute","active":true,
               "relays":[{"name":"bees-review","backend":"claude","model":"claude-opus-5-5","effort":"high"}]},
              {"name":"wasps","hub":"wss://127.0.0.1:1/wasps/contribute","active":false,
               "relays":[{"name":"Wasps-Scan","backend":"claude","model":"claude-opus-5-5","effort":""}]}
            ]'"#,
        ));
        // The hive that was asked, or the error when none was.
        let asked = |name: &str| match client.hive_version(name) {
            Err(HiveError::HttpFailed(text)) => ["bees", "wasps"]
                .into_iter()
                .find(|hive| text.contains(&format!("https://127.0.0.1:1/{hive}/api/")))
                .unwrap_or("another address")
                .to_string(),
            Err(other) => other.to_string(),
            Ok(version) => format!("a version nothing answered: {version:?}"),
        };
        assert_eq!(
            ["bees", "bees-review", "wasps-scan", "hornets"].map(asked),
            [
                "bees",
                "bees",
                "wasps",
                "hornets is not one of your hives in hivectl"
            ]
        );
    }

    /// hivectl refuses a named relay whose backend it has not checked on
    /// this machine, and joining a hive does not check one. So the add asks
    /// for that check first.
    #[cfg(unix)]
    #[test]
    fn a_relay_is_added_on_a_machine_where_hivectl_has_not_checked_the_backend() {
        // Refuses the add the way hivectl does, until `backends check` has
        // recorded the backend.
        let path = fake_hivectl(
            "add-relay-unchecked",
            r#"case "$1 $2" in
                "backends check") touch "$0.checked-$3" ;;
                "hives add") [ -e "$0.checked-claude" ] || {
                    echo "Error: backend \"claude\" has not passed the preflight on this machine; run 'just contribute-check claude' first" >&2
                    exit 1
                } ;;
                *) exit 1 ;;
            esac"#,
        );
        let _ = std::fs::remove_file(format!("{path}.checked-claude"));
        let model = RelayModel {
            model: "claude-opus-5-5",
            effort: "high",
        };
        let added = client_for(path).hive_add_relay("bees", "bees-review", "claude", model);
        assert!(added.is_ok(), "the relay was not added: {added:?}");
    }
}
