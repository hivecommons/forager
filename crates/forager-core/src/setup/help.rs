//! What the first-run page shows with a step that is still to do: the
//! command to run, and where to read more.

use serde::Serialize;

/// What helps with a setup check that fails. The check's own `fix` is the
/// sentence above it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Help {
    /// The step in a few words, for the line beside Continue.
    pub todo: &'static str,
    /// The command to run in a terminal, which the page offers to copy.
    pub command: Option<&'static str>,
    /// A sentence below the command.
    pub note: Option<String>,
    /// The page to read more on.
    pub link: Option<Link>,
}

/// The pages the first-run page links to. Only the name goes to the
/// frontend: it has the addresses itself (`LINKS` in `ui/setup-steps.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    PodmanInstall,
    PodmanIds,
    PodmanErrors,
    HivectlYourself,
    HivectlInstall,
    ClaudeInstall,
    GithubSignup,
}

/// Prints the host's os-release and, for a system that comes as an image,
/// one line more. Such a system's package manager cannot install into it.
pub const SYSTEM_SCRIPT: &str = "cat /etc/os-release 2>/dev/null || cat /usr/lib/os-release 2>/dev/null; if [ -e /run/ostree-booted ]; then echo; echo FORAGER_IMAGE_BASED=1; fi; true";

/// How Podman gets onto the host.
#[derive(Debug, PartialEq, Eq)]
pub enum PodmanInstall {
    /// With this command, on the system of this name.
    Command { command: &'static str, system: String },
    /// It is part of the system's image.
    PartOfTheSystem,
    /// Forager has no command for this system.
    Unknown,
}

/// Systems that are like one below, but cannot be changed by its package
/// manager.
const READ_ONLY_SYSTEMS: [&str; 5] =
    ["steamos", "opensuse-microos", "opensuse-aeon", "opensuse-kalpa", "opensuse-leap-micro"];

/// How to install Podman on the host that printed `system` for
/// [`SYSTEM_SCRIPT`].
pub fn podman_install(system: &str) -> PodmanInstall {
    let value = |key: &str| {
        system
            .lines()
            .find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('='))
            .map(|value| value.trim_matches(['"', '\'']))
            .filter(|value| !value.is_empty())
    };
    if value("FORAGER_IMAGE_BASED").is_some() {
        return PodmanInstall::PartOfTheSystem;
    }
    let id = value("ID").unwrap_or_default();
    if READ_ONLY_SYSTEMS.contains(&id) {
        return PodmanInstall::Unknown;
    }
    // The system itself first, then what it says it is like, closest first.
    let command = std::iter::once(id)
        .chain(value("ID_LIKE").unwrap_or_default().split_whitespace())
        .find_map(|id| match id {
            "fedora" => Some("sudo dnf install podman"),
            "debian" | "ubuntu" => Some("sudo apt install podman"),
            "arch" => Some("sudo pacman -S podman"),
            "opensuse" | "suse" | "opensuse-leap" | "opensuse-tumbleweed" => {
                Some("sudo zypper install podman")
            }
            _ => None,
        });
    match command {
        Some(command) => PodmanInstall::Command {
            command,
            system: value("NAME").unwrap_or("your system").to_owned(),
        },
        None => PodmanInstall::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(system: &str) -> Option<(&'static str, String)> {
        match podman_install(system) {
            PodmanInstall::Command { command, system } => Some((command, system)),
            _ => None,
        }
    }

    #[test]
    fn each_system_gets_the_command_of_its_package_manager() {
        for (system, install, name) in [
            ("NAME=\"Fedora Linux\"\nID=fedora\n", "sudo dnf install podman", "Fedora Linux"),
            ("NAME=\"CentOS Stream\"\nID=\"centos\"\nID_LIKE=\"rhel fedora\"\n", "sudo dnf install podman", "CentOS Stream"),
            ("NAME=\"Debian GNU/Linux\"\nID=debian\n", "sudo apt install podman", "Debian GNU/Linux"),
            ("NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\nID_LIKE=debian\n", "sudo apt install podman", "Ubuntu"),
            ("NAME=\"Linux Mint\"\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\n", "sudo apt install podman", "Linux Mint"),
            ("NAME=\"Arch Linux\"\nID=arch\n", "sudo pacman -S podman", "Arch Linux"),
            ("NAME='Manjaro Linux'\nID=manjaro\nID_LIKE=arch\n", "sudo pacman -S podman", "Manjaro Linux"),
            ("NAME=\"openSUSE Tumbleweed\"\nID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n", "sudo zypper install podman", "openSUSE Tumbleweed"),
            ("ID=fedora\n", "sudo dnf install podman", "your system"),
        ] {
            assert_eq!(command(system), Some((install, name.to_owned())), "{system}");
        }
    }

    #[test]
    fn an_image_based_system_never_gets_a_package_manager_command() {
        let silverblue = "NAME=\"Fedora Linux\"\nID=fedora\nVARIANT_ID=silverblue\n\nFORAGER_IMAGE_BASED=1\n";
        let aurora = "NAME=\"Aurora\"\nID=aurora\nID_LIKE=\"fedora\"\n\nFORAGER_IMAGE_BASED=1\n";
        for system in [silverblue, aurora] {
            assert_eq!(podman_install(system), PodmanInstall::PartOfTheSystem, "{system}");
        }
    }

    #[test]
    fn a_system_without_a_known_command_gets_none() {
        for system in [
            "",
            "not an os-release",
            "NAME=NixOS\nID=nixos\n",
            "NAME=\"Alpine Linux\"\nID=alpine\n",
            "NAME=SteamOS\nID=steamos\nID_LIKE=arch\n",
            "NAME=\"openSUSE MicroOS\"\nID=\"opensuse-microos\"\nID_LIKE=\"suse opensuse\"\n",
            "NAME=Fedora\nVARIANT_ID=fedora\n",
        ] {
            assert_eq!(podman_install(system), PodmanInstall::Unknown, "{system}");
        }
    }

    #[test]
    fn the_script_prints_this_systems_os_release() {
        let output = std::process::Command::new("sh").args(["-c", SYSTEM_SCRIPT]).output().unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).lines().any(|line| line.starts_with("ID=")));
    }

    #[test]
    fn a_link_goes_to_the_frontend_by_name() {
        let help = Help { todo: "x", link: Some(Link::PodmanInstall), ..Help::default() };
        assert_eq!(serde_json::to_value(help).unwrap()["link"], "podman_install");
    }
}
