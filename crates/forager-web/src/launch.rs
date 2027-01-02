//! Starting Forager: one Forager runs at a time, and every start opens a tab
//! on it.

use crate::pages::Pages;
use crate::peer::OwnUser;
use crate::secret::{
    Running, random_hex, read_running, remove_running, running_file, write_running,
};
use crate::server::{self, App};
use forager_core::service::{ensure_service_running, get_service_state, replace_other_build, socket};
use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};
use tracing::{info, warn};

/// How long the browser opener may take to say whether it opened something:
/// one that keeps a browser running itself never ends, so after this it is
/// taken to have worked.
const OPEN_WAIT: Duration = Duration::from_secs(10);

/// The port Forager listens on unless another program has it: a tab left
/// open finds the next Forager there, and says that it must be opened again.
pub const PORT: u16 = 47837;

/// Start Forager, or open a tab on the one that runs. A link that names a
/// hive (`crate::link`) decides the page the tab opens at.
pub async fn start(ui: Pages, browser: bool, hive: Option<String>) -> anyhow::Result<()> {
    // Watched from here on, before anything is started: a terminal that
    // closes while Forager starts must not end it either (`crate::signals`).
    let mut watched = crate::signals::watch();
    let file = running_file(&socket::default_dir());
    let own = forager_core::version::build_id();
    if let Some(running) = read_running(&file) {
        if is_other_build(&running, own) {
            // Another build's web server is replaced, as
            // docs/architecture.md says of the service: it ends, its
            // service hands its task back below, and the page this start
            // opens offers to start the same relays again.
            if let Err(e) = end_other_build(&running, &file).await {
                warn!("Cannot replace the web server of another build: {e}");
                match ask_for_tab(&running, hive.as_deref()).await {
                    Ok(address) => {
                        info!("Opening a tab on the Forager that runs instead");
                        show(&address, browser);
                        return Ok(());
                    }
                    Err(e) => info!("It does not answer either ({e}); starting"),
                }
            }
        } else {
            match ask_for_tab(&running, hive.as_deref()).await {
                Ok(address) => {
                    info!("Forager already runs; opening a tab on it");
                    show(&address, browser);
                    return Ok(());
                }
                Err(e) => info!("The Forager that ran last does not answer ({e}); starting"),
            }
        }
    }

    // A service another build left running would go on without this build's
    // fixes and commands, so it hands its task back and lets go of the
    // socket, and this start runs its own in its place. A start does this
    // once, so two builds do not replace each other's service in turn.
    if let Err(e) = replace_other_build().await {
        warn!("Cannot replace the service of another build: {e}");
    }
    ensure_service_running().await?;
    let state = get_service_state().await;
    let listener = match tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)).await {
        Ok(listener) => listener,
        Err(_) => tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?,
    };
    let port = listener.local_addr()?.port();
    // The session tabs are served on an origin of their own, `127.0.0.2`,
    // with the same port when it is free: what a session's AI writes cannot
    // reach the pages' commands from there, nor another relay's session
    // (crate::session).
    let session_listener = {
        let same = tokio::net::TcpListener::bind((crate::guard::SESSIONS_ADDRESS, port)).await;
        match same {
            Ok(listener) => listener,
            Err(_) => {
                tokio::net::TcpListener::bind((crate::guard::SESSIONS_ADDRESS, 0)).await?
            }
        }
    };
    let session_port = session_listener.local_addr()?.port();
    let app = App::new(port, session_port, random_hex(), ui);
    write_running(
        &file,
        &Running {
            port,
            secret: app.secret.clone(),
            pid: std::process::id(),
            build: own.map(str::to_string),
        },
    )?;
    info!("Forager listens on http://127.0.0.1:{port}/");

    let watcher = tokio::spawn(crate::watch::watch(app.clone()));
    let next = crate::link::landing(hive.as_deref(), &state);
    show(&app.tab_address(&next), browser);

    // Both origins end together: whichever of the quit, the signals or the
    // watcher's end comes first lets each server finish its answers. A
    // terminal that closes is not an end (`crate::signals`): the service and
    // the pages go on, as they do when Forager is started from the app menu.
    let (stop, mut stopped_pages) = tokio::sync::watch::channel(());
    let mut stopped_sessions = stopped_pages.clone();
    let ending = app.clone();
    let shutdown = tokio::spawn(async move {
        let quit = async {
            let _ = watcher.await;
            "Forager was quit"
        };
        let said = watched.wait_for_end(quit, crate::signals::detach_from_terminal).await;
        info!("{said}");
        // Let the tabs hear the last event before their streams end.
        tokio::time::sleep(Duration::from_millis(200)).await;
        ending.end();
        let _ = stop.send(());
    });
    // Each origin bounds how long a connection may take to send its request
    // headers (crate::serve).
    let pages = crate::serve::serve(OwnUser(listener), server::router(app.clone()), async move {
        let _ = stopped_pages.changed().await;
    });
    let sessions = crate::serve::serve(
        OwnUser(session_listener),
        server::router(app.clone()),
        async move {
            let _ = stopped_sessions.changed().await;
        },
    );
    let ((), (), _) = tokio::join!(pages, sessions, shutdown);
    remove_running(&file);
    Ok(())
}

/// Whether the Forager `running` describes is from another build than this
/// one: a start of another build replaces it, as it replaces its service.
/// Without a build of its own, this one cannot tell, so it takes the Forager
/// that runs for its own.
fn is_other_build(running: &Running, own: Option<&str>) -> bool {
    own.is_some_and(|own| running.build.as_deref() != Some(own))
}

/// How long a start waits for the Forager of another build to answer the
/// ask that makes sure it is the one the running file names: it can be busy
/// ending a relay, which its own answer waits for, so this covers what the
/// service's Hello covers.
const OTHER_ASK_WAIT: Duration = Duration::from_secs(65);

/// How long a start waits for the web server of another build to end after
/// its signal: it lets its tabs' streams end, which is quick.
const OTHER_END_WAIT: Duration = Duration::from_secs(10);

/// How often a start looks whether the Forager of another build has ended.
const OTHER_END_LOOK: Duration = Duration::from_millis(100);

/// End the web server of another build, so this start takes its place: it
/// ends the way SIGTERM ends every Forager, without touching its service —
/// the service is retired by [`replace_other_build`] once this one cannot
/// be restarted by the web server's watcher anymore, so no relay is left
/// unsupervised and the next page offers to start the same relays again.
///
/// Only the Forager the running file names is signalled: the ask first makes
/// sure it answers with this secret, so the process the file names is the
/// one that wrote it, not a later one under the same process id. Nothing is
/// signalled when it does not answer: then there is nothing to replace, and
/// the caller starts anyway.
async fn end_other_build(running: &Running, file: &std::path::Path) -> anyhow::Result<()> {
    if running.pid == std::process::id() {
        anyhow::bail!("the running file names this very process");
    }
    if let Err(e) = ask_for_tab_within(running, None, OTHER_ASK_WAIT).await {
        // Nothing answers as the Forager the file names, so nothing is
        // signalled: whatever runs under its process id is not it.
        info!("The Forager of another build does not answer ({e}); nothing to end");
        return Ok(());
    }
    info!("Ending the web server of another build of Forager");
    if unsafe { libc::kill(running.pid as libc::pid_t, libc::SIGTERM) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let until = Instant::now() + OTHER_END_WAIT;
    loop {
        let gone = read_running(file).is_none_or(|now| now.pid != running.pid);
        if gone || Instant::now() >= until {
            if !gone {
                anyhow::bail!("it did not end");
            }
            return Ok(());
        }
        tokio::time::sleep(OTHER_END_LOOK).await;
    }
}

/// Ask the Forager that `running` describes for the address of a new tab,
/// at the hive a link names when there is one. Only that Forager's own tab
/// address is taken for an answer: the port is public once the Forager that
/// wrote `running` is gone, and whatever else may be listening on it must
/// not have the browser opened where it chose.
async fn ask_for_tab(running: &Running, hive: Option<&str>) -> anyhow::Result<String> {
    ask_for_tab_within(running, hive, Duration::from_secs(5)).await
}

/// [`ask_for_tab`] with the wait for the answer given: a start that opens a
/// tab waits briefly, one that ends another build waits as long as the
/// service's Hello can take.
async fn ask_for_tab_within(
    running: &Running,
    hive: Option<&str>,
    limit: Duration,
) -> anyhow::Result<String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(limit)
        .build()?;
    let url = format!(
        "http://{}/launch/ticket",
        SocketAddr::from((Ipv4Addr::LOCALHOST, running.port))
    );
    let mut ask = serde_json::json!({});
    if let Some(hive) = hive {
        ask["hive"] = serde_json::Value::String(hive.to_string());
    }
    let answer: serde_json::Value = client
        .post(url)
        .header(crate::guard::SECRET_HEADER, &running.secret)
        .json(&ask)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let address = answer["address"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("no address in the answer"))?;
    if !is_own_tab_address(&address, running.port) {
        anyhow::bail!("what answers on port {} is not the Forager that runs", running.port);
    }
    Ok(address)
}

/// Whether `address` is a tab address of the Forager listening on `port`:
/// `http://127.0.0.1:<port>/open?ticket=…` with a ticket of hexadecimal
/// digits, as `crate::server::App::tab_address` makes them, and nothing
/// else — no other site, scheme, host or port.
pub fn is_own_tab_address(address: &str, port: u16) -> bool {
    let Some(ticket) = address.strip_prefix(&format!("http://127.0.0.1:{port}/open?ticket="))
    else {
        return false;
    };
    !ticket.is_empty() && ticket.chars().all(|c| c.is_ascii_hexdigit())
}

/// Open `address` in the browser, or say which address to open when there is
/// no desktop to open it on, or no browser could be opened. The opener's
/// answer is waited for in the background, so the pages are served at once
/// whatever the opener does; the address is said only when the answer comes
/// back and no browser was opened.
fn show(address: &str, browser: bool) {
    let desktop =
        std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
    if browser && desktop {
        let said = address.to_owned();
        open_browser(address).when_known(move |opened| {
            if !opened {
                say_the_address(&said);
            }
        });
        return;
    }
    say_the_address(address);
}

/// For the person at the terminal, not the log: the address holds a ticket.
fn say_the_address(address: &str) {
    println!("Forager runs. Open this address in your browser within a minute:\n\n  {address}\n");
    println!("Start Forager again for a new address.");
}

/// Open `url` in the person's browser, as the window's opener did: the
/// sign-ins and the Feedback page open pages on the web with it. Whether it
/// worked is the [`Opening`] that comes back, learned in the background: a
/// program that cannot be started, or that ends with a failure, opened
/// nothing, and without asking for its answer the address would be shown
/// nowhere. The cause is logged, not passed on, so a report's text or a
/// sign-in's fixed error wording never carries it.
pub fn open_browser(url: &str) -> Opening {
    opened_by("xdg-open", url, OPEN_WAIT)
}

/// A browser opener at work. Whether it opened a browser is learned in the
/// background — an opener that keeps the browser running itself never ends,
/// so its answer cannot be waited for by anything that must go on now: the
/// serving of the pages, or the ask for a sign-in's code.
pub struct Opening {
    heard: std::sync::mpsc::Receiver<bool>,
}

impl Opening {
    /// The opener's answer, when it is known: whether a browser was opened.
    /// This waits for the opener to end, so it can take [`OPEN_WAIT`]; only
    /// what must have the answer before going on asks for it, off the async
    /// workers (`tokio::task::spawn_blocking`), which answer other pages
    /// meanwhile.
    pub fn opened(&self) -> bool {
        self.heard.recv().unwrap_or(true)
    }

    /// Tell `follow` the answer when it comes, without waiting for it here.
    pub fn when_known(self, follow: impl FnOnce(bool) + Send + 'static) {
        std::thread::spawn(move || follow(self.opened()));
    }
}

#[cfg(test)]
impl Opening {
    /// An opening whose answer is already known, for tests.
    pub(crate) fn known(opened: bool) -> Self {
        let (answer, heard) = std::sync::mpsc::channel();
        answer.send(opened).unwrap();
        Self { heard }
    }

    /// An opening whose answer `say` gives later, for tests: nothing is
    /// heard until it does.
    pub(crate) fn later() -> (Self, std::sync::mpsc::Sender<bool>) {
        let (answer, heard) = std::sync::mpsc::channel();
        (Self { heard }, answer)
    }
}

/// Ask `program` to open `url`, and learn in the background whether it
/// worked: a program that cannot be started, or that ends with a failure,
/// opened nothing. One that is still running after `wait` is taken to have
/// opened a browser, as one does that keeps the browser running itself.
fn opened_by(program: &str, url: &str, wait: Duration) -> Opening {
    let opened = std::process::Command::new(program)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let (answer, heard) = std::sync::mpsc::channel();
    match opened {
        Ok(mut child) => {
            let program = program.to_owned();
            std::thread::spawn(move || {
                let _ = answer.send(answer_of(&mut child, &program, wait));
            });
        }
        Err(e) => {
            warn!("Cannot open the browser: {e}");
            let _ = answer.send(false);
        }
    }
    Opening { heard }
}

/// The opener's answer once it ends: a failure opened nothing, and one still
/// running after `wait` is taken to have worked.
fn answer_of(child: &mut std::process::Child, program: &str, wait: Duration) -> bool {
    let deadline = std::time::Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return true,
            Ok(Some(status)) => {
                warn!("Cannot open the browser: {program} ended with {status}");
                return false;
            }
            Ok(None) if std::time::Instant::now() >= deadline => return true,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                warn!("Cannot open the browser: {e}");
                return false;
            }
        }
    }
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;
