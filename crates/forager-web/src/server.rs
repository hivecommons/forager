//! The web server: Forager's pages, the commands they call, and the events
//! that keep every open tab up to date.
//!
//! - `GET /open?ticket=…` redeems a one-time ticket for the cookie with the
//!   secret, and leads on to the page the ticket names.
//! - `POST /launch/ticket` gives another start of this program a ticket, so
//!   that it opens a tab on this Forager instead of starting a second one.
//! - `POST /api/invoke/<command>` runs a command (`crate::commands`).
//! - `GET /api/events` is a stream of server-sent events: `forager://state`
//!   with each new state, `forager://disconnected` when the background
//!   service does not answer, `forager://channel` with what a command sends a
//!   page's channel, and `forager://exited` when Forager has quit.
//! - Anything else is a file of the built frontend.
//!
//! Every request passes `crate::guard` first.

use crate::commands::{self, ChannelSend};
use crate::guard::{self, Kind, Refusal};
use crate::secret::Tickets;
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Response,
        sse::{Event as Sse, KeepAlive},
    },
    routing::{get, post},
};
use futures_util::stream::{self, Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// One event for every open tab: its name and its payload.
pub type TabEvent = (String, Value);

/// What the server knows and shares between its requests.
pub struct App {
    pub port: u16,
    pub secret: String,
    pub tickets: Tickets,
    /// The built frontend (`dist/`).
    pub ui: PathBuf,
    pub events: broadcast::Sender<TabEvent>,
    /// The last state, for a tab that starts listening now.
    pub last_state: Mutex<Option<Value>>,
    /// Set when the server ends, which ends every tab's stream of events:
    /// the server waits for its connections to close.
    ended: tokio::sync::watch::Sender<bool>,
}

impl App {
    pub fn new(port: u16, secret: String, ui: PathBuf) -> Arc<Self> {
        Arc::new(App {
            port,
            secret,
            tickets: Tickets::default(),
            ui,
            events: broadcast::channel(256).0,
            last_state: Mutex::new(None),
            ended: tokio::sync::watch::channel(false).0,
        })
    }

    /// Pass `payload` as the event `name` to every open tab.
    pub fn publish(&self, name: &str, payload: Value) {
        if name == "forager://state" {
            *self.last_state.lock().unwrap() = Some(payload.clone());
        } else if name == "forager://disconnected" || name == "forager://exited" {
            *self.last_state.lock().unwrap() = None;
        }
        let _ = self.events.send((name.to_string(), payload));
    }

    /// End every tab's stream of events.
    pub fn end(&self) {
        self.ended.send_replace(true);
    }

    /// The address of a new tab that leads to the page `next`.
    pub fn tab_address(&self, next: &str) -> String {
        let ticket = self.tickets.issue(next.to_string());
        format!("http://127.0.0.1:{}/open?ticket={ticket}", self.port)
    }
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/open", get(open))
        .route("/launch/ticket", post(launch_ticket))
        .route("/api/invoke/{command}", post(invoke))
        .route("/api/events", get(events))
        .fallback(get(file))
        .layer(middleware::from_fn_with_state(app.clone(), guard_layer))
        .with_state(app)
}

/// Refuse every request `crate::guard` refuses, and give every answer the
/// headers that keep it in Forager's own tabs.
async fn guard_layer(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let kind = Kind::of(request.uri().path());
    let headers = request.headers();
    // A header that decides must be there once: with two, which one counts
    // would depend on who reads it.
    let repeated = [
        "host",
        "origin",
        "sec-fetch-site",
        "cookie",
        guard::SECRET_HEADER,
    ]
    .iter()
    .any(|name| headers.get_all(*name).iter().count() > 1);
    if repeated {
        return refused(kind, Refusal::Origin);
    }
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let parts = guard::Request {
        method_is_get: request.method() == Method::GET,
        host: text("host"),
        origin: text("origin"),
        sec_fetch_site: text("sec-fetch-site"),
        cookie: text("cookie"),
        secret_header: text(guard::SECRET_HEADER),
        request_header: text(guard::REQUEST_HEADER) == Some("1"),
    };
    let mut response = match guard::check(kind, &parts, app.port, &app.secret) {
        Ok(()) => next.run(request).await,
        Err(refusal) => refused(kind, refusal),
    };
    let h = response.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // The ticket in `/open?ticket=…` must not go on to another site.
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    // The window's policy (`tauri.conf.json`) without the `ipc:` hosts, which
    // do not exist in a browser, plus `frame-ancestors` (Tauri has no frames).
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    h.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    response
}

/// Pages carry no inline script or style, so `script-src` and `style-src`
/// fall back to `default-src 'self'`.
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; \
    connect-src 'self' https://github.com https://api.github.com https://claude.ai; \
    object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

fn refused(kind: Kind, refusal: Refusal) -> Response {
    let status = match refusal {
        Refusal::Host => StatusCode::MISDIRECTED_REQUEST,
        Refusal::Origin | Refusal::Secret => StatusCode::FORBIDDEN,
    };
    if kind == Kind::Page && refusal == Refusal::Secret {
        return (status, page(refusal.text())).into_response();
    }
    (status, Json(json!(refusal.text()))).into_response()
}

/// A page with nothing but `text`, for a tab that cannot be answered.
fn page(text: &str) -> axum::response::Html<String> {
    axum::response::Html(format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <title>Forager</title></head><body><main><h1>Forager</h1><p>{text}</p></main></body></html>"
    ))
}

#[derive(Deserialize)]
struct Ticket {
    ticket: String,
}

async fn open(State(app): State<Arc<App>>, Query(Ticket { ticket }): Query<Ticket>) -> Response {
    let Some(next) = app.tickets.redeem(&ticket) else {
        let text = "This address has been used, or is too old. \
                    Start Forager again from the app menu to open it.";
        return (StatusCode::FORBIDDEN, page(text)).into_response();
    };
    let cookie = format!(
        "{}={}; HttpOnly; SameSite=Strict; Path=/",
        guard::COOKIE,
        app.secret
    );
    Response::builder()
        .status(StatusCode::SEE_OTHER)
        .header(header::LOCATION, next)
        .header(header::SET_COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

#[derive(Deserialize, Default)]
struct LaunchAsk {
    next: Option<String>,
}

async fn launch_ticket(State(app): State<Arc<App>>, ask: Option<Json<LaunchAsk>>) -> Response {
    let next = ask
        .and_then(|Json(ask)| ask.next)
        .unwrap_or_else(|| "/".into());
    if !is_own_page(&next) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!("Not a page of Forager.")),
        )
            .into_response();
    }
    Json(json!({ "address": app.tab_address(&next) })).into_response()
}

/// Whether `next` is a page of this server, never another site: a path from
/// the root, without `//` (another host) or `\`.
pub fn is_own_page(next: &str) -> bool {
    next.starts_with('/') && !next.starts_with("//") && !next.contains('\\') && !next.contains("..")
}

async fn invoke(
    State(app): State<Arc<App>>,
    Path(command): Path<String>,
    args: Option<Json<Value>>,
) -> Response {
    let args = args.map(|Json(args)| args).unwrap_or(Value::Null);
    let to_tabs = app.clone();
    let channel: ChannelSend = Arc::new(move |id: &str, message: Value| {
        to_tabs.publish("forager://channel", json!({ "id": id, "message": message }));
    });
    match commands::run(&command, args, channel).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => (StatusCode::UNPROCESSABLE_ENTITY, Json(json!(error))).into_response(),
    }
}

async fn events(State(app): State<Arc<App>>) -> impl IntoResponse {
    let receiver = app.events.subscribe();
    let first = app
        .last_state
        .lock()
        .unwrap()
        .clone()
        .map(|state| ("forager://state".to_string(), state));
    let mut ended = app.ended.subscribe();
    let end = async move {
        let _ = ended.wait_for(|ended| *ended).await;
    };
    axum::response::Sse::new(event_stream(first, receiver).take_until(end))
        .keep_alive(KeepAlive::default())
}

fn event_stream(
    first: Option<TabEvent>,
    receiver: broadcast::Receiver<TabEvent>,
) -> impl Stream<Item = Result<Sse, Infallible>> {
    let later = stream::unfold(receiver, |mut receiver| async move {
        loop {
            match receiver.recv().await {
                Ok(event) => return Some((event, receiver)),
                // A tab that fell behind misses only states that are old.
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    stream::iter(first)
        .chain(later)
        .map(|(name, payload)| Ok(Sse::default().event(name).data(payload.to_string())))
}

/// A file of the built frontend; `/` is `index.html`.
async fn file(State(app): State<Arc<App>>, request: Request) -> Response {
    let path = request.uri().path();
    let Some(relative) = file_path(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let full = app.ui.join(&relative);
    // A link in the directory must not lead out of it.
    let inside = match (full.canonicalize(), app.ui.canonicalize()) {
        (Ok(full), Ok(root)) => full.starts_with(root),
        _ => false,
    };
    if !inside {
        return StatusCode::NOT_FOUND.into_response();
    }
    match tokio::fs::read(&full).await {
        Ok(bytes) => {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(content_type(&relative)),
            );
            (headers, bytes).into_response()
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The file under the frontend's directory that `path` names, or None when
/// it names none that may be served.
pub fn file_path(path: &str) -> Option<String> {
    let relative = path.strip_prefix('/')?;
    let relative = if relative.is_empty() {
        "index.html"
    } else {
        relative
    };
    let ok = relative.split('/').all(|part| {
        !part.is_empty() && !part.starts_with('.') && !part.contains('\\') && !part.contains('%')
    });
    ok.then(|| relative.to_string())
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("json") => "application/json",
        Some("map") => "application/json",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
