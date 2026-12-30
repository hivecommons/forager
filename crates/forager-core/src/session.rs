//! Watching a relay's live session, and taking control of it: what the AI
//! tool shows in the tmux session `contributor` inside the relay's container.
//!
//! [`Watch`] does not attach to that session. tmux gives snapshots of the
//! screen, so the relay never sees a person who is not there, the pane keeps
//! its size, and no key can reach the AI. [`Control`] attaches, so the relay
//! knows that a person is there, and types.

use crate::{host, join::validate_hive_name};
use serde::Serialize;
use std::io;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};

/// How long one snapshot may take before the session counts as unreadable.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// The most a snapshot may be. A screen of 200 by 50 cells is a few
/// kilobytes; the container decides what it sends, so there is an end.
const MAX_SNAPSHOT: u64 = 1024 * 1024;

/// The line that ends a snapshot. tmux keeps control characters out of the
/// screen, so no line of it can be this one.
const END: &[u8] = b"\x1e\n";

/// What runs in the container: one snapshot for each line on its input, and
/// the end when the input ends, so it cannot outlive Forager. The first line
/// is the size of the pane and the cursor, the others are the screen with its
/// colours. Hive runs some AI tools without a session: where there is none, the
/// tool the container was started with says whether that is why.
const SNAPSHOTS: &str = r"while read -r _; do
tmux display-message -p -t contributor '#{pane_width} #{pane_height} #{cursor_x} #{cursor_y} #{cursor_flag}' \; capture-pane -p -e -N -t contributor 2>/dev/null ||
case $AGENT_BACKEND in cline|openhands|opencode) echo 'no screen' ;; esac
printf '\036\n'
done";

/// Where a relay's session is.
#[derive(Debug, PartialEq, Eq)]
pub struct Session {
    runtime: &'static str,
    container: String,
}

impl Session {
    /// The session of the relay `relay`, which reports the runtime
    /// `isolation`. `None` when there is none to open from outside: krun
    /// refuses `exec`. A name hivectl would not take is refused too.
    pub fn of(relay: &str, isolation: &str) -> Option<Session> {
        let runtime = match isolation {
            "docker" => "docker",
            "podman" => "podman",
            _ => return None,
        };
        validate_hive_name(relay).ok()?;
        // hivectl's name for the container (`InstanceName` in its relays.go).
        let container = format!("hive-contributor-{}", relay.to_ascii_lowercase());
        Some(Session { runtime, container })
    }

    /// The command that gives snapshots: an argument list, never a line for a
    /// shell on the host.
    pub fn watch_command(&self) -> Command {
        let mut command = host::command(self.runtime);
        command.args(["exec", "-i", &self.container, "sh", "-c", SNAPSHOTS]);
        command
    }

    /// The command that attaches to the session without a terminal and takes
    /// tmux commands, one a line.
    pub fn control_command(&self) -> Command {
        let mut command = host::command(self.runtime);
        command.args(["exec", "-i", &self.container, "tmux", "-C", "attach-session"]);
        command.args(["-f", "no-output,ignore-size", "-t", "contributor"]);
        command
    }
}

/// Run `command` with pipes to and from it. It is killed when it is dropped.
fn piped(command: Command) -> io::Result<(ChildStdin, BufReader<ChildStdout>, Child)> {
    let mut child = tokio::process::Command::from(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let gone = || io::Error::other("no pipe");
    let input = child.stdin.take().ok_or_else(gone)?;
    let output = BufReader::new(child.stdout.take().ok_or_else(gone)?);
    Ok((input, output, child))
}

/// The command's exit status, when the system has it soon. A child can close
/// its pipes a moment before it can be waited for, so after its output ends
/// the status is asked for again for a short while: saying the command ended
/// tells a container that is gone from one that only closed its output.
/// `None` when it still runs after that, which is all that is left to say.
async fn exit_status(child: &mut Child) -> Option<ExitStatus> {
    for _ in 0..50 {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    None
}

/// The screen of a session at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub columns: u16,
    pub rows: u16,
    /// Column and row of the cursor, when it shows.
    pub cursor: Option<(u16, u16)>,
    /// The lines, with the escape sequences for colours still in them. This
    /// is whatever the container sent: only ever show it as text.
    pub lines: Vec<String>,
}

/// A running [`Session::watch_command`]. Dropping it ends the command, here
/// and in the container.
pub struct Watch {
    // Dropped first: the loop in the container ends with its input.
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    child: Child,
    no_screen: bool,
    /// Why the last snapshot gave nothing, when it did. Kept for
    /// [`failure`](Watch::failure).
    failure: Option<String>,
}

impl Watch {
    /// Run `command`. Needs a Tokio runtime.
    pub fn start(command: Command) -> io::Result<Watch> {
        let (input, output, child) = piped(command)?;
        Ok(Watch {
            input,
            output,
            child,
            no_screen: false,
            failure: None,
        })
    }

    /// Ask for one snapshot and wait for it, at most `patience`. After `None`
    /// the watch is of no more use, unless there is [no screen](Self::no_screen):
    /// start another. Why it gave nothing is kept for [`failure`](Self::failure).
    pub async fn snapshot(&mut self, patience: Duration) -> Option<Snapshot> {
        match tokio::time::timeout(patience, self.ask()).await {
            Ok(snapshot) => snapshot,
            Err(_) => {
                self.failure = Some(format!("no answer within {patience:?}"));
                None
            }
        }
    }

    /// Whether the last answer was that this AI tool works without a screen.
    pub fn no_screen(&self) -> bool {
        self.no_screen
    }

    /// Why the last [`snapshot`](Watch::snapshot) gave nothing, when it did:
    /// one line of the host command's own facts — it ended, or answered
    /// nothing — so a log tells a container runtime that is down from a
    /// session that is quiet. Nothing of what the session shows is in it.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    async fn ask(&mut self) -> Option<Snapshot> {
        self.no_screen = false;
        self.failure = None;
        if let Err(e) = self.input.write_all(b"\n").await {
            self.failure = Some(format!("cannot write to it: {e}"));
            return None;
        }
        if let Err(e) = self.input.flush().await {
            self.failure = Some(format!("cannot write to it: {e}"));
            return None;
        }
        let mut answer = Vec::new();
        let mut output = (&mut self.output).take(MAX_SNAPSHOT);
        while !answer.ends_with(END) {
            match output.read_until(b'\n', &mut answer).await {
                Ok(0) => {
                    let why = if answer.len() >= MAX_SNAPSHOT as usize {
                        "it sent more than a screen can hold".to_string()
                    } else {
                        // Its exit status, when the system has it, tells a
                        // container that is gone from one that only closed
                        // its output.
                        match exit_status(&mut self.child).await {
                            Some(status) => format!("the command ended: {status}"),
                            None => "the command's output ended".to_string(),
                        }
                    };
                    self.failure = Some(why);
                    return None;
                }
                Ok(_) => {}
                Err(e) => {
                    self.failure = Some(format!("cannot read it: {e}"));
                    return None;
                }
            }
        }
        answer.truncate(answer.len() - END.len());
        self.no_screen = answer == b"no screen\n";
        match parse(&String::from_utf8_lossy(&answer)) {
            Some(snapshot) => Some(snapshot),
            // A tool that works without a screen is an answer, not a failure.
            None if self.no_screen => None,
            None => {
                self.failure = Some("the answer was not a screen".into());
                None
            }
        }
    }
}

fn parse(answer: &str) -> Option<Snapshot> {
    let mut lines = answer.lines();
    let numbers: Vec<u16> = lines
        .next()?
        .split(' ')
        .map(|number| number.parse().ok())
        .collect::<Option<_>>()?;
    let [columns, rows, x, y, shows] = numbers[..] else {
        return None;
    };
    Some(Snapshot {
        columns,
        rows,
        cursor: (shows != 0).then_some((x, y)),
        lines: lines.take(rows.into()).map(str::to_string).collect(),
    })
}

/// The relay takes a terminal for a person at work until five minutes after its
/// last activity (hive's `HUMAN_PRESENCE_IDLE_MS`). For tmux attaching is
/// activity, but the keys sent here are not. So somebody who types for longer
/// than this is attached again.
pub const RENEW: Duration = Duration::from_secs(4 * 60);

/// The most bytes of keys in one command for tmux.
const KEYS_IN_A_COMMAND: usize = 256;

/// The most bytes of keys at once: a large paste.
pub const MOST_KEYS: usize = 64 * 1024;

/// The command for tmux that types `keys`. Only their numbers are in it, so no
/// key can be read as a command.
fn type_keys(keys: &[u8]) -> String {
    let numbers: Vec<String> = keys.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("send-keys -t contributor: -H {}\n", numbers.join(" "))
}

/// Control of a session: an attached tmux client without a terminal, in tmux's
/// control mode. It never changes the size of the screen, and it ends with its
/// input, so none can be left behind. Dropping it ends control.
pub struct Control {
    line: Line,
    since: Instant,
    command: Box<dyn Fn() -> Command + Send + Sync>,
    renew: Duration,
}

impl Control {
    /// Attach with `command`, which gives [`Session::control_command`], and
    /// again after `renew`. `Err` says why it could not be done, as one line
    /// of the host command's own facts for the log: it could not be run, it
    /// ended, or the session never answered. Needs a Tokio runtime.
    pub async fn start(
        command: impl Fn() -> Command + Send + Sync + 'static,
        renew: Duration,
    ) -> Result<Control, String> {
        Ok(Control {
            line: Line::attach(command()).await?,
            since: Instant::now(),
            command: Box::new(command),
            renew,
        })
    }

    /// Type `keys`, in order, and wait until tmux has them all. After `false`
    /// the control is lost.
    pub async fn keys(&mut self, keys: &[u8]) -> bool {
        if self.since.elapsed() >= self.renew {
            // The new client is there before the old one goes, so the relay
            // never sees nobody.
            if let Ok(line) = Line::attach((self.command)()).await {
                self.line = line;
                self.since = Instant::now();
            }
        }
        for some in keys.chunks(KEYS_IN_A_COMMAND) {
            if self.line.run(&type_keys(some)).await.is_none() {
                return false;
            }
        }
        true
    }

    /// Whether the session has ended it: the container stopped, or somebody
    /// detached it.
    pub fn ended(&mut self) -> bool {
        !matches!(self.line.child.try_wait(), Ok(None))
    }
}

/// One attached client: commands go in, one a line, and tmux answers each.
struct Line {
    // Dropped first: the client ends with its input.
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    child: Child,
}

impl Line {
    /// Attach and wait for tmux to say the session is there. `Err` says why
    /// that did not happen, as one line for the log: the command could not be
    /// run, or it ended, or the session did not answer.
    async fn attach(command: Command) -> Result<Line, String> {
        let (input, output, child) =
            piped(command).map_err(|e| format!("could not run it: {e}"))?;
        let mut line = Line {
            input,
            output,
            child,
        };
        if line.wait_for(&["%session-changed "]).await.is_none() {
            return Err(match exit_status(&mut line.child).await {
                Some(status) => format!("the command ended: {status}"),
                None => "the session did not answer".into(),
            });
        }
        Ok(line)
    }

    async fn run(&mut self, command: &str) -> Option<()> {
        self.input.write_all(command.as_bytes()).await.ok()?;
        self.input.flush().await.ok()?;
        (self.wait_for(&["%end ", "%error "]).await? == 0).then_some(())
    }

    /// Read until a line starts with one of `words`, and say which.
    async fn wait_for(&mut self, words: &[&str]) -> Option<usize> {
        tokio::time::timeout(PATIENCE, async {
            loop {
                let mut line = Vec::new();
                let mut output = (&mut self.output).take(MAX_SNAPSHOT);
                if output.read_until(b'\n', &mut line).await.ok()? == 0 {
                    return None;
                }
                if let Some(i) = words.iter().position(|word| line.starts_with(word.as_bytes())) {
                    return Some(i);
                }
            }
        })
        .await
        .ok()?
    }
}
