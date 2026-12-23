//! Running a program on the host. Inside the Flatpak sandbox the host's
//! programs (hivectl, podman, docker, gh, claude) are not visible, so they
//! run through `flatpak-spawn --host` (docs/spikes/flatpak-host-access.md).

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

/// The file Flatpak creates at the root of every sandbox.
const FLATPAK_INFO: &str = "/.flatpak-info";

/// Whether Forager runs inside a Flatpak sandbox.
pub fn in_flatpak() -> bool {
    Path::new(FLATPAK_INFO).exists()
}

/// A command that runs `program` on the host.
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
    if in_flatpak {
        let mut command = Command::new("flatpak-spawn");
        command.arg("--host").arg("--watch-bus");
        for (name, value) in env {
            command.arg(format!("--env={name}={value}"));
        }
        command.arg(program);
        command
    } else {
        let mut command = Command::new(program);
        command.envs(env.iter().copied());
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_flatpak_the_program_runs_directly() {
        let command = command_for(OsStr::new("hivectl"), false);
        assert_eq!(command.get_program(), "hivectl");
        assert_eq!(command.get_args().count(), 0);
    }

    #[test]
    fn inside_flatpak_the_program_runs_on_the_host() {
        let command = command_for(OsStr::new("hivectl"), true);
        assert_eq!(command.get_program(), "flatpak-spawn");
        let args: Vec<&str> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, ["--host", "--watch-bus", "hivectl"]);
    }

    /// `flatpak-spawn --host` does not pass the sandbox's environment to the
    /// host program, so added variables go to it as `--env=` arguments,
    /// before the program's name.
    #[test]
    fn inside_flatpak_added_environment_goes_to_flatpak_spawn() {
        let env = [("HIVE_CLIENT_NAME", "forager")];

        let command = command_with_env_for(OsStr::new("hivectl"), &env, false);
        assert_eq!(command.get_program(), "hivectl");
        assert_eq!(command.get_args().count(), 0);

        let command = command_with_env_for(OsStr::new("hivectl"), &env, true);
        assert_eq!(command.get_program(), "flatpak-spawn");
        let args: Vec<&str> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            ["--host", "--watch-bus", "--env=HIVE_CLIENT_NAME=forager", "hivectl"]
        );
    }
}
