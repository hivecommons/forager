//! Starting Forager: one Forager runs at a time, and every start opens a tab
//! on it.

use crate::pages::Pages;
use crate::peer::OwnUser;
use crate::secret::{
    Running, random_hex, read_running, remove_running, running_file, write_running,
};
use crate::server::{self, App};
use forager_core::service::{ensure_service_running, get_service_state, socket};
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;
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
    let file = running_file(&socket::default_dir());
    if let Some(running) = read_running(&file) {
        match ask_for_tab(&running, hive.as_deref()).await {
            Ok(address) => {
                info!("Forager already runs; opening a tab on it");
                show(&address, browser);
                return Ok(());
            }
            Err(e) => info!("The Forager that ran last does not answer ({e}); starting"),
        }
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
        },
    )?;
    info!("Forager listens on http://127.0.0.1:{port}/");

    let watcher = tokio::spawn(crate::watch::watch(app.clone()));
    let next = crate::link::landing(hive.as_deref(), &state);
    show(&app.tab_address(&next), browser);

    // Both origins end together: whichever of the quit, the signals or the
    // watcher's end comes first lets each server finish its answers.
    let (stop, mut stopped_pages) = tokio::sync::watch::channel(());
    let mut stopped_sessions = stopped_pages.clone();
    let ending = app.clone();
    let shutdown = tokio::spawn(async move {
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        let term = async {
            match sigterm.as_mut() {
                Some(s) => {
                    s.recv().await;
                }
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = watcher => info!("Forager was quit"),
            _ = tokio::signal::ctrl_c() => info!("Shutdown signal received"),
            _ = term => info!("Shutdown signal received"),
        }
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

/// Ask the Forager that `running` describes for the address of a new tab,
/// at the hive a link names when there is one. Only that Forager's own tab
/// address is taken for an answer: the port is public once the Forager that
/// wrote `running` is gone, and whatever else may be listening on it must
/// not have the browser opened where it chose.
async fn ask_for_tab(running: &Running, hive: Option<&str>) -> anyhow::Result<String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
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
    /// what must have the answer before going on asks for it.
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
