//! Collects the diagnostics: versions, the system, what the relays do, and the
//! names that must not be in the report.

#[cfg(test)]
mod tests;

use super::facts::{read_log, Facts, RelayFact};
use super::remove::Private;
use crate::hive::hivectl::{auth, HivectlClient};
use crate::hive::Hive;
use crate::state::ForagerState;
use crate::version::BuildCommit;
use std::path::Path;
use std::time::Duration;
use tokio::{process::Command, time::timeout};

/// Collect the diagnostics. `state` is the background service's, `log_dir`
/// the folder of the log and `login` the contributor's on GitHub, if known.
pub async fn collect(
    state: Option<&ForagerState>,
    log_dir: Option<&Path>,
    login: Option<String>,
) -> Facts {
    let hivectl_path = crate::settings::hivectl_path();
    let hivectl = auth::hivectl_program(hivectl_path.as_deref()).to_owned();
    let (hivectl, docker, podman, (_, stored), joined) = tokio::join!(
        printed(&hivectl, &["version", "-o", "json"]),
        printed("docker", &["info", "--format", "{{.ServerVersion}}"]),
        printed("podman", &["--version"]),
        auth::credential(),
        tokio::task::spawn_blocking(|| HivectlClient::lazy(hivectl_path).joined_hives().ok()),
    );
    let mut private = from_state(state);
    for hive in joined.ok().flatten().unwrap_or_default() {
        private.hives.push(hive.name);
        private.relays.extend(hive.relays);
        private.addresses.push(host_of(&hive.hub));
    }
    private.logins.extend(login.into_iter().chain(stored));
    let variable = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    private.homes.extend(variable("HOME"));
    let home_name = |home: &String| Some(Path::new(home).file_name()?.to_str()?.to_string());
    private
        .user
        .extend(private.homes.first().and_then(home_name));
    private
        .user
        .extend(["USER", "LOGNAME"].into_iter().filter_map(variable));
    let computer = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let computer = computer.trim();
    private.computer = vec![
        computer.into(),
        computer.split('.').next().unwrap_or("").into(),
    ];

    let install = if crate::host::in_flatpak() {
        "Flatpak"
    } else {
        "not a Flatpak"
    };
    // Inside the Flatpak /etc/os-release is the runtime's.
    let release = ["/run/host/os-release", "/etc/os-release"]
        .iter()
        .find_map(|file| std::fs::read_to_string(file).ok());
    let system = vec![
        forager(install, crate::version::build_commit()),
        format!("hivectl {}", hivectl_version(hivectl.as_deref())),
        containers(docker.as_deref(), podman.as_deref()),
        distribution(&release.unwrap_or_default()),
        format!(
            "Desktop: {}, {}",
            variable("XDG_CURRENT_DESKTOP")
                .as_deref()
                .unwrap_or("unknown"),
            variable("XDG_SESSION_TYPE")
                .as_deref()
                .unwrap_or("unknown session type"),
        ),
    ];
    Facts {
        system,
        relays: state.map(relays),
        log: log_dir.map(read_log).unwrap_or_default(),
        private,
    }
}

/// What a program on the host prints, or `None` when it fails or takes too
/// long.
async fn printed(program: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::from(crate::host::command(program));
    let output = timeout(
        Duration::from_secs(5),
        command.args(args).kill_on_drop(true).output(),
    );
    let output = output
        .await
        .ok()?
        .ok()
        .filter(|output| output.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Some(text).filter(|text| !text.is_empty())
}

fn forager(install: &str, build: Option<BuildCommit>) -> String {
    let version = format!("Forager {} ({install})", env!("CARGO_PKG_VERSION"));
    match build {
        Some(BuildCommit { commit, modified, .. }) => {
            let changes = if modified { " with local changes" } else { "" };
            format!("{version}, commit {commit}{changes}")
        }
        None => version,
    }
}

fn hivectl_version(printed: Option<&str>) -> String {
    let Some(printed) = printed else {
        return "not found".into();
    };
    let version: serde_json::Value = serde_json::from_str(printed).unwrap_or_default();
    let named = ["hivectl_version", "version"]
        .iter()
        .find_map(|key| version.get(key)?.as_str());
    named.unwrap_or("of an unknown version").to_string()
}

fn containers(docker: Option<&str>, podman: Option<&str>) -> String {
    let docker = docker.map(|version| format!("Docker {version}"));
    let podman =
        podman.map(|text| format!("Podman {}", text.trim_start_matches("podman version ")));
    let found: Vec<String> = docker.into_iter().chain(podman).collect();
    if found.is_empty() {
        "No container program answers".into()
    } else {
        found.join(", ")
    }
}

fn distribution(os_release: &str) -> String {
    let name = os_release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="));
    name.map_or("An unknown Linux".into(), |name| {
        name.trim_matches(['"', '\'']).to_string()
    })
}

fn relays(state: &ForagerState) -> Vec<RelayFact> {
    let fact = |name: &str, mode, reason: Option<&crate::Reason>| RelayFact {
        name: name.to_string(),
        doing: match reason {
            Some(reason) => format!("{mode:?} ({})", reason.code()),
            None => format!("{mode:?}"),
        },
    };
    // Without a relay, why the chosen hive has none.
    let hive = state.hive.iter().filter(|_| state.relays.is_empty());
    let hive = hive.map(|hive| fact(&hive.hive_name, state.mode, state.reason.as_ref()));
    // One that ended by itself is told too: it may be what the report is about.
    let relays = state.relays.iter().chain(&state.ended);
    hive.chain(relays.map(|relay| fact(&relay.name, relay.mode, relay.reason.as_ref())))
        .collect()
}

/// The address of a hive without the scheme and the path.
fn host_of(address: &str) -> String {
    let address = address.split_once("://").map_or(address, |(_, rest)| rest);
    address.split('/').next().unwrap_or("").to_string()
}

/// The names the background service knows.
fn from_state(state: Option<&ForagerState>) -> Private {
    let mut private = Private::default();
    let Some(state) = state else {
        return private;
    };
    if let Some(hive) = &state.hive {
        private.hives.push(hive.hive_name.clone());
        private.addresses.push(host_of(&hive.hub_url));
    }
    private
        .addresses
        .extend(state.tool_addresses.values().map(|address| host_of(address)));
    private
        .relays
        .extend(state.relays.iter().chain(&state.ended).map(|relay| relay.name.clone()));
    private
        .relays
        .extend(state.starting.iter().map(|starting| starting.relay.clone()));
    let mut roles: Vec<String> = state.relay_roles.keys().cloned().collect();
    roles.sort();
    private.relays.extend(roles);
    let named = state.relays.iter().filter_map(|relay| relay.task.as_ref());
    private.repositories = state
        .task
        .iter()
        .chain(named)
        .map(|task| task.repository.clone())
        .collect();
    private
}
