//! Running a program on the host. Inside the Flatpak sandbox the host's
//! programs (hivectl, podman, docker, gh, claude) are not visible, so they
//! run through `flatpak-spawn --host` (docs/spikes/flatpak-host-access.md).

use crate::keys::Secret;
use serde::Deserialize;
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

/// The file Flatpak creates at the root of every sandbox.
const FLATPAK_INFO: &str = "/.flatpak-info";

/// Runs hivectl on the host with its arguments. `~/.local/bin`, where Forager
/// installs hivectl, is looked in last: some systems have that folder on the
/// `PATH` only after the next login, or never. Nothing is remembered, so a
/// hivectl installed while Forager runs is used at once. A missing one ends
/// with 127 and the words `flatpak-spawn` has for a missing program.
const RUN_HIVECTL: &str = r#"PATH="$PATH:$HOME/.local/bin"
command -v hivectl >/dev/null 2>&1 || {
  echo "hivectl: No such file or directory" >&2
  exit 127
}
exec hivectl "$@""#;

/// Whether Forager runs inside a Flatpak sandbox.
pub fn in_flatpak() -> bool {
    Path::new(FLATPAK_INFO).exists()
}

/// A command that runs `program` on the host. The program `hivectl` is also
/// found in `~/.local/bin` when that folder is not on the `PATH`.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    command_for(program.as_ref(), in_flatpak())
}

/// [`command`] with the sandbox check given, for tests. Outside Flatpak this
/// is `Command::new(program)`. Inside, it is `flatpak-spawn --host
/// --watch-bus program`: `--watch-bus` ends the host process when
/// flatpak-spawn exits, so a timeout that kills flatpak-spawn also ends the
/// program it started.
pub(crate) fn command_for(program: &OsStr, in_flatpak: bool) -> Command {
    command_with_env_for(program, &[], in_flatpak)
}

/// A command that runs `program` on the host with `env` added to the
/// program's environment.
pub fn command_with_env(program: impl AsRef<OsStr>, env: &[(&str, &str)]) -> Command {
    command_with_env_for(program.as_ref(), env, in_flatpak())
}

/// [`command_with_env`] with the sandbox check given, for tests. Outside
/// Flatpak the variables are set on the command. Inside, `flatpak-spawn
/// --host` does not pass the sandbox's environment to the host program, so
/// each variable goes to it as an `--env=NAME=VALUE` argument, which must
/// come before the program's name.
pub(crate) fn command_with_env_for(
    program: &OsStr,
    env: &[(&str, &str)],
    in_flatpak: bool,
) -> Command {
    let hivectl = program == "hivectl";
    let start = if hivectl { OsStr::new("sh") } else { program };
    let mut command = if in_flatpak {
        let mut command = Command::new("flatpak-spawn");
        command.arg("--host").arg("--watch-bus");
        for (name, value) in env {
            command.arg(format!("--env={name}={value}"));
        }
        command.arg(start);
        command
    } else {
        let mut command = Command::new(start);
        command.envs(env.iter().copied());
        command
    };
    if hivectl {
        // The last one is the shell's `$0`, not an argument for hivectl.
        command.args(["-c", RUN_HIVECTL, "hivectl"]);
    }
    command
}

/// [`command_with_env`] with `secrets` added as well. Programs can read each
/// other's command lines, so a secret is on none: outside Flatpak it is set on
/// the command, and inside it goes to `flatpak-spawn` through a pipe.
pub(crate) fn command_with_secrets(
    program: impl AsRef<OsStr>,
    env: &[(&str, &str)],
    secrets: &[(String, Secret)],
) -> std::io::Result<Command> {
    command_with_secrets_for(program.as_ref(), env, secrets, in_flatpak())
}

/// [`command_with_secrets`] with the sandbox check given, for tests. The
/// command inside Flatpak can be run once: running it empties the pipe.
fn command_with_secrets_for(
    program: &OsStr,
    env: &[(&str, &str)],
    secrets: &[(String, Secret)],
    in_flatpak: bool,
) -> std::io::Result<Command> {
    #[cfg(unix)]
    if in_flatpak && !secrets.is_empty() {
        use std::io::Write;
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;

        // What `env -0` prints. The keys fit the pipe (`MAX_KEY_LENGTH`), so
        // it is filled before anything reads it.
        let (reader, mut writer) = std::io::pipe()?;
        for (name, secret) in secrets {
            writer.write_all(format!("{name}={}\0", secret.reveal()).as_bytes())?;
        }
        drop(writer);
        let plain = command_with_env_for(program, env, true);
        let mut command = Command::new(plain.get_program());
        command.arg(format!("--env-fd={}", reader.as_raw_fd()));
        command.args(plain.get_args());
        // Only this child keeps the pipe over its exec: another program
        // Forager starts at the same moment must not get it.
        // SAFETY: fcntl may be called between fork and exec.
        unsafe {
            command.pre_exec(move || {
                if libc::fcntl(reader.as_raw_fd(), libc::F_SETFD, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        return Ok(command);
    }
    let mut command = command_with_env_for(program, env, in_flatpak);
    command.envs(secrets.iter().map(|(name, secret)| (name, secret.reveal())));
    Ok(command)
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

    /// What `hivectl -c script` prints on a host with this `HOME` and `PATH`.
    /// The hivectl there is a link to the shell, so it runs `script`.
    fn as_hivectl(home: &Path, path: &str, script: &str) -> std::process::Output {
        command_for(OsStr::new("hivectl"), false)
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
    fn inside_flatpak_hivectl_is_looked_for_on_the_host() {
        let mut command = command_for(OsStr::new("hivectl"), true);
        command.arg("version");
        assert_eq!(command.get_program(), "flatpak-spawn");
        let args: Vec<&str> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args.len(), 7, "{args:?}");
        assert_eq!(args[..4], ["--host", "--watch-bus", "sh", "-c"]);
        assert_eq!(args[5..], ["hivectl", "version"]);
    }

    #[test]
    fn outside_flatpak_the_program_runs_directly() {
        let command = command_for(OsStr::new("podman"), false);
        assert_eq!(command.get_program(), "podman");
        assert_eq!(command.get_args().count(), 0);
    }

    #[test]
    fn inside_flatpak_the_program_runs_on_the_host() {
        let command = command_for(OsStr::new("podman"), true);
        assert_eq!(command.get_program(), "flatpak-spawn");
        let args: Vec<&str> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, ["--host", "--watch-bus", "podman"]);
    }

    /// `flatpak-spawn --host` does not pass the sandbox's environment to the
    /// host program, so added variables go to it as `--env=` arguments,
    /// before the program's name.
    #[test]
    fn inside_flatpak_added_environment_goes_to_flatpak_spawn() {
        let env = [("HIVE_CLIENT_NAME", "forager")];

        let command = command_with_env_for(OsStr::new("podman"), &env, false);
        assert_eq!(command.get_program(), "podman");
        assert_eq!(command.get_args().count(), 0);

        let command = command_with_env_for(OsStr::new("podman"), &env, true);
        assert_eq!(command.get_program(), "flatpak-spawn");
        let args: Vec<&str> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            ["--host", "--watch-bus", "--env=HIVE_CLIENT_NAME=forager", "podman"]
        );
    }

    fn planted() -> Vec<(String, Secret)> {
        vec![
            ("OPENROUTER_API_KEY".into(), Secret::new("made-up=key \"$x\"")),
            ("LLM_API_KEY".into(), Secret::new("second-made-up-key")),
        ]
    }

    /// Every program on the computer can read a command line. A key goes to
    /// `flatpak-spawn` through a pipe instead, which gets it whole.
    #[cfg(unix)]
    #[test]
    fn inside_flatpak_a_secret_goes_through_a_pipe() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let spawn = dir.path().join("flatpak-spawn");
        // Prints its arguments, then the variables from the descriptor.
        let script = "#!/bin/bash\necho \"$*\"; fd=${1#--env-fd=}; tr '\\0' '\\n' <&$fd\n";
        std::fs::write(&spawn, script).unwrap();
        std::fs::set_permissions(&spawn, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}:/usr/bin:/bin", dir.path().display());

        let output = (0..50)
            .find_map(|_| {
                let mut command = command_with_secrets_for(
                    OsStr::new("podman"),
                    &[("HIVE_CLIENT_NAME", "forager")],
                    &planted(),
                    true,
                )
                .unwrap();
                // Another test's fork can hold the script open for a moment.
                let output = command.env("PATH", &path).output().ok();
                std::thread::sleep(std::time::Duration::from_millis(if output.is_none() { 20 } else { 0 }));
                output
            })
            .expect("the stand-in flatpak-spawn did not run");
        let printed = String::from_utf8(output.stdout).unwrap();
        let (args, variables) = printed.split_once('\n').unwrap();
        let args: Vec<&str> = args.split(' ').collect();
        assert_eq!(
            args[1..],
            ["--host", "--watch-bus", "--env=HIVE_CLIENT_NAME=forager", "podman"],
            "{printed}"
        );
        assert_eq!(
            variables,
            "OPENROUTER_API_KEY=made-up=key \"$x\"\nLLM_API_KEY=second-made-up-key\n"
        );
    }

    #[test]
    fn outside_flatpak_a_secret_is_set_on_the_command() {
        let command =
            command_with_secrets_for(OsStr::new("podman"), &[], &planted(), false).unwrap();
        assert_eq!(command.get_program(), "podman");
        assert_eq!(command.get_args().count(), 0);
        assert_eq!(command.get_envs().count(), 2);
    }
}
