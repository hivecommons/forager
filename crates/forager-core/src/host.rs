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
    if in_flatpak {
        let mut command = Command::new("flatpak-spawn");
        command.arg("--host").arg("--watch-bus").arg(program);
        command
    } else {
        Command::new(program)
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
}
