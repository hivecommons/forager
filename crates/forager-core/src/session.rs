//! Nothing here works yet.

use serde::Serialize;
use std::io;
use std::process::Command;
use std::time::Duration;

pub const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq)]
pub struct Session;

impl Session {
    pub fn of(_relay: &str, _isolation: &str) -> Option<Session> {
        Some(Session)
    }

    pub fn watch_command(&self) -> Command {
        Command::new("true")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub columns: u16,
    pub rows: u16,
    pub cursor: Option<(u16, u16)>,
    pub lines: Vec<String>,
}

pub struct Watch(#[allow(dead_code)] std::process::Child);

impl Watch {
    pub fn start(mut command: Command) -> io::Result<Watch> {
        command.stdout(std::process::Stdio::null()).spawn().map(Watch)
    }

    pub async fn snapshot(&mut self, _patience: Duration) -> Option<Snapshot> {
        None
    }
}
