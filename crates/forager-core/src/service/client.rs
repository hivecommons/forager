//! The window's side of the local channel: a client of the running service.
//!
//! The window never runs a service of its own. It reads the token the running
//! service wrote, connects to that service's socket and says hello.

use crate::protocol::{
    Command, CommandExt, Event, EventExt, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION,
};
use crate::service::socket;
use crate::state::ForagerState;
use anyhow::{Context, Result, anyhow};
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::{Duration, timeout};

const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// Joining runs hivectl, which registers with the hive over the network.
const JOIN_REPLY_TIMEOUT: Duration = Duration::from_secs(120);

/// Starting work runs hivectl, which launches the relay's container and
/// waits for its first status (110 s at most, after runtime probes worth
/// 8 s), and then waits up to 20 s for the relay's first quota reading:
/// 20 looks one second apart, each a `relay status` call, with a pause
/// asked for and given back at every sixth look — a resume and a drain
/// beside it. Those hivectl calls take time on a slow machine too, or a
/// specific refusal turns into this generic timeout: 110 + 8 + 20 s, three
/// pauses at their ten-second limit, and thirty more calls at 4 s apiece
/// come to 288 s, which 300 covers. The download of the relay's container
/// image comes on top; the contributor can cancel it.
const START_REPLY_TIMEOUT: Duration =
    Duration::from_secs(300 + super::relay::DOWNLOAD_LIMIT.as_secs());

/// Pausing runs hivectl, which stops the task's agent within its
/// ten-second limit and reads the relay's status back.
const PAUSE_REPLY_TIMEOUT: Duration = Duration::from_secs(30);

/// Adding a relay runs hivectl, and removing one stops a running relay
/// first and then runs it; both hold the service's state lock meanwhile.
const RELAY_EDIT_REPLY_TIMEOUT: Duration = Duration::from_secs(120);

/// The desktop may ask the contributor to unlock its password store, and the
/// service gives them a minute for it.
const KEY_REPLY_TIMEOUT: Duration = Duration::from_secs(70);

/// A quit, of the relays or of Forager itself, stops every relay through
/// hivectl, one after another. hivectl gets up to 60 s for each. Taking a
/// stop back asks every relay as well.
const STOP_REPLY_TIMEOUT: Duration = Duration::from_secs(180);

/// How long to wait for the service to answer `cmd`.
fn reply_timeout(cmd: &Command) -> Duration {
    match cmd {
        // Another server's address also removes the key saved for the last one.
        Command::SetToolAddress { .. } => KEY_REPLY_TIMEOUT,
        Command::JoinHive { .. } => JOIN_REPLY_TIMEOUT,
        Command::Start { .. } | Command::ResumeLending => START_REPLY_TIMEOUT,
        Command::Pause { .. } => PAUSE_REPLY_TIMEOUT,
        Command::AddRelay { .. } | Command::EditRelay { .. } | Command::RemoveRelay { .. } => {
            RELAY_EDIT_REPLY_TIMEOUT
        }
        Command::SetToolKey { .. } | Command::RemoveToolKey { .. } => KEY_REPLY_TIMEOUT,
        Command::Quit { .. } | Command::Exit { .. } | Command::KeepContributing { .. } => {
            STOP_REPLY_TIMEOUT
        }
        _ => REPLY_TIMEOUT,
    }
}

/// Write a refusal the service answered with `Event::Error` the way every
/// consumer outside the service receives it: its words, then its stable
/// code in brackets at the end.
pub fn refusal_string(text: &str, code: &str) -> String {
    format!("{text} ({code})")
}

/// The service's stable code for the refusal `error` carries, or `None`
/// when it carries none: the bracketed ending [`refusal_string`] writes.
///
/// The code is the contract — the words are presentation and may change in
/// any release, the codes are stable (docs/architecture.md) — so this is
/// the one grammar a consumer may read the code back with: capitals
/// ("START_IN_PROGRESS"), or lower-case words joined by "_", at least two
/// of them ("parse_error"). Any other bracketed ending is the words' own:
/// "(os error 2)" ends in a digit, and one lower-case word alone
/// ("(unknown)") is not told apart from the words' own. `ui/service-error.ts`
/// follows the same grammar for the pages; the tests below keep the two in
/// agreement.
pub fn refusal_code(error: &str) -> Option<&str> {
    if !error.ends_with(')') {
        return None;
    }
    let code = error.get(error.rfind(" (")? + 2..error.len() - 1)?;
    is_code(code).then_some(code)
}

/// Whether `code` is shaped like a service code.
fn is_code(code: &str) -> bool {
    // Capitals, as in "START_IN_PROGRESS".
    if code.starts_with(|c: char| c.is_ascii_uppercase())
        && code.chars().all(|c| c.is_ascii_uppercase() || c == '_')
    {
        return true;
    }
    // Lower-case words joined by "_", at least two, as in "parse_error";
    // one word alone is not told apart from the words' own.
    code.contains('_')
        && code
            .split('_')
            .all(|word| !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase()))
}

/// A connection to the running service.
pub struct ServiceClient {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    state: ForagerState,
}

impl ServiceClient {
    /// Connect to the service whose socket and token are in `dir`.
    pub async fn connect(dir: &Path) -> Result<Self> {
        let token = tokio::fs::read_to_string(dir.join("token"))
            .await
            .context("The Forager service is not running (no token file)")?;
        let stream = UnixStream::connect(dir.join("socket"))
            .await
            .context("The Forager service is not running (cannot connect to its socket)")?;
        let (rd, writer) = stream.into_split();
        let mut client = Self {
            reader: BufReader::new(rd),
            writer,
            state: crate::service::state_machine::ServiceStateMachine::initial_state(),
        };

        client.state = client
            .exchange(&Command::Hello {
                version: PROTOCOL_VERSION,
                token: token.trim().to_string(),
            })
            .await?;
        Ok(client)
    }

    /// The service's state as of the last message from it.
    pub fn state(&self) -> &ForagerState {
        &self.state
    }

    /// Send one command and return its state snapshot. Consume the connection
    /// so a late reply after cancellation or timeout cannot answer another command.
    pub async fn send(mut self, cmd: Command) -> Result<ForagerState> {
        self.exchange(&cmd).await
    }

    async fn exchange(&mut self, cmd: &Command) -> Result<ForagerState> {
        timeout(reply_timeout(cmd), async {
            self.write(cmd).await?;
            self.read_reply().await
        })
        .await
        .context("Timed out waiting for the Forager service to reply")?
    }

    /// Wait for the next message from the service. `None` once it has closed
    /// the connection.
    pub async fn next_event(&mut self) -> Result<Option<Event>> {
        let mut line = String::new();
        if self.reader.read_line(&mut line).await? == 0 {
            return Ok(None);
        }
        let event = Event::from_line(&line).context("Unreadable message from the service")?;
        if let Event::State(state) = &event {
            self.state = state.clone();
        }
        Ok(Some(event))
    }

    async fn write(&mut self, cmd: &Command) -> Result<()> {
        self.writer.write_all(cmd.to_line()?.as_bytes()).await?;
        self.writer.flush().await?;
        Ok(())
    }

    /// Observer events can precede the terminal reply on the same socket.
    async fn read_reply(&mut self) -> Result<ForagerState> {
        loop {
            match self.next_event().await? {
                None => return Err(anyhow!("The Forager service closed the connection")),
                Some(Event::Reply(state)) => return Ok(state),
                Some(Event::Error { code, text }) => {
                    return Err(anyhow!("{}", refusal_string(&text, &code)));
                }
                Some(Event::VersionMismatch {
                    min_version,
                    max_version,
                }) => {
                    return Err(anyhow!(
                        "The Forager service speaks protocol versions {min_version} to {max_version}, not {PROTOCOL_VERSION}"
                    ));
                }
                Some(Event::State(_) | Event::Notice { .. } | Event::Exiting) => {}
            }
        }
    }
}

/// Connect to the service in `dir`, send one command and return the state
/// after it.
pub async fn send_command_in(dir: &Path, cmd: Command) -> Result<ForagerState> {
    ServiceClient::connect(dir).await?.send(cmd).await
}

/// [`send_command_in`] after `checks`, which may take a while and may start the
/// service. The command counts as asked for before them, so a stop of every
/// relay meanwhile ends a start.
pub async fn send_command_after(
    dir: &Path,
    checks: impl Future<Output = Result<(), String>>,
    cmd: Command,
) -> Result<ForagerState, String> {
    let service = ServiceClient::connect(dir).await;
    checks.await?;
    match service {
        Ok(service) => service.send(cmd).await,
        Err(_) => send_command_in(dir, cmd).await,
    }
    .map_err(|e| e.to_string())
}

/// What a window learned from saying Hello on the service socket.
#[derive(Debug)]
pub enum HelloOutcome {
    /// A service this window can talk to answered.
    Running,
    /// Nothing answered on the socket.
    NotRunning,
    /// A service answered, but an older one this window cannot talk to,
    /// which has to be replaced. Carries what the socket showed of the
    /// process behind it: its process id and the user it runs as, `None`
    /// when the socket does not show them.
    Older {
        pid: Option<i32>,
        uid: Option<u32>,
    },
    /// The socket answered in a way that leaves the service unusable, with
    /// the reason.
    Unusable(String),
}

/// How long a window waits for a service to answer Hello. A service that
/// is handing its task back to a newer window answers only once that is
/// done, which runs hivectl.
const HELLO_TIMEOUT: Duration = Duration::from_secs(60);

/// A running service of another build of Forager.
#[derive(Debug)]
pub struct OtherBuild {
    /// The protocol version it speaks.
    protocol: u32,
    /// The hive it runs a relay for, unless the contributor has asked it to
    /// stop.
    pub lending_for: Option<String>,
    /// The relays beside the hive's own that it runs, unless it is asked to stop.
    pub named: Vec<String>,
}

/// The service in `dir`, if it answers and is not from the build `own`. One
/// that refuses this window's protocol version is left to [`say_hello`].
pub async fn other_build(dir: &Path, own: Option<&str>) -> Option<OtherBuild> {
    let own = own?;
    let answer = timeout(HELLO_TIMEOUT, async {
        let token = tokio::fs::read_to_string(dir.join("token")).await.ok()?;
        let mut stream = UnixStream::connect(dir.join("socket")).await.ok()?;
        // The oldest version, so that no service takes this for the takeover.
        let hello = Command::Hello {
            version: MIN_PROTOCOL_VERSION,
            token: token.trim().to_string(),
        };
        stream.write_all(hello.to_line().ok()?.as_bytes()).await.ok()?;
        BufReader::new(stream).lines().next_line().await.ok()?
    })
    .await
    .ok()??;
    // Not read as a `ForagerState`: another build's state can hold values
    // this one does not know. A build from before `build` sends none.
    let answer: serde_json::Value = serde_json::from_str(&answer).ok()?;
    if answer["type"] != "Reply" || answer["build"] == own {
        return None;
    }
    let runs = |relay: &serde_json::Value| !relay.is_null() && relay["status"] != "stopped";
    let goes_on = answer["after_task"].is_null();
    let own = answer["hive"]["hive_name"].as_str();
    // The hive's own relay can have a row there too.
    let rows = answer["relays"].as_array().into_iter().flatten();
    let named = rows.filter(|row| goes_on && runs(&row["relay"]));
    let named = named.filter_map(|row| row["name"].as_str()).filter(|name| Some(*name) != own);
    Some(OtherBuild {
        protocol: answer["protocol"].as_u64()?.try_into().ok()?,
        lending_for: own.filter(|_| goes_on && runs(&answer["relay"])).map(str::to_string),
        named: named.map(str::to_string).collect(),
    })
}

/// Have the service `other` in `dir` hand its task back, stop its relays and
/// let go of the socket. Every build since #290 does that for a window that
/// knows the token and speaks a newer protocol than its own, so this says it
/// does. It works across sandboxes too, where no signal reaches the service.
pub async fn retire(dir: &Path, other: &OtherBuild) -> HelloOutcome {
    say_hello_as(dir, other.protocol + 1, STOP_REPLY_TIMEOUT).await
}

/// Say Hello to the service whose socket and token are in `dir`, the way a
/// window does when it starts, and report what answered.
pub async fn say_hello(dir: &Path) -> HelloOutcome {
    say_hello_as(dir, PROTOCOL_VERSION, HELLO_TIMEOUT).await
}

async fn say_hello_as(dir: &Path, version: u32, limit: Duration) -> HelloOutcome {
    let token = match tokio::fs::read_to_string(dir.join("token")).await {
        Ok(token) => token,
        Err(_) => return HelloOutcome::NotRunning,
    };
    let stream = match UnixStream::connect(dir.join("socket")).await {
        Ok(stream) => stream,
        Err(_) => return HelloOutcome::NotRunning,
    };
    let peer = socket::peer_credentials(&stream);
    let (rd, mut wr) = stream.into_split();

    let answer: Result<HelloOutcome> = timeout(limit, async {
        let hello = Command::Hello {
            version,
            token: token.trim().to_string(),
        };
        wr.write_all(hello.to_line()?.as_bytes()).await?;
        wr.flush().await?;

        let mut lines = BufReader::new(rd).lines();
        loop {
            let Some(line) = lines.next_line().await? else {
                anyhow::bail!("closed the connection without answering Hello");
            };
            match Event::from_line(&line)? {
                // A service whose lowest supported version is above this
                // window's is newer than the window: replacing it would
                // put an older service in its place, so leave it alone.
                Event::VersionMismatch { min_version, max_version }
                    if PROTOCOL_VERSION < min_version =>
                {
                    return Ok(HelloOutcome::Unusable(format!(
                        "the running Forager service is newer than this window (it speaks \
                         protocol versions {min_version} to {max_version}, this window \
                         {PROTOCOL_VERSION}); update this window or stop the service"
                    )));
                }
                // Otherwise the service is older and refuses this window's
                // version: the window has to replace it. `peer_credentials`
                // reports pid 0 when the peer is in another pid namespace;
                // that is filtered here, once, as "pid unknown".
                Event::VersionMismatch { .. } => {
                    return Ok(HelloOutcome::Older {
                        pid: peer.map(|(pid, _)| pid).filter(|pid| *pid > 0),
                        uid: peer.map(|(_, uid)| uid),
                    });
                }
                Event::Reply(_) | Event::State(_) => return Ok(HelloOutcome::Running),
                Event::Error { code, text } => {
                    return Ok(HelloOutcome::Unusable(refusal_string(&text, &code)));
                }
                // Notices can come first; the answer follows.
                Event::Notice { .. } | Event::Exiting => {}
            }
        }
    })
    .await
    .unwrap_or_else(|_| {
        Err(anyhow!(
            "did not answer Hello within {} seconds",
            limit.as_secs()
        ))
    });

    match answer {
        Ok(outcome) => outcome,
        Err(e) => HelloOutcome::Unusable(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::AuthToken;
    use crate::service::{
        ForagerService, ServiceOptions, runtime::tests::settle_startup_adoption,
        socket::SocketConfig, state_machine::ServiceStateMachine,
    };
    use tokio::time::{Duration, timeout};

    #[test]
    fn the_code_is_read_back_as_it_is_written() {
        // The codes the front-ends tell apart, as the flattening writes them.
        for (text, code) in [
            (
                "Forager is still starting up. Try again in a moment.",
                "START_IN_PROGRESS",
            ),
            (
                "Failed to parse command: unknown command Exit",
                "parse_error",
            ),
            (
                "The relay could not be stopped; it may still take work",
                "RELAY_STOP_FAILED",
            ),
            ("No answer", "command_failed"),
        ] {
            let refused = refusal_string(text, code);
            assert_eq!(refused, format!("{text} ({code})"));
            assert_eq!(refusal_code(&refused), Some(code));
        }
    }

    #[test]
    fn a_bracketed_ending_that_is_no_code_is_the_words_own() {
        // Ends in a digit, and holds a space: the words' own.
        assert_eq!(refusal_code("Could not run the command (os error 2)"), None);
        // One lower-case word alone is not a code.
        assert_eq!(refusal_code("The relay ended (unknown)"), None);
        // Mixed case, and brackets without the space before them.
        assert_eq!(refusal_code("The relay ended (NotACode)"), None);
        assert_eq!(refusal_code("The words end in brackets)"), None);
        assert_eq!(refusal_code("No brackets at all"), None);
        assert_eq!(refusal_code(""), None);
    }

    #[tokio::test]
    async fn concurrent_commands_get_their_own_replies() {
        let dir = tempfile::tempdir().unwrap();
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(std::sync::Arc::new(crate::hive::fake::FakeHiveClient::new())),
                ..ServiceOptions::default()
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;
        let mut watcher = ServiceClient::connect(dir.path()).await.unwrap();
        let starter = ServiceClient::connect(dir.path()).await.unwrap();
        let joiner = ServiceClient::connect(dir.path()).await.unwrap();
        let (start, joined) = timeout(Duration::from_secs(2), async {
            tokio::join!(
                starter.send(Command::Start { relay: None }),
                joiner.send(Command::JoinHive {
                    hub: "https://hub.example.com".into(),
                    address: None,
                    hive: "bees".into(),
                })
            )
        })
        .await
        .unwrap();
        assert!(start.unwrap_err().to_string().contains("SETUP_INCOMPLETE"));
        assert_eq!(joined.unwrap().hive.unwrap().hive_name, "bees");
        let event = timeout(Duration::from_secs(2), watcher.next_event())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(event, Some(Event::State(s)) if s.hive.as_ref().is_some_and(|h| h.hive_name == "bees"))
        );
        service.shutdown().await.unwrap();
    }

    async fn service_in(dir: &Path) -> ForagerService {
        let hive = Some(std::sync::Arc::new(crate::hive::fake::FakeHiveClient::new()) as _);
        let options = ServiceOptions { hive, ..ServiceOptions::default() };
        let config = SocketConfig::in_dir(dir, AuthToken::new());
        let service = ForagerService::start_with(config, options).await.unwrap();
        settle_startup_adoption(&service).await;
        service
    }

    const START: Command = Command::Start { relay: None };

    #[tokio::test]
    async fn a_stop_during_the_checks_ends_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let service = service_in(dir.path()).await;
        let checks = async {
            let stop = Command::Quit { finish_first: false, relay: None };
            send_command_in(dir.path(), stop).await.unwrap();
            Ok(())
        };
        let ended = send_command_after(dir.path(), checks, START).await.unwrap_err();
        assert!(ended.contains("START_CANCELLED"), "{ended}");
        // The next one is no longer held back by that stop.
        let next = send_command_after(dir.path(), async { Ok(()) }, START).await.unwrap_err();
        assert!(next.contains("SETUP_INCOMPLETE"), "{next}");
        service.shutdown().await.unwrap();
    }

    /// The checks start the service when it does not run.
    #[tokio::test]
    async fn a_start_reaches_a_service_that_the_checks_started() {
        let dir = tempfile::tempdir().unwrap();
        let mut service = None;
        let checks = async {
            service = Some(service_in(dir.path()).await);
            Ok(())
        };
        let answer = send_command_after(dir.path(), checks, START).await.unwrap_err();
        assert!(answer.contains("SETUP_INCOMPLETE"), "{answer}");
        let failed = async { Err("no hivectl".to_string()) };
        let answer = send_command_after(dir.path(), failed, START).await.unwrap_err();
        assert_eq!(answer, "no hivectl");
        service.unwrap().shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn unreadable_command_returns_parse_error() {
        let dir = tempfile::tempdir().unwrap();
        let service = ForagerService::start(SocketConfig::in_dir(dir.path(), AuthToken::new()))
            .await
            .unwrap();
        let mut client = ServiceClient::connect(dir.path()).await.unwrap();
        client
            .writer
            .write_all(b"{\"type\":\"FutureCommand\"}\n")
            .await
            .unwrap();
        let error = timeout(Duration::from_secs(2), client.read_reply())
            .await
            .expect("parse error did not finish the reply")
            .unwrap_err();
        assert_eq!(
            refusal_code(&error.to_string()),
            Some("parse_error"),
            "{error}"
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn service_rejects_the_old_reply_protocol() {
        let dir = tempfile::tempdir().unwrap();
        let service = ForagerService::start(SocketConfig::in_dir(dir.path(), AuthToken::new()))
            .await
            .unwrap();
        let stream = UnixStream::connect(service.socket_path()).await.unwrap();
        let (rd, mut writer) = stream.into_split();
        let hello = Command::Hello {
            version: 1,
            token: service.auth_token().to_string(),
        };
        writer
            .write_all(hello.to_line().unwrap().as_bytes())
            .await
            .unwrap();
        let line = timeout(
            Duration::from_secs(2),
            BufReader::new(rd).lines().next_line(),
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        assert!(matches!(
            Event::from_line(&line).unwrap(),
            Event::VersionMismatch {
                min_version: 2,
                max_version: 2
            }
        ));
        service.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn silent_service_hello_times_out() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("token"), "test-token").unwrap();
        // Keep the socket open without answering Hello.
        let _listener = tokio::net::UnixListener::bind(dir.path().join("socket")).unwrap();
        let error = timeout(Duration::from_secs(30), ServiceClient::connect(dir.path()))
            .await
            .expect("hello exceeded its deadline")
            .err()
            .expect("silent hello succeeded");
        assert!(error.to_string().contains("Timed out"), "{error}");
    }

    #[tokio::test(start_paused = true)]
    async fn silent_service_times_out() {
        let (stream, _silent_peer) = UnixStream::pair().unwrap();
        let (rd, writer) = stream.into_split();
        let client = ServiceClient {
            reader: BufReader::new(rd),
            writer,
            state: ServiceStateMachine::initial_state(),
        };
        // Start has its own, much longer wait, so a command with the
        // ordinary one stands in here.
        let error = timeout(Duration::from_secs(30), client.send(Command::Pause { relay: None }))
            .await
            .expect("command exceeded its deadline")
            .unwrap_err();
        assert!(error.to_string().contains("Timed out"), "{error}");
    }

    #[tokio::test]
    async fn saying_hello_finds_a_running_service() {
        let dir = tempfile::tempdir().unwrap();
        let service = ForagerService::start(SocketConfig::in_dir(dir.path(), AuthToken::new()))
            .await
            .unwrap();
        assert!(matches!(
            say_hello(dir.path()).await,
            HelloOutcome::Running
        ));
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn saying_hello_finds_nothing_without_a_service() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            say_hello(dir.path()).await,
            HelloOutcome::NotRunning
        ));
    }

    #[tokio::test]
    async fn saying_hello_names_an_older_service() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("token"), "an-older-token").unwrap();
        let listener = tokio::net::UnixListener::bind(dir.path().join("socket")).unwrap();
        // Stand in for a service from an older build: it accepts the
        // connection, then refuses the newer window's version.
        let older = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (rd, mut wr) = stream.into_split();
            let mut hello = String::new();
            BufReader::new(rd).read_line(&mut hello).await.unwrap();
            let refusal = Event::VersionMismatch {
                min_version: 2,
                max_version: 2,
            };
            wr.write_all(refusal.to_line().unwrap().as_bytes())
                .await
                .unwrap();
        });
        match say_hello(dir.path()).await {
            HelloOutcome::Older {
                pid: Some(pid),
                uid: Some(_),
            } => assert!(pid > 0),
            other => panic!("expected an older service, got {other:?}"),
        }
        older.await.unwrap();
    }

    #[tokio::test]
    async fn a_newer_service_is_left_running() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("token"), "a-newer-token").unwrap();
        let listener = tokio::net::UnixListener::bind(dir.path().join("socket")).unwrap();
        let newer = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (rd, mut wr) = stream.into_split();
            let mut hello = String::new();
            BufReader::new(rd).read_line(&mut hello).await.unwrap();
            let refusal = Event::VersionMismatch {
                min_version: PROTOCOL_VERSION + 1,
                max_version: PROTOCOL_VERSION + 1,
            };
            wr.write_all(refusal.to_line().unwrap().as_bytes())
                .await
                .unwrap();
        });
        match say_hello(dir.path()).await {
            HelloOutcome::Unusable(reason) => assert!(reason.contains("newer"), "{reason}"),
            other => panic!("expected an unusable newer service, got {other:?}"),
        }
        newer.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn saying_hello_to_a_silent_service_gives_up() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("token"), "test-token").unwrap();
        // Keep the socket open without answering Hello.
        let _listener = tokio::net::UnixListener::bind(dir.path().join("socket")).unwrap();
        match say_hello(dir.path()).await {
            HelloOutcome::Unusable(reason) => {
                assert!(reason.contains("did not answer"), "{reason}")
            }
            other => panic!("expected an unusable service, got {other:?}"),
        }
    }
}
