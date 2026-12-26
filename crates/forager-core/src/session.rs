//! Watching a relay's live session: what the AI tool shows in the tmux
//! session `contributor` inside the relay's container.
//!
//! Nothing here attaches to that session. tmux gives snapshots of the
//! screen, so the relay never sees a person who is not there, the pane keeps
//! its size, and no key can reach the AI.

use crate::{host, join::validate_hive_name};
use serde::Serialize;
use std::io;
use std::process::{Command, Stdio};
use std::time::Duration;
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
/// colours. It takes no value from outside.
const SNAPSHOTS: &str = r"while read -r _; do
tmux display-message -p -t contributor '#{pane_width} #{pane_height} #{cursor_x} #{cursor_y} #{cursor_flag}' \; capture-pane -p -e -N -t contributor 2>/dev/null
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
    _child: Child,
}

impl Watch {
    /// Run `command`. Needs a Tokio runtime.
    pub fn start(command: Command) -> io::Result<Watch> {
        let mut child = tokio::process::Command::from(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let gone = || io::Error::other("no pipe");
        Ok(Watch {
            input: child.stdin.take().ok_or_else(gone)?,
            output: BufReader::new(child.stdout.take().ok_or_else(gone)?),
            _child: child,
        })
    }

    /// Ask for one snapshot and wait for it, at most `patience`. After `None`
    /// the watch is of no more use: start another.
    pub async fn snapshot(&mut self, patience: Duration) -> Option<Snapshot> {
        tokio::time::timeout(patience, self.ask()).await.ok()?
    }

    async fn ask(&mut self) -> Option<Snapshot> {
        self.input.write_all(b"\n").await.ok()?;
        self.input.flush().await.ok()?;
        let mut answer = Vec::new();
        let mut output = (&mut self.output).take(MAX_SNAPSHOT);
        while !answer.ends_with(END) {
            if output.read_until(b'\n', &mut answer).await.ok()? == 0 {
                return None;
            }
        }
        answer.truncate(answer.len() - END.len());
        parse(&String::from_utf8_lossy(&answer))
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

pub const RENEW: Duration = Duration::from_secs(4 * 60);
pub const MOST_KEYS: usize = 64 * 1024;

/// Does nothing yet.
pub struct Control;

impl Session {
    pub fn control_command(&self) -> Command {
        Command::new("true")
    }
}

impl Control {
    pub async fn start(
        command: impl Fn() -> Command + Send + Sync + 'static,
        _renew: Duration,
    ) -> Option<Control> {
        let _ = command().stdin(Stdio::null()).stdout(Stdio::null()).status();
        Some(Control)
    }

    pub async fn keys(&mut self, _keys: &[u8]) -> bool {
        true
    }

    pub fn ended(&mut self) -> bool {
        false
    }
}
