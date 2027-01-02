//! Commands run on the contributor's computer.

use crate::keys::Secret;
use serde::Deserialize;
use std::ffi::OsStr;
use std::process::Command;

/// Runs hivectl on the host with its arguments. `~/.local/bin`, where Forager
/// installs hivectl, is looked in last: some systems have that folder on the
/// `PATH` only after the next login, or never. Nothing is remembered, so a
/// hivectl installed while Forager runs is used at once. A missing one ends
/// with 127 and a missing-program error.
const RUN_HIVECTL: &str = r#"PATH="$PATH:$HOME/.local/bin"
command -v hivectl >/dev/null 2>&1 || {
  echo "hivectl: No such file or directory" >&2
  exit 127
}
exec hivectl "$@""#;

/// A command that also finds hivectl in the user's local bin directory.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    command_with_env(program, &[])
}

/// A command with extra environment variables.
pub fn command_with_env(program: impl AsRef<OsStr>, env: &[(&str, &str)]) -> Command {
    let program = program.as_ref();
    let mut command = if program == "hivectl" {
        let mut shell = Command::new("sh");
        // The last one is the shell's $0, not an argument for hivectl.
        shell.args(["-c", RUN_HIVECTL, "hivectl"]);
        shell
    } else {
        Command::new(program)
    };
    command.envs(env.iter().copied());
    command
}

/// Give secrets to the child in its environment, away from its command line.
pub(crate) fn command_with_secrets(
    program: impl AsRef<OsStr>,
    env: &[(&str, &str)],
    secrets: &[(String, Secret)],
) -> Command {
    let mut command = command_with_env(program, env);
    command.envs(secrets.iter().map(|(name, secret)| (name, secret.reveal())));
    command
}

/// Whether the Podman behind this `podman info --format json` report can
/// map the IDs an image needs: `None` when it is not such a report.
///
/// Rootless Podman without entries in /etc/subuid and /etc/subgid still
/// runs, and `podman info` still exits 0, but only the user's own ID is
/// mapped into its namespace (`host.idMappings` has one ID). An image with
/// files of a second user, as hive's relay image has, then cannot be
/// unpacked. Podman run by root reports no mappings and needs none.
pub fn podman_maps_subordinate_ids(info: &[u8]) -> Option<bool> {
    #[derive(Deserialize)]
    struct Info {
        host: Host,
    }
    #[derive(Deserialize)]
    struct Host {
        #[serde(rename = "idMappings")]
        id_mappings: Option<IdMappings>,
    }
    #[derive(Deserialize)]
    struct IdMappings {
        uidmap: Option<Vec<IdMap>>,
        gidmap: Option<Vec<IdMap>>,
    }
    #[derive(Deserialize)]
    struct IdMap {
        size: u64,
    }
    fn more_than_one_id(map: Option<Vec<IdMap>>) -> bool {
        // No mappings at all is Podman run by root.
        map.filter(|map| !map.is_empty())
            .is_none_or(|map| map.iter().map(|range| range.size).sum::<u64>() > 1)
    }

    let info: Info = serde_json::from_slice(info).ok()?;
    Some(info.host.id_mappings.is_none_or(|mappings| {
        more_than_one_id(mappings.uidmap) && more_than_one_id(mappings.gidmap)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// What `hivectl -c script` prints on a host with this `HOME` and `PATH`.
    /// The hivectl there is a link to the shell, so it runs `script`.
    fn as_hivectl(home: &Path, path: &str, script: &str) -> std::process::Output {
        command("hivectl")
            .args(["-c", script])
            .env("HOME", home)
            .env("PATH", path)
            .output()
            .unwrap()
    }

    fn link_hivectl(dir: &Path) -> String {
        std::fs::create_dir_all(dir).unwrap();
        let link = dir.join("hivectl");
        std::os::unix::fs::symlink("/bin/sh", &link).unwrap();
        format!("{}\n", link.display())
    }

    /// Some systems add `~/.local/bin` to the `PATH` only at a login, or
    /// never, and Forager installs hivectl there.
    #[test]
    fn hivectl_is_found_in_local_bin_when_it_is_not_on_the_path() {
        let home = tempfile::tempdir().unwrap();
        let which = "command -v hivectl";

        let missing = as_hivectl(home.path(), "/usr/bin:/bin", which);
        assert_eq!(missing.status.code(), Some(127));
        let said = String::from_utf8_lossy(&missing.stderr).into_owned();
        assert!(said.contains("No such file or directory"), "{said}");

        // hivectl finds itself, and the other programs there, as well.
        let installed = link_hivectl(&home.path().join(".local/bin"));
        let found = as_hivectl(home.path(), "/usr/bin:/bin", which);
        assert_eq!(String::from_utf8_lossy(&found.stdout), installed);

        // One on the PATH is used first.
        let elsewhere = home.path().join("elsewhere");
        let first = link_hivectl(&elsewhere);
        let path = format!("/usr/bin:/bin:{}", elsewhere.display());
        let found = as_hivectl(home.path(), &path, which);
        assert_eq!(String::from_utf8_lossy(&found.stdout), first);
    }

    #[test]
    fn the_program_runs_directly() {
        let command = command("podman");
        assert_eq!(command.get_program(), "podman");
        assert_eq!(command.get_args().count(), 0);
    }

    fn planted() -> Vec<(String, Secret)> {
        vec![
            (
                "OPENROUTER_API_KEY".into(),
                Secret::new("made-up=key \"$x\""),
            ),
            ("LLM_API_KEY".into(), Secret::new("second-made-up-key")),
        ]
    }

    /// Every program on the computer can read a command line.
    #[cfg(unix)]
    #[test]
    fn a_secret_is_set_on_the_command() {
        let command = command_with_secrets("podman", &[], &planted());
        assert_eq!(command.get_program(), "podman");
        assert_eq!(command.get_args().count(), 0);
        assert_eq!(command.get_envs().count(), 2);
    }
}
