//! hivectl runner with machine-readable output and capability checks.

use crate::hive::{
    http, Admission, Capabilities, Hive, HiveError, HiveListing, HiveRef, HivectlResult, JoinedHive,
    RelayQuota, RelayStatus, RelayTask, MIN_HIVECTL_VERSION,
};
use serde_json::Value;
use std::io::Read;
use std::process::{Command, ExitStatus, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub mod auth;

/// Real hivectl implementation.
pub struct HivectlClient {
    hivectl_path: String,
    hub_url: Option<String>,
    joined_hive: Option<String>,
}

/// How long one hivectl call may run before it is killed. Calls run on a
/// blocking worker (`with_hivectl` in the Tauri app), so a hung hivectl must
/// not hold it forever.
const HIVECTL_TIMEOUT: Duration = Duration::from_secs(60);

/// Prefixes of GitHub tokens. hivectl output containing one is a leak; a
/// plain mention of the word "token" (as in "token expired") is not.
const TOKEN_PREFIXES: &[&str] = &["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"];

/// Whether `text` contains something that looks like a GitHub token.
fn contains_token(text: &str) -> bool {
    TOKEN_PREFIXES.iter().any(|prefix| text.contains(prefix))
}

/// What a finished hivectl call printed.
struct RunOutput {
    status: ExitStatus,
    stdout: String,
    stderr: String,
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
/// captured, killed once `limit` passes. Output is not scanned here; see
/// `HivectlClient::run_raw`.
fn run_hivectl(program: &str, args: &[&str], limit: Duration) -> Result<RunOutput, RunError> {
    let mut child = Command::new(program)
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

    let text = |reader: JoinHandle<Vec<u8>>| {
        String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned()
    };
    Ok(RunOutput {
        status,
        stdout: text(stdout),
        stderr: text(stderr),
    })
}

/// Read a child's pipe to the end on a thread of its own.
fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        bytes
    })
}

impl HivectlClient {
    /// Create a new hivectl client.
    pub fn new(hivectl_path: Option<String>) -> Result<Self, HiveError> {
        let path = hivectl_path.unwrap_or_else(|| "hivectl".to_string());

        // Verify hivectl exists and answers `version`, with `-o json` or,
        // for older versions, without it.
        let probe = |args: &[&str]| {
            run_hivectl(&path, args, HIVECTL_TIMEOUT).map_err(|e| {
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

        Ok(Self {
            hivectl_path: path,
            hub_url: None,
            joined_hive: None,
        })
    }

    /// Set the hub URL for subsequent calls.
    pub fn set_hub(&mut self, hub: String) {
        self.hub_url = Some(hub);
    }

    /// Set the joined hive.
    pub fn set_hive(&mut self, hive: String) {
        self.joined_hive = Some(hive);
    }

    /// Run a hivectl command and return its stdout, failing on a non-zero
    /// exit, a timeout, or output carrying a token. stderr is returned in
    /// the error for the contributor to read. Tokens are never passed on
    /// the command line.
    fn run_raw(&self, args: &[&str]) -> Result<String, HiveError> {
        let command = || format!("hivectl {}", args.join(" "));
        let output = match run_hivectl(&self.hivectl_path, args, HIVECTL_TIMEOUT) {
            Ok(output) => output,
            Err(RunError::Spawn(e) | RunError::Io(e)) => return Err(HiveError::Io(e.to_string())),
            Err(RunError::TimedOut) => {
                return Err(HiveError::HivectlFailed {
                    command: command(),
                    code: -1,
                    stderr: format!("timed out after {}s", HIVECTL_TIMEOUT.as_secs()),
                });
            }
        };

        if contains_token(&output.stdout) || contains_token(&output.stderr) {
            return Err(HiveError::TokenLeaked);
        }

        if !output.status.success() {
            return Err(HiveError::HivectlFailed {
                command: command(),
                code: output.status.code().unwrap_or(-1),
                stderr: output.stderr,
            });
        }
        Ok(output.stdout)
    }

    /// Run a hivectl command with JSON output, returning parsed result.
    fn run_json<T: serde::de::DeserializeOwned>(
        &self,
        args: &[&str],
    ) -> Result<HivectlResult<T>, HiveError> {
        let args: Vec<&str> = args.iter().copied().chain(["-o", "json"]).collect();
        let stdout = self.run_raw(&args)?;
        serde_json::from_str(&stdout)
            .map_err(|e| HiveError::JsonParseFailed(format!("{}: {}", e, stdout)))
    }

    /// Run a hivectl command that changes state, where only success matters.
    fn run_checked(&self, args: &[&str]) -> Result<(), HiveError> {
        self.run_raw(args).map(|_| ())
    }

    /// Whether version `found` is at least `minimum`, comparing the numeric
    /// `major.minor.patch` components (a leading `v` and any `-pre` or
    /// `+build` suffix are ignored; missing components count as 0). A
    /// version that does not start with a number does not meet any minimum.
    fn version_meets_minimum(found: &str, minimum: &str) -> bool {
        match (parse_version(found), parse_version(minimum)) {
            (Some(found), Some(minimum)) => found >= minimum,
            _ => false,
        }
    }
}

/// Parse the numeric components of a version such as `v1.10.0-rc1`.
fn parse_version(version: &str) -> Option<[u64; 3]> {
    let version = version.trim();
    let version = version.strip_prefix('v').unwrap_or(version);
    let core = version.split(['-', '+']).next()?;
    let mut parts = [0u64; 3];
    let mut count = 0;
    for (slot, part) in parts.iter_mut().zip(core.split('.')) {
        *slot = part.parse().ok()?;
        count += 1;
    }
    (count > 0 && core.split('.').count() <= 3).then_some(parts)
}

impl Hive for HivectlClient {
    fn capabilities(&self) -> Result<Capabilities, HiveError> {
        // Get hivectl version and capabilities
        let version_output = self.run_json::<serde_json::Value>(&["version"])?;

        let hivectl_version = version_output
            .data
            .as_ref()
            .and_then(|v| v.get("version"))
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();

        // Check minimum version
        if !Self::version_meets_minimum(&hivectl_version, MIN_HIVECTL_VERSION) {
            return Err(HiveError::HivectlTooOld {
                found: hivectl_version.clone(),
                minimum: MIN_HIVECTL_VERSION.to_string(),
            });
        }

        // Get hivectl capabilities
        let caps_output = self.run_json::<serde_json::Value>(&["capabilities"])?;
        let hivectl_caps: Vec<String> = caps_output
            .data
            .as_ref()
            .and_then(|v| v.get("capabilities"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default();

        // If we have a joined hive, get hive capabilities
        let (_, hive_caps) = if let Some(hive) = &self.joined_hive {
            if let Some(_hub) = &self.hub_url {
                let hive_caps_output = self.run_json::<serde_json::Value>(&["hive", "capabilities", hive])?;
                let version = hive_caps_output
                    .data
                    .as_ref()
                    .and_then(|v| v.get("version"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());

                let caps = hive_caps_output
                    .data
                    .as_ref()
                    .and_then(|v| v.get("capabilities"))
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str())
                            .map(|s| s.to_string())
                            .collect()
                    })
                    .unwrap_or_default();

                (version, caps)
            } else {
                (None, vec![])
            }
        } else {
            (None, vec![])
        };

        // Map to Capabilities struct
        let mut capabilities = Capabilities::default();
        capabilities.hivectl_relay_control = hivectl_caps.contains(&"relay-control".to_string());
        capabilities.hivectl_json_output = hivectl_caps.contains(&"json-output".to_string());
        capabilities.hivectl_relays_in_list = hivectl_caps.contains(&"relays-in-list".to_string());
        capabilities.hivectl_version_caps = hivectl_caps.contains(&"version-caps".to_string());
        capabilities.hivectl_github_signin = hivectl_caps.contains(&"github-signin".to_string());

        if !hive_caps.is_empty() {
            // hive capabilities from array
            capabilities.hive_paused_state = hive_caps.contains(&"paused-state".to_string());
            capabilities.hive_hand_back = hive_caps.contains(&"hand-back".to_string());
            capabilities.hive_login_hold = hive_caps.contains(&"login-hold".to_string());
            capabilities.hive_quota_hold = hive_caps.contains(&"quota-hold".to_string());
            capabilities.hub_descriptions = hive_caps.contains(&"hub-descriptions".to_string());
            capabilities.registering_client = hive_caps.contains(&"registering-client".to_string());
            capabilities.fake_hub_fixture = hive_caps.contains(&"fake-hub".to_string());
            capabilities.claude_signin_in_container =
                hive_caps.contains(&"claude-signin-container".to_string());
        }

        // Profiles schema policy is a hivectl capability
        capabilities.profiles_schema_policy = hivectl_caps.contains(&"profiles-schema-policy".to_string());

        Ok(capabilities)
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
        let (tool, model, effort) = (tool.to_string(), model.to_string(), effort.to_string());
        http::block_on_http(&profile.hub, move |client| async move {
            client.check_model(&tool, &model, &effort).await
        })
    }

    fn join(&self, hub: &str, hive: &str) -> Result<HiveRef, HiveError> {
        // `hives add` registers with the hive and saves the profile in
        // hivectl's own store. Until it prints a JSON result
        // (docs/hive-changes/hivectl-json-and-capabilities.md), exit code 0
        // is success; the caller reads `hives list` back to confirm.
        // A hive that refuses the registration because access has not been
        // granted yet is waiting for its owner, not failing.
        self.run_checked(&["hives", "add", hive, "--hub", hub]).map_err(|e| match e {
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
        let output = self.run_json::<Value>(&["hive", "capabilities", hive])?;
        Ok(output
            .data
            .as_ref()
            .and_then(|v| v.get("version"))
            .and_then(Value::as_str)
            .map(str::to_string))
    }

    fn relay_start(&self, profile: &str, reserve_percent: u8) -> Result<(), HiveError> {
        // docs/hive-changes/hivectl-relay-control.md: the relay holds new
        // work itself once quota left falls to the reserve.
        let output = self.run_json::<serde_json::Value>(&[
            "relay",
            "start",
            profile,
            "--quota-reserve",
            &reserve_percent.to_string(),
        ])?;

        if !output.success {
            return Err(HiveError::Other(
                output.error.unwrap_or_else(|| "relay start failed".to_string()),
            ));
        }

        Ok(())
    }

    fn relay_status(&self) -> Result<RelayStatus, HiveError> {
        let output = self.run_json::<serde_json::Value>(&["relay", "status"])?;

        let data = output.data.ok_or_else(|| HiveError::JsonParseFailed("no data".to_string()))?;
        Ok(parse_relay_status(&data))
    }

    fn relay_pause(&self) -> Result<(), HiveError> {
        let output = self.run_json::<serde_json::Value>(&["relay", "pause"])?;

        if !output.success {
            return Err(HiveError::Other(
                output.error.unwrap_or_else(|| "relay pause failed".to_string()),
            ));
        }

        Ok(())
    }

    fn relay_resume(&self) -> Result<(), HiveError> {
        let output = self.run_json::<serde_json::Value>(&["relay", "resume"])?;

        if !output.success {
            return Err(HiveError::Other(
                output.error.unwrap_or_else(|| "relay resume failed".to_string()),
            ));
        }

        Ok(())
    }

    fn relay_drain(&self) -> Result<(), HiveError> {
        let output = self.run_json::<serde_json::Value>(&["relay", "drain"])?;

        if !output.success {
            return Err(HiveError::Other(
                output.error.unwrap_or_else(|| "relay drain failed".to_string()),
            ));
        }

        Ok(())
    }

    fn relay_hand_back(&self) -> Result<(), HiveError> {
        let output = self.run_json::<serde_json::Value>(&["relay", "hand-back"])?;

        if !output.success {
            return Err(HiveError::Other(
                output.error.unwrap_or_else(|| "relay hand-back failed".to_string()),
            ));
        }

        Ok(())
    }

    fn relay_stop(&self) -> Result<(), HiveError> {
        let output = self.run_json::<serde_json::Value>(&["relay", "stop"])?;

        if !output.success {
            return Err(HiveError::Other(
                output.error.unwrap_or_else(|| "relay stop failed".to_string()),
            ));
        }

        Ok(())
    }

    fn github_sign_in(&self, token: &str) -> Result<(), HiveError> {
        auth::store_github_sign_in(Command::new(&self.hivectl_path), token)
    }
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

    let current_task = ["current_task", "task"]
        .iter()
        .find_map(|key| data.get(*key).and_then(Value::as_object))
        .map(|task| {
            let field = |keys: &[&str]| keys.iter().find_map(|key| text(task.get(*key))).unwrap_or_default();
            let issue_or_pr = match task.get("number").and_then(Value::as_u64) {
                Some(number) => format!("#{number}"),
                None => field(&["issue_or_pr"]),
            };
            RelayTask {
                repository: field(&["repository", "repo"]),
                issue_or_pr,
                started_at: field(&["started_at"]),
            }
        });

    let quota = data
        .get("quota")
        .filter(|v| v.is_object())
        .and_then(|v| serde_json::from_value::<RelayQuota>(v.clone()).ok());

    RelayStatus {
        hive: first(&["hive"]).unwrap_or_default(),
        status: first(&["state", "status"]).unwrap_or_else(|| "unknown".to_string()),
        readiness,
        idle_reason: first(&["reason", "idle_reason"]),
        current_task,
        isolation: data.get("isolation").and_then(isolation_text),
        version: first(&["version"]),
        quota,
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
            Ok(JoinedHive {
                name: name.to_string(),
                hub: text("hub"),
                active: flag("active"),
                disabled: flag("disabled"),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hive::HiveError;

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
    fn version_comparison() {
        assert!(HivectlClient::version_meets_minimum("0.1.0", "0.1.0"));
        assert!(HivectlClient::version_meets_minimum("0.2.0", "0.1.0"));
        assert!(HivectlClient::version_meets_minimum("1.0.0", "0.1.0"));
        assert!(!HivectlClient::version_meets_minimum("0.0.9", "0.1.0"));
    }

    #[test]
    fn version_comparison_is_numeric() {
        assert!(HivectlClient::version_meets_minimum("1.10.0", "1.9.0"));
        assert!(!HivectlClient::version_meets_minimum("1.9.0", "1.10.0"));
        assert!(HivectlClient::version_meets_minimum("0.10.0", "0.9.5"));
        assert!(HivectlClient::version_meets_minimum(
            "v6.261.0-2-g5c43ffade",
            "0.1.0"
        ));
        assert!(HivectlClient::version_meets_minimum("0.1", "0.1.0"));
        assert!(!HivectlClient::version_meets_minimum("0.10.0", "0.10.1"));
        assert!(!HivectlClient::version_meets_minimum("unknown", "0.1.0"));
        assert!(!HivectlClient::version_meets_minimum("", "0.1.0"));
    }

    #[test]
    fn token_scan_looks_for_token_prefixes_only() {
        assert!(contains_token("leaked ghp_abc123"));
        assert!(contains_token("github_pat_11ABC"));
        assert!(contains_token("gho_xyz"));
        assert!(!contains_token("Error: token expired, log in again"));
        assert!(!contains_token("tokens remaining: 3"));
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
            match Command::new(&path).arg("--probe").status() {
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
            hub_url: None,
            joined_hive: None,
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
        let client = client_for(fake_hivectl("leak", "echo ghp_secret; exit 0"));
        assert!(matches!(
            client.run_json::<serde_json::Value>(&["relay", "status"]),
            Err(HiveError::TokenLeaked)
        ));
        let client = client_for(fake_hivectl("leak-err", "echo github_pat_x >&2; exit 1"));
        assert!(matches!(
            client.run_raw(&["hives", "list"]),
            Err(HiveError::TokenLeaked)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn json_runner_appends_output_flag() {
        let client = client_for(fake_hivectl(
            "json",
            r#"[ "$2 $3" = "-o json" ] && echo '{"success":true,"data":{"ok":1}}'"#,
        ));
        let result = client.run_json::<serde_json::Value>(&["version"]).unwrap();
        assert!(result.success);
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
}
