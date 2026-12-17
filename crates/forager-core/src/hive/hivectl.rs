//! hivectl runner with machine-readable output and capability checks.

use crate::hive::{
    http, Admission, Capabilities, Hive, HiveError, HiveListing, HiveRef, HivectlResult, JoinedHive,
    RelayStatus, RelayTask, MIN_HIVECTL_VERSION,
};
use std::process::{Command, Stdio};

pub mod auth;

/// Real hivectl implementation.
pub struct HivectlClient {
    hivectl_path: String,
    hub_url: Option<String>,
    joined_hive: Option<String>,
}

impl HivectlClient {
    /// Create a new hivectl client.
    pub fn new(hivectl_path: Option<String>) -> Result<Self, HiveError> {
        let path = hivectl_path.unwrap_or_else(|| "hivectl".to_string());

        // Verify hivectl exists and get version
        let output = Command::new(&path)
            .arg("version")
            .arg("-o")
            .arg("json")
            .output()
            .map_err(|e| HiveError::HivectlNotFound(format!("{}: {}", path, e)))?;

        if !output.status.success() {
            // Try without -o json for older versions
            let output = Command::new(&path)
                .arg("version")
                .output()
                .map_err(|e| HiveError::HivectlNotFound(format!("{}: {}", path, e)))?;

            if !output.status.success() {
                return Err(HiveError::HivectlNotFound(format!(
                    "hivectl 'version' command failed: {}",
                    String::from_utf8_lossy(&output.stderr)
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

    /// Run a hivectl command with JSON output, returning parsed result.
    fn run_json<T: serde::de::DeserializeOwned>(
        &self,
        args: &[&str],
    ) -> Result<HivectlResult<T>, HiveError> {
        let mut cmd = Command::new(&self.hivectl_path);
        cmd.args(args);
        cmd.arg("-o");
        cmd.arg("json");
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        // Never pass tokens on command line
        let output = cmd.output().map_err(|e| HiveError::Io(e.to_string()))?;

        let stderr = String::from_utf8_lossy(&output.stderr).to_string();

        // Check for token leakage in stderr
        if stderr.contains("ghp_") || stderr.contains("github_pat_") || stderr.contains("token") {
            return Err(HiveError::TokenLeaked);
        }

        if !output.status.success() {
            return Err(HiveError::HivectlFailed {
                command: format!("hivectl {}", args.join(" ")),
                code: output.status.code().unwrap_or(-1),
                stderr: stderr.clone(),
            });
        }

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();

        // Check for token leakage in stdout
        if stdout.contains("ghp_") || stdout.contains("github_pat_") {
            return Err(HiveError::TokenLeaked);
        }

        let result: HivectlResult<T> = serde_json::from_str(&stdout).map_err(|e| {
            HiveError::JsonParseFailed(format!("{}: {}", e, stdout))
        })?;

        Ok(result)
    }

    /// Run a hivectl command and return its stdout, failing on a non-zero
    /// exit. stderr is returned in the error for the contributor to read.
    fn run_raw(&self, args: &[&str]) -> Result<String, HiveError> {
        let output = Command::new(&self.hivectl_path)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| HiveError::Io(e.to_string()))?;

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if [&stdout, &stderr]
            .iter()
            .any(|text| text.contains("ghp_") || text.contains("github_pat_"))
        {
            return Err(HiveError::TokenLeaked);
        }

        if !output.status.success() {
            return Err(HiveError::HivectlFailed {
                command: format!("hivectl {}", args.join(" ")),
                code: output.status.code().unwrap_or(-1),
                stderr,
            });
        }
        Ok(stdout)
    }

    /// Run a hivectl command that changes state, where only success matters.
    fn run_checked(&self, args: &[&str]) -> Result<(), HiveError> {
        self.run_raw(args).map(|_| ())
    }

    /// Parse version string and compare.
    fn version_meets_minimum(found: &str, minimum: &str) -> bool {
        // Simple version comparison - in practice use semver crate
        // For now, just check if found contains minimum as prefix or is >=
        found.starts_with(minimum) || found > minimum
    }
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

    fn relay_start(&self, profile: &str, reserve_percent: u8) -> Result<(), HiveError> {
        let output = self.run_json::<serde_json::Value>(&[
            "relay",
            "start",
            "--profile",
            profile,
            "--reserve",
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

        let hive = data
            .get("hive")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let status = data
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();

        let readiness = data
            .get("readiness")
            .and_then(|v| v.as_object())
            .map(|obj| {
                obj.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                    .collect()
            })
            .unwrap_or_default();

        let idle_reason = data.get("idle_reason").and_then(|v| v.as_str()).map(|s| s.to_string());

        let current_task = data.get("current_task").and_then(|v| {
            v.as_object().map(|obj| RelayTask {
                repository: obj
                    .get("repository")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                issue_or_pr: obj
                    .get("issue_or_pr")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                started_at: obj
                    .get("started_at")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        });

        let isolation = data.get("isolation").and_then(|v| v.as_str()).map(|s| s.to_string());
        let version = data.get("version").and_then(|v| v.as_str()).map(|s| s.to_string());

        Ok(RelayStatus {
            hive,
            status,
            readiness,
            idle_reason,
            current_task,
            isolation,
            version,
        })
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
}
