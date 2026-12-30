use super::*;
use std::future::ready;

/// `podman info --format json` (the part the check reads) from rootless
/// Podman 6.2.1 with entries in /etc/subuid and /etc/subgid.
const ROOTLESS_WITH_SUBORDINATE_IDS: &str = r#"{"host":{"idMappings":{
    "gidmap":[{"container_id":0,"host_id":1000,"size":1},{"container_id":1,"host_id":524288,"size":65536}],
    "uidmap":[{"container_id":0,"host_id":1000,"size":1},{"container_id":1,"host_id":524288,"size":65536}]},
    "security":{"rootless":true}}}"#;
/// The same without those entries: Podman warns ("Using rootless single
/// mapping into the namespace"), exits 0 and maps the user's own ID only.
const ROOTLESS_SINGLE_MAPPING: &str = r#"{"host":{"idMappings":{
    "gidmap":[{"container_id":0,"host_id":1000,"size":1}],
    "uidmap":[{"container_id":0,"host_id":1000,"size":1}]},
    "security":{"rootless":true}}}"#;
/// Podman run by root has no mappings to report.
const ROOTFUL: &str =
    r#"{"host":{"idMappings":{"gidmap":null,"uidmap":null},"security":{"rootless":false}}}"#;

/// What answers to `docker` on the fake host.
#[derive(Clone, Copy)]
enum Docker {
    NotInstalled,
    /// Docker with its daemon answering.
    Running,
    /// The docker client with no daemon to talk to.
    DaemonDown,
    /// The podman-docker package: `docker` runs Podman.
    PodmanStandIn,
}

/// A host for the runtime check. `run` answers as the host's programs
/// do: what a command prints when it exits 0, `None` when it fails or
/// the program is not installed.
#[derive(Clone, Copy)]
struct Host {
    podman_installed: bool,
    /// What `podman info --format json` prints; `None` when it fails.
    podman_info: Option<&'static str>,
    docker: Docker,
    /// What [`SYSTEM_SCRIPT`] prints; `None` when there is no `sh`.
    system: Option<&'static str>,
}

impl Host {
    fn podman(self, args: &[&str]) -> Option<&'static str> {
        if !self.podman_installed {
            return None;
        }
        match args {
            // Answers without setting up the rootless user namespace.
            ["version"] | ["--version"] => Some("podman version 6.2.1\n"),
            ["info", "--format", "json"] => self.podman_info,
            // Exit 125: an unknown command, or a template Podman cannot fill.
            _ => None,
        }
    }

    fn run(self, program: &str, args: &[&str]) -> Option<Vec<u8>> {
        let printed = match (program, self.docker) {
            ("podman", _) | ("docker", Docker::PodmanStandIn) => self.podman(args),
            ("sh", _) => self.system,
            ("docker", Docker::Running) => match args {
                ["version"] | ["--version"] => Some("Docker version 29.1.3\n"),
                ["info", "--format", "{{.ServerVersion}}"] => Some("29.1.3\n"),
                _ => None,
            },
            ("docker", Docker::DaemonDown) => match args {
                ["--version"] => Some("Docker version 29.1.3\n"),
                // `docker info` with a format still exits 0 without a
                // daemon: the error goes to stderr and the template
                // prints an empty line. `docker version` exits 1.
                ["info", "--format", _] => Some("\n"),
                _ => None,
            },
            _ => None,
        };
        printed.map(|text| text.as_bytes().to_vec())
    }

    async fn step(self) -> Step {
        container_runtime_with(|program, args| ready(self.run(program, args))).await
    }

    async fn check(self) -> CheckResult {
        self.step().await.check
    }
}

fn podman_only(podman_info: Option<&'static str>) -> Host {
    Host { podman_installed: true, podman_info, docker: Docker::NotInstalled, system: None }
}

fn fix_of(result: CheckResult) -> String {
    match result {
        CheckResult::Missing { fix } => fix,
        CheckResult::Ok => panic!("the container runtime was reported ready"),
    }
}

#[tokio::test]
async fn podman_without_subordinate_ids_is_not_ready() {
    let fix = fix_of(podman_only(Some(ROOTLESS_SINGLE_MAPPING)).check().await);
    assert!(fix.contains("/etc/subuid") && fix.contains("/etc/subgid"), "{fix}");
}

#[tokio::test]
async fn podman_whose_info_fails_is_not_ready() {
    for podman_info in [None, Some("not an info report")] {
        let step = podman_only(podman_info).step().await;
        assert_eq!(step.help.unwrap().command, Some("podman info"));
        assert_eq!(fix_of(step.check), PODMAN_INFO_FAILS, "Podman is installed");
    }
}

#[tokio::test]
async fn podmans_docker_stand_in_does_not_vouch_for_podman() {
    let host = Host { docker: Docker::PodmanStandIn, ..podman_only(Some(ROOTLESS_SINGLE_MAPPING)) };
    assert!(fix_of(host.check().await).contains("/etc/subuid"));
}

#[tokio::test]
async fn podman_that_can_map_ids_is_ready() {
    for podman_info in [ROOTLESS_WITH_SUBORDINATE_IDS, ROOTFUL] {
        assert_eq!(podman_only(Some(podman_info)).check().await, CheckResult::Ok, "{podman_info}");
    }
}

#[tokio::test]
async fn a_running_docker_is_ready_whatever_podman_says() {
    for (podman_installed, podman_info) in
        [(false, None), (true, None), (true, Some(ROOTLESS_SINGLE_MAPPING))]
    {
        let host = Host { podman_installed, podman_info, docker: Docker::Running, system: None };
        assert_eq!(host.check().await, CheckResult::Ok);
    }
}

#[tokio::test]
async fn a_docker_without_its_daemon_is_not_ready() {
    for (podman_installed, podman_info) in
        [(false, None), (true, None), (true, Some(ROOTLESS_SINGLE_MAPPING))]
    {
        let host = Host { podman_installed, podman_info, docker: Docker::DaemonDown, system: None };
        assert_ne!(host.check().await, CheckResult::Ok);
    }
}

const NO_RUNTIME: Host =
    Host { podman_installed: false, podman_info: None, docker: Docker::NotInstalled, system: None };

#[tokio::test]
async fn no_runtime_gives_the_command_of_the_system() {
    let host = Host { system: Some("NAME=\"Fedora Linux\"\nID=fedora\n"), ..NO_RUNTIME };
    let step = host.step().await;
    assert_eq!(
        fix_of(step.check),
        "Install Podman: in a terminal, run this command. Then press Recheck setup."
    );
    let help = step.help.unwrap();
    assert_eq!(help.command, Some("sudo dnf install podman"));
    assert_eq!(help.note.as_deref(), Some("This is the command for Fedora Linux."));
    assert_eq!(help.link, Some(Link::PodmanInstall));
}

#[tokio::test]
async fn no_runtime_without_a_known_command_gives_the_link_only() {
    let image = "ID=fedora\n\nFORAGER_IMAGE_BASED=1\n";
    for (system, fix) in [
        (None, INSTALL_A_RUNTIME),
        (Some("ID=nixos\n"), INSTALL_A_RUNTIME),
        (Some(image), PODMAN_NOT_IN_IMAGE),
    ] {
        let step = Host { system, ..NO_RUNTIME }.step().await;
        assert_eq!(fix_of(step.check), fix);
        let help = step.help.unwrap();
        assert_eq!((help.command, help.link), (None, Some(Link::PodmanInstall)));
    }
}

#[test]
fn the_sign_ins_name_no_terminal_command_before_hivectl_is_ready() {
    let steps = [
        github_step(GitHubStatus::SignedOut, false, false),
        github_step(GitHubStatus::StoredSignInUnverified, false, false),
        claude_step(Place::Nowhere, false, false),
    ];
    for step in steps {
        assert_eq!(step.help.unwrap().command, None);
        assert_eq!(fix_of(step.check), HIVECTL_FIRST);
    }
    assert_eq!(github_step(GitHubStatus::SignedIn, false, false), Step::ready());
}

#[test]
fn a_command_is_the_way_only_when_hivectl_has_no_browser_sign_in() {
    let command = |step: Step| step.help.unwrap().command;
    assert_eq!(command(github_step(GitHubStatus::SignedOut, true, true)), None);
    assert_eq!(command(github_step(GitHubStatus::StoredSignInUnverified, true, true)), None);
    assert_eq!(
        command(github_step(GitHubStatus::SignedOut, true, false)),
        Some("gh auth login --web --scopes repo,read:org,workflow")
    );
    assert_eq!(
        command(github_step(GitHubStatus::StoredSignInUnverified, true, false)),
        Some("hivectl contribute github-sign-out")
    );
    assert_eq!(command(claude_step(Place::OnPath, true, true)), None);
    assert_eq!(command(claude_step(Place::OnPath, true, false)), Some("claude auth login"));
}

#[test]
fn a_claude_code_that_is_not_installed_is_not_only_signed_out() {
    let step = claude_step(Place::Nowhere, true, false);
    let help = step.help.unwrap();
    assert_eq!(help.command, Some("curl -fsSL https://claude.ai/install.sh | bash"));
    assert_eq!(help.link, Some(Link::ClaudeInstall));
    assert!(fix_of(step.check).starts_with("Claude Code is not installed."));

    let step = claude_step(Place::LocalBin, true, false);
    assert_eq!(step.help.unwrap().command, None);
    assert!(fix_of(step.check).contains("Log out and back in"));
}

#[tokio::test]
async fn a_program_is_found_on_the_path_or_in_local_bin() {
    let place = |home: &str, path: &str, program: &str| {
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", PLACE_SCRIPT, "sh", program])
            .env("HOME", home)
            .env("PATH", path)
            .output()
            .unwrap();
        assert!(output.status.success());
        place_in(&output.stdout)
    };
    let home = std::env::temp_dir().join(format!("forager-place-{}", std::process::id()));
    let bin = home.join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink("/bin/sh", bin.join("claude")).unwrap();
    let (home_dir, bin_dir) = (home.to_str().unwrap(), bin.to_str().unwrap());
    assert_eq!(place(home_dir, "/nowhere", "claude"), Place::LocalBin);
    assert_eq!(place(home_dir, bin_dir, "claude"), Place::OnPath);
    assert_eq!(place(home_dir, bin_dir, "hivectl"), Place::Nowhere);
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn client_id_defaults_to_hives_own_login() {
    assert_eq!(client_id_from(None, None), DEFAULT_GITHUB_CLIENT_ID);
    assert_eq!(client_id_from(Some("  ".into()), Some("")), DEFAULT_GITHUB_CLIENT_ID);
    assert_eq!(client_id_from(None, Some("build-id")), "build-id");
    assert_eq!(client_id_from(Some("launch-id".into()), Some("build-id")), "launch-id");
}

/// A stand-in hivectl from `tests/fixtures`, the same scripts the window's
/// tests use. They are checked in as executables, so no test writes a file
/// and then runs it.
fn fake_hivectl(name: &str) -> String {
    format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

const UPDATE_HIVECTL: &str = "This hivectl cannot start or control relays yet. Update hivectl to a release with relay control (hivecommons/hive#24535)";

#[tokio::test]
async fn a_hivectl_without_relay_start_fails_the_hivectl_check() {
    let hivectl = fake_hivectl("hivectl-without-relay-start");
    assert_eq!(check_hivectl(Some(&hivectl)).await.check, missing(UPDATE_HIVECTL));
}

#[tokio::test]
async fn a_hivectl_without_a_capabilities_command_fails_the_hivectl_check() {
    let hivectl = fake_hivectl("hivectl-without-capabilities");
    assert_eq!(check_hivectl(Some(&hivectl)).await.check, missing(UPDATE_HIVECTL));
}

#[tokio::test]
async fn a_hivectl_with_relay_start_passes_the_hivectl_check() {
    let hivectl = fake_hivectl("hivectl-with-relay-start");
    assert_eq!(check_hivectl(Some(&hivectl)).await.check, CheckResult::Ok);
}

#[tokio::test]
async fn a_hivectl_that_is_not_installed_is_still_told_to_install() {
    let hivectl = fake_hivectl("no-such-hivectl");
    assert_eq!(check_hivectl(Some(&hivectl)).await.check, missing(INSTALL_HIVECTL));
}

// The tests of the help the window's `src-tauri/src/setup/help.rs` has.

fn install_command(system: &str) -> Option<(&'static str, String)> {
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
        assert_eq!(install_command(system), Some((install, name.to_owned())), "{system}");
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
fn a_link_goes_to_the_page_by_name() {
    let help = Help { todo: "x", link: Some(Link::PodmanInstall), ..Help::default() };
    assert_eq!(serde_json::to_value(help).unwrap()["link"], "podman_install");
}
