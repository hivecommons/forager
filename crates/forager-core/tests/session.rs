//! Watching a relay's session: the command that runs, and what comes back
//! from a stand-in for tmux.

use forager_core::session::{PATIENCE, Session, Snapshot, Watch};
use pretty_assertions::assert_eq;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::time::Duration;

fn argv(command: &Command) -> Vec<&str> {
    std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|arg| arg.to_str().unwrap())
        .collect()
}

#[test]
fn the_session_is_in_the_container_hivectl_names_after_the_relay() {
    for (relay, isolation, container) in [
        ("bees", "podman", "hive-contributor-bees"),
        ("Hivecommons-Claude", "docker", "hive-contributor-hivecommons-claude"),
        ("bees.2", "podman", "hive-contributor-bees.2"),
    ] {
        let session = Session::of(relay, isolation).expect("this relay has a session");
        let command = session.watch_command();
        let argv = argv(&command);
        assert_eq!(argv[..6], [isolation, "exec", "-i", container, "sh", "-c"]);
        assert_eq!(argv.len(), 7);
    }
}

#[test]
fn watching_only_reads_and_the_name_never_reaches_a_shell() {
    let bees = Session::of("bees", "docker").expect("bees has a session");
    let wasps = Session::of("wasps", "podman").expect("wasps has a session");
    let (bees, wasps) = (bees.watch_command(), wasps.watch_command());
    let script = *argv(&bees).last().unwrap();
    assert_eq!(Some(&script), argv(&wasps).last());
    assert!(script.contains("capture-pane -p"), "{script}");
    for word in ["attach", "send-keys", "resize", "set-", "respawn", "kill"] {
        assert!(!script.contains(word), "{word} in {script}");
    }
}

#[test]
fn a_relay_without_a_session_to_open_and_a_name_that_is_none_are_refused() {
    for isolation in ["krun", "native", "", "Docker", "/tmp/docker"] {
        assert_eq!(Session::of("bees", isolation), None, "{isolation:?}");
    }
    for relay in ["", "-it", "two words", "a;b", "a$(b)", "../x", "a\nb"] {
        assert_eq!(Session::of(relay, "docker"), None, "{relay:?}");
    }
    assert!(Session::of("bees", "docker").is_some());
}

/// The command of a watched relay, run here instead of in a container, with
/// `script` as its tmux.
fn with_tmux(folder: &tempfile::TempDir, script: &str) -> Command {
    let tmux = folder.path().join("tmux");
    fs::write(&tmux, format!("#!/bin/sh\n{script}")).unwrap();
    fs::set_permissions(&tmux, fs::Permissions::from_mode(0o755)).unwrap();
    let session = Session::of("bees", "docker").expect("bees has a session");
    let watch = session.watch_command();
    // Without `docker exec -i <container>`.
    let inside = &argv(&watch)[4..];
    let mut command = Command::new(inside[0]);
    command.args(&inside[1..]);
    let path = std::env::var("PATH").unwrap();
    command.env("PATH", format!("{}:{path}", folder.path().display()));
    command.env("FOLDER", folder.path());
    command
}

#[tokio::test]
async fn each_snapshot_is_the_screen_at_that_moment() {
    let folder = tempfile::tempdir().unwrap();
    let mut watch = Watch::start(with_tmux(
        &folder,
        r#"echo x >> "$FOLDER/asked"
printf '20 3 5 1 1\n\033[31mred\033[39m %s\n\377 <b>\n\n' "$(wc -l < "$FOLDER/asked" | tr -d ' ')""#,
    ))
    .unwrap();
    let screen = |count: u32| Snapshot {
        columns: 20,
        rows: 3,
        cursor: Some((5, 1)),
        // The byte that is not UTF-8 is replaced; markup is left as it is.
        lines: vec![
            format!("\u{1b}[31mred\u{1b}[39m {count}"),
            "\u{fffd} <b>".into(),
            String::new(),
        ],
    };
    assert_eq!(watch.snapshot(PATIENCE).await, Some(screen(1)));
    assert_eq!(watch.snapshot(PATIENCE).await, Some(screen(2)));
    // Nothing is taken that nobody asked for.
    assert_eq!(fs::read_to_string(folder.path().join("asked")).unwrap().lines().count(), 2);
}

#[tokio::test]
async fn a_hidden_cursor_is_not_in_the_snapshot_and_rows_have_an_end() {
    let folder = tempfile::tempdir().unwrap();
    let script = "printf '20 2 5 1 0\\n'; seq 1 9000";
    let mut watch = Watch::start(with_tmux(&folder, script)).unwrap();
    let snapshot = watch.snapshot(PATIENCE).await.expect("a snapshot");
    assert_eq!(snapshot.cursor, None);
    assert_eq!(snapshot.lines, ["1", "2"]);
}

#[tokio::test]
async fn no_session_too_much_text_and_no_answer_are_no_snapshot() {
    for script in [
        // What tmux does without a session, and something that is not tmux.
        "echo 'no server running' >&2; exit 1",
        "echo hello",
        "printf '20 2 5\\n'",
        // Text that never ends.
        "yes",
        // No answer at all.
        "exec sleep 5",
    ] {
        let folder = tempfile::tempdir().unwrap();
        let mut watch = Watch::start(with_tmux(&folder, script)).unwrap();
        let patience = if script.contains("sleep") { Duration::from_millis(300) } else { PATIENCE };
        assert_eq!(watch.snapshot(patience).await, None, "{script}");
    }
    let folder = tempfile::tempdir().unwrap();
    let mut watch = Watch::start(with_tmux(&folder, "printf '1 1 0 0 0\\nx\\n'")).unwrap();
    assert!(watch.snapshot(PATIENCE).await.is_some());
}

#[tokio::test]
async fn the_command_ends_when_forager_stops_watching() {
    let folder = tempfile::tempdir().unwrap();
    // The loop is the parent of tmux.
    let script = "echo $PPID > \"$FOLDER/loop\"; printf '1 1 0 0 0\\nx\\n'";
    let mut watch = Watch::start(with_tmux(&folder, script)).unwrap();
    assert!(watch.snapshot(PATIENCE).await.is_some());
    let pid = fs::read_to_string(folder.path().join("loop")).unwrap();
    let stat = format!("/proc/{}/stat", pid.trim());
    // Gone, or a zombie nobody has waited for yet.
    let runs = || fs::read_to_string(&stat).is_ok_and(|stat| !stat.contains(") Z "));
    assert!(runs());
    drop(watch);
    for _ in 0..100 {
        if !runs() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the command still runs");
}
