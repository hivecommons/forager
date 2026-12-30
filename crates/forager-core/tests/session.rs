//! Watching a relay's session: the command that runs, and what comes back
//! from a stand-in for tmux.

use forager_core::session::{Control, MOST_KEYS, PATIENCE, RENEW, Session, Snapshot, Watch};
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
    fs::write(&tmux, format!("#!/bin/sh\n[ \"$1\" = --probe ] && exit 0\n{script}")).unwrap();
    fs::set_permissions(&tmux, fs::Permissions::from_mode(0o755)).unwrap();
    // A forking test thread can make exec fail briefly with "text file busy".
    for _ in 0..500 {
        if Command::new(&tmux).arg("--probe").status().is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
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

/// A watch command run directly, as `docker exec` would run it, without the
/// tmux stand-in: `script` is the whole command.
fn watch_command(script: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    command
}

#[tokio::test]
async fn a_watch_that_gives_nothing_says_why() {
    // A command that ends, one that never answers, and one that says more
    // than a screen can hold: each leaves its own line, so the log tells a
    // container that is gone from a session that is quiet.
    for (script, part, patience) in [
        ("read -r _; exit 3", "the command ended: exit status: 3", PATIENCE),
        ("exec sleep 5", "no answer within", Duration::from_millis(300)),
        ("yes", "more than a screen can hold", PATIENCE),
    ] {
        let mut watch = Watch::start(watch_command(script)).unwrap();
        assert_eq!(watch.snapshot(patience).await, None, "{script}");
        let why = watch.failure().unwrap_or_else(|| panic!("{script} says why"));
        assert!(why.contains(part), "{script}: {why}");
    }

    // An answered screen, and a tool that works without one, say nothing.
    let folder = tempfile::tempdir().unwrap();
    let mut watch = Watch::start(with_tmux(&folder, "printf '1 1 0 0 0\\nx\\n'")).unwrap();
    assert!(watch.snapshot(PATIENCE).await.is_some());
    assert_eq!(watch.failure(), None);

    let folder = tempfile::tempdir().unwrap();
    let mut command = with_tmux(&folder, "exit 1");
    command.env("AGENT_BACKEND", "cline");
    let mut watch = Watch::start(command).unwrap();
    assert_eq!(watch.snapshot(PATIENCE).await, None);
    assert!(watch.no_screen());
    assert_eq!(watch.failure(), None);
}

#[tokio::test]
async fn a_tool_that_hive_runs_without_a_screen_is_told_from_no_answer() {
    let no_session = "echo 'no server running' >&2; exit 1";
    for (tool, without) in [("cline", true), ("openhands", true), ("claude", false), ("", false)] {
        let folder = tempfile::tempdir().unwrap();
        let mut command = with_tmux(&folder, no_session);
        command.env("AGENT_BACKEND", tool);
        let mut watch = Watch::start(command).unwrap();
        for _ in 0..2 {
            assert_eq!(watch.snapshot(PATIENCE).await, None, "{tool:?}");
            assert_eq!(watch.no_screen(), without, "{tool:?}");
        }
    }

    // A screen that is there is shown, whatever the tool.
    let folder = tempfile::tempdir().unwrap();
    let mut command = with_tmux(&folder, "printf '1 1 0 0 0\\nno screen\\n'");
    command.env("AGENT_BACKEND", "cline");
    let mut watch = Watch::start(command).unwrap();
    assert!(watch.snapshot(PATIENCE).await.is_some());
    assert!(!watch.no_screen());
}

#[tokio::test]
async fn the_command_ends_when_forager_stops_watching() {
    let folder = tempfile::tempdir().unwrap();
    // The loop is the parent of tmux.
    let script = "echo $PPID > \"$FOLDER/loop\"; printf '1 1 0 0 0\\nx\\n'";
    let mut watch = Watch::start(with_tmux(&folder, script)).unwrap();
    assert!(watch.snapshot(PATIENCE).await.is_some());
    let pid = fs::read_to_string(folder.path().join("loop")).unwrap();
    assert!(runs(&pid));
    drop(watch);
    assert!(ends(&pid).await, "the command still runs");
}

/// Whether the process `pid` runs: not gone, and not a zombie nobody has
/// waited for yet.
fn runs(pid: &str) -> bool {
    fs::read_to_string(format!("/proc/{}/stat", pid.trim()))
        .is_ok_and(|stat| !stat.contains(") Z "))
}

/// Whether the process `pid` ends within a few seconds.
async fn ends(pid: &str) -> bool {
    for _ in 0..100 {
        if !runs(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[test]
fn control_attaches_to_the_session_and_leaves_its_size() {
    let session = Session::of("Bees", "podman").expect("this relay has a session");
    assert_eq!(
        argv(&session.control_command()),
        [
            "podman", "exec", "-i", "hive-contributor-bees", "tmux", "-C", "attach-session",
            "-f", "no-output,ignore-size", "-t", "contributor",
        ]
    );
}

/// Why control could not be taken: `Control` is not `Debug`, so the result
/// cannot be unwrapped the usual way.
fn why_not(control: Result<Control, String>) -> String {
    match control {
        Err(why) => why,
        Ok(_) => panic!("control was taken"),
    }
}

/// A stand-in for tmux in control mode: it answers each command and keeps what
/// it was asked in `asked`. `log` says whether the one before it still ran when
/// it started.
const CONTROL_MODE: &str = r#"
if [ -f "$FOLDER/pid" ] && kill -0 "$(cat "$FOLDER/pid")"; then echo beside; else echo alone; fi >> "$FOLDER/log"
echo $$ > "$FOLDER/pid"
printf '%%begin 1 1 0\n%%end 1 1 0\n%%session-changed $0 contributor\n'
while read -r line; do
  printf '%s\n' "$line" >> "$FOLDER/asked"
  printf '%%begin 1 2 1\n%%end 1 2 1\n%%window-renamed @0 x\n'
done"#;

fn control_mode(folder: &tempfile::TempDir, script: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", script]).env("FOLDER", folder.path());
    command
}

fn lines(folder: &tempfile::TempDir, file: &str) -> Vec<String> {
    let text = fs::read_to_string(folder.path().join(file)).unwrap_or_default();
    text.lines().map(str::to_string).collect()
}

/// The keys in what tmux was asked. Panics on anything but numbers of keys.
fn typed(folder: &tempfile::TempDir) -> Vec<u8> {
    let mut keys = Vec::new();
    for line in lines(folder, "asked") {
        let numbers = line.strip_prefix("send-keys -t contributor: -H ").expect(&line);
        assert!(line.len() < 1000, "{} characters", line.len());
        for number in numbers.split(' ') {
            assert_eq!(number.len(), 2, "{line}");
            keys.push(u8::from_str_radix(number, 16).expect(&line));
        }
    }
    keys
}

#[tokio::test]
async fn keys_reach_tmux_as_numbers_only() {
    let folder = tempfile::tempdir().unwrap();
    let command = control_mode(&folder, CONTROL_MODE);
    let command = std::sync::Mutex::new(Some(command));
    let mut control = Control::start(move || command.lock().unwrap().take().unwrap(), RENEW)
        .await
        .expect("control of the session");
    let hostile = "\n; kill-server ;\r\n'\"$(touch /tmp/x)`x`\\ #{pane_id} {} \0\u{1b}[A é 🐝";
    assert!(control.keys(hostile.as_bytes()).await);
    let paste = "a line of text; with 'quotes'\n".repeat(MOST_KEYS / 30);
    assert!(control.keys(paste.as_bytes()).await);
    assert!(control.keys(b"").await);
    assert_eq!(typed(&folder), [hostile.as_bytes(), paste.as_bytes()].concat());
    assert!(!control.ended());
}

#[tokio::test]
async fn control_is_renewed_while_keys_come_and_no_key_is_lost_or_doubled() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().to_path_buf();
    let start = move || {
        let mut command = Command::new("sh");
        command.args(["-c", CONTROL_MODE]).env("FOLDER", &path);
        command
    };
    let mut control = Control::start(start, Duration::ZERO).await.expect("control");
    for key in ["a", "b", "c"] {
        assert!(control.keys(key.as_bytes()).await);
    }
    assert_eq!(typed(&folder), b"abc");
    // Each new one is there before the old one ends.
    assert_eq!(lines(&folder, "log"), ["alone", "beside", "beside", "beside"]);
}

#[tokio::test]
async fn control_that_cannot_be_had_or_is_lost_is_said() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().to_path_buf();
    let with = move |script: &'static str| {
        let path = path.clone();
        move || {
            let mut command = Command::new("sh");
            command.args(["-c", script]).env("FOLDER", &path);
            command
        }
    };
    let none = Control::start(with("echo 'no sessions'; exit 1"), RENEW).await;
    let why = why_not(none);
    assert!(why.contains("the command ended: exit status: 1"), "{why}");

    // A command that cannot be run at all says so.
    let missing = Control::start(|| Command::new("forager-has-no-such-command"), RENEW).await;
    let why = why_not(missing);
    assert!(why.contains("could not run it"), "{why}");

    // One that runs but never says the session is there says that instead.
    // Its output ends at once, while it itself stays for its five seconds.
    let quiet = Control::start(with("exec sleep 5 >&-"), RENEW).await;
    let why = why_not(quiet);
    assert!(why.contains("the session did not answer"), "{why}");

    let refuses = "echo '%session-changed $0 x'; read -r _; echo '%error 1 2 1'; sleep 5";
    let mut control = Control::start(with(refuses), RENEW).await.expect("control");
    assert!(!control.ended());
    assert!(!control.keys(b"a").await);

    let mut control = Control::start(with("echo '%session-changed $0 x'"), RENEW)
        .await
        .expect("control");
    assert!(!control.keys(b"a").await);
    // The system says a moment later that the process is gone.
    for _ in 0..100 {
        if control.ended() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the control has not ended");
}

#[tokio::test]
async fn giving_up_control_ends_the_client() {
    let folder = tempfile::tempdir().unwrap();
    let command = std::sync::Mutex::new(Some(control_mode(&folder, CONTROL_MODE)));
    let control = Control::start(move || command.lock().unwrap().take().unwrap(), RENEW)
        .await
        .expect("control");
    let pid = fs::read_to_string(folder.path().join("pid")).unwrap();
    assert!(runs(&pid));
    drop(control);
    assert!(ends(&pid).await, "the client still runs");
}
