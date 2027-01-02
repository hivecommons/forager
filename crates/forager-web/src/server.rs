//! The web server: Forager's pages, the commands they call, and the events
//! that keep every open tab up to date. It answers two origins: Forager's
//! own pages on `127.0.0.1`, and the tabs that show one relay's session on
//! `127.0.0.2` (`crate::session`).
//!
//! - `GET /open?ticket=…` redeems a one-time ticket for the cookie with the
//!   secret, and leads on to the page the ticket names — or, for a ticket
//!   that a session opened, to that session's tab and its own cookie.
//! - `POST /launch/ticket` gives another start of this program a ticket, so
//!   that it opens a tab on this Forager instead of starting a second one.
//! - `POST /api/invoke/<command>` runs a page command (`crate::commands`).
//!   Session tabs call their own commands under `/session/<id>/api/invoke/`
//!   with a cookie scoped to that session path (`crate::session`).
//! - `GET /api/events` is a stream of server-sent events: `forager://state`
//!   with each new state, `forager://disconnected` when the background
//!   service does not answer, `forager://channel` with what a command sends a
//!   page's channel, and `forager://exited` when Forager has quit.
//! - `GET /skin.css` is the skin Forager wears (`forager_core::skin`), which
//!   every page loads after its own colours.
//! - Anything else is a file of the built frontend.
//!
//! Every request passes `crate::guard` first.

use crate::commands;
use crate::guard::{self, Kind, Refusal, Side};
use crate::pages::Pages;
use crate::secret::{Leads, Tickets};
use crate::session;
use axum::{
    Json, Router,
    body::Body,
    extract::{Extension, Path, Query, Request, State},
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
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// One event for every open tab: its name and its payload.
pub type TabEvent = (String, Value);

/// What the server knows and shares between its requests.
pub struct App {
    pub port: u16,
    /// The port of the origin the session tabs are on.
    pub session_port: u16,
    pub secret: String,
    pub tickets: Tickets,
    /// The built frontend.
    pub ui: Pages,
    pub events: broadcast::Sender<TabEvent>,
    /// The last state, for a tab that starts listening now.
    pub last_state: Mutex<Option<Value>>,
    /// The open session tabs (`crate::session`).
    pub sessions: session::Tabs,
    /// The skins of the hives asked so far.
    skins: forager_core::skin::Wearing,
    /// Set when the server ends, which ends every tab's stream of events:
    /// the server waits for its connections to close.
    ended: tokio::sync::watch::Sender<bool>,
}

impl App {
    pub fn new(port: u16, session_port: u16, secret: String, ui: impl Into<Pages>) -> Arc<Self> {
        Arc::new(App {
            port,
            session_port,
            secret,
            tickets: Tickets::default(),
            ui: ui.into(),
            events: broadcast::channel(256).0,
            last_state: Mutex::new(None),
            sessions: session::Tabs::default(),
            skins: Default::default(),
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
        let ticket = self.tickets.issue(Leads::Page(next.to_string()));
        format!(
            "http://{}/open?ticket={ticket}",
            Side::Pages.host(self.port, self.session_port)
        )
    }

    /// The address of a new tab that shows the session of `relay`, on the
    /// origin of the session tabs.
    pub fn session_tab_address(&self, relay: &str) -> String {
        let ticket = self.tickets.issue(Leads::Session(relay.to_string()));
        format!(
            "http://{}/open?ticket={ticket}",
            Side::Session.host(self.port, self.session_port)
        )
    }
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/open", get(open))
        .route("/launch/ticket", post(launch_ticket))
        .route("/api/invoke/{command}", post(invoke))
        .route("/api/events", get(events))
        .route("/session/{id}/api/invoke/{command}", post(session_invoke))
        .route("/session/{id}/skin.css", get(skin))
        .route("/skin.css", get(skin))
        .fallback(get(file))
        .layer(middleware::from_fn_with_state(app.clone(), guard_layer))
        .with_state(app)
}

/// Split a scoped session path into its opaque ID and the path within it.
fn session_path(path: &str) -> Option<(&str, &str)> {
    let path = path.strip_prefix("/session/")?;
    let slash = path.find('/')?;
    Some(path.split_at(slash))
}

/// Refuse every request `crate::guard` refuses, and give every answer the
/// headers that keep it in Forager's own tabs.
async fn guard_layer(State(app): State<Arc<App>>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let scoped = session_path(path);
    let kind = if scoped.is_some_and(|(_, relative)| relative.starts_with("/api/")) {
        Kind::Api
    } else {
        Kind::of(path)
    };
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
    let host = text("host");
    let cookie = text("cookie");
    // Session requests must carry the cookie for the session in the URL.
    let Some(side) = guard::side(host, app.port, app.session_port) else {
        return refused(kind, Refusal::Host);
    };
    let watched = if side == Side::Session {
        scoped.and_then(|(id, _)| {
            let token = guard::cookie_value(cookie?, guard::SESSION_COOKIE)?;
            app.sessions.authorized(id, token)
        })
    } else {
        None
    };
    let known = match side {
        Side::Pages => guard::Known::Secret(&app.secret),
        Side::Session => {
            guard::Known::Session(watched.as_ref().map(|session| session.token.as_str()))
        }
    };
    let parts = guard::Request {
        method_is_get: request.method() == Method::GET,
        host,
        origin: text("origin"),
        sec_fetch_site: text("sec-fetch-site"),
        cookie,
        secret_header: text(guard::SECRET_HEADER),
        request_header: text(guard::REQUEST_HEADER) == Some("1"),
    };
    let mut response = match guard::check(kind, &parts, side, app.port, app.session_port, &known) {
        Ok(()) => {
            request.extensions_mut().insert(side);
            if let Some(watched) = watched {
                request.extensions_mut().insert(watched);
            }
            next.run(request).await
        }
        Err(Refusal::Secret) if side == Side::Session => session_ended(kind),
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
    // Restrict page resources and forbid embedding the page in a frame.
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

const SESSION_ENDED: &str = "This session tab has expired. Start Forager from the app menu, \
    then choose Open session on the relay's card.";

fn session_ended(kind: Kind) -> Response {
    if kind == Kind::Page {
        (StatusCode::FORBIDDEN, page(SESSION_ENDED)).into_response()
    } else {
        (StatusCode::FORBIDDEN, Json(json!(SESSION_ENDED))).into_response()
    }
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

async fn open(
    State(app): State<Arc<App>>,
    Extension(side): Extension<Side>,
    Query(Ticket { ticket }): Query<Ticket>,
) -> Response {
    let used = "This address has been used, or is too old. \
                Start Forager again from the app menu to open it.";
    let Some(leads) = app.tickets.redeem(&ticket) else {
        return if side == Side::Session {
            session_ended(Kind::Page)
        } else {
            (StatusCode::FORBIDDEN, page(used)).into_response()
        };
    };
    // A ticket is redeemed on the origin it was issued for: the pages'
    // secret is not set on the session origin, nor a session's token on the
    // pages'.
    match (leads, side) {
        (Leads::Page(next), Side::Pages) => {
            let cookie = format!(
                "{}={}; HttpOnly; SameSite=Strict; Path=/",
                guard::COOKIE,
                app.secret
            );
            see_other(next, &cookie)
        }
        (Leads::Session(relay), Side::Session) => {
            let watched = app.sessions.watch_for(&relay);
            let scope = format!("/session/{}/", watched.id);
            let cookie = format!(
                "{}={}; HttpOnly; SameSite=Strict; Path={scope}",
                guard::SESSION_COOKIE,
                watched.token
            );
            // A redirect to the session page would be a cross-site request
            // to a browser — it was opened from the origin of the pages —
            // and this origin's cookie is SameSite=Strict. So the ticket
            // buys this small page of Forager's own, on this origin, and
            // the tab itself moves on to the session page: a same-origin
            // navigation that carries the cookie.
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                .header(header::SET_COOKIE, cookie)
                .body(Body::from(leading_page(&format!("{scope}session.html"))))
                .unwrap()
        }
        _ => (StatusCode::FORBIDDEN, page(used)).into_response(),
    }
}

/// The page that moves a tab that has just redeemed a ticket on to `next`:
/// an immediate refresh replaces the ticket's address in the tab's history,
/// so going back and reloading start from `next`. It is not a script, which
/// [`CONTENT_SECURITY_POLICY`] would block. `next` is written as it is, so it
/// must be one of Forager's own addresses.
fn leading_page(next: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"refresh\" content=\"0;url={next}\">\
         <title>Forager</title></head><body></body></html>"
    )
}

/// Answer with a redirect to `next` that sets `cookie`.
fn see_other(next: String, cookie: &str) -> Response {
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
    /// The hive a link names (`crate::link`), which decides the page the
    /// tab opens at, as this Forager's own state knows it.
    hive: Option<String>,
}

async fn launch_ticket(State(app): State<Arc<App>>, ask: Option<Json<LaunchAsk>>) -> Response {
    // A link's hive is this Forager's to answer for: the page is built here,
    // from the address alone and with the address encoded into it, so
    // nothing the caller says names a page — unlike `next`, which is only
    // taken once it is one of Forager's own.
    let LaunchAsk { next, hive } = ask.map(|Json(ask)| ask).unwrap_or_default();
    let next = match next {
        Some(next) if hive.is_none() => {
            if !is_own_page(&next) {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!("Not a page of Forager.")),
                )
                    .into_response();
            }
            next
        }
        _ => crate::link::landing(hive.as_deref(), &known_state(&app)),
    };
    Json(json!({ "address": app.tab_address(&next) })).into_response()
}

/// The service's state as this Forager knows it, for a start that asks for
/// a tab: the last one the watcher heard (`crate::watch`), not a fresh ask
/// of the service. A fresh ask waits for the service's answer, which a
/// relay being stopped holds back, so a start that came while one stops
/// would give up waiting and start a second web server. The watcher's copy
/// is what the open pages show; the state decides only which page a tab
/// opens at, and a service that has not answered yet decides nothing.
fn known_state(app: &App) -> Result<forager_core::state::ForagerState, String> {
    app.last_state
        .lock()
        .unwrap()
        .clone()
        .map(|state| serde_json::from_value(state).map_err(|e| e.to_string()))
        .unwrap_or_else(|| Err("the background service has not answered yet".into()))
}

/// Whether `next` is a page of this server, never another site: a path from
/// the root, without `//` (another host) or `\`.
pub fn is_own_page(next: &str) -> bool {
    next.starts_with('/') && !next.starts_with("//") && !next.contains('\\') && !next.contains("..")
}

/// What a tab may not do: a session tab may only watch and control its own
/// session, and no other tab may do that.
const MAY_NOT: &str = "This tab may not do that.";

async fn invoke(
    State(app): State<Arc<App>>,
    Extension(side): Extension<Side>,
    Path(command): Path<String>,
    args: Option<Json<Value>>,
) -> Response {
    if side != Side::Pages || session::OWN_COMMANDS.contains(&command.as_str()) {
        return refused_command();
    }
    let args = args.map(|Json(args)| args).unwrap_or(Value::Null);
    command_answer(&command, commands::run(&command, args, &app).await)
}

async fn session_invoke(
    watched: Option<Extension<Arc<session::Watched>>>,
    Path((_id, command)): Path<(String, String)>,
    args: Option<Json<Value>>,
) -> Response {
    let Some(Extension(watched)) = watched else {
        return refused_command();
    };
    if !session::OWN_COMMANDS.contains(&command.as_str()) {
        return refused_command();
    }
    let args = args.map(|Json(args)| args).unwrap_or(Value::Null);
    command_answer(&command, session::run(&command, args, &watched).await)
}

fn command_answer(command: &str, result: Result<Value, String>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => {
            log_failed_command(command, &error);
            (StatusCode::UNPROCESSABLE_ENTITY, Json(json!(error))).into_response()
        }
    }
}

/// One line in the shared log for a command that failed. It names the command
/// and the error text only, never the arguments: `set_tool_key` and
/// `set_tool_address` carry literal keys and addresses.
fn log_failed_command(command: &str, error: &str) {
    tracing::warn!(command = %command, error = %error, "command failed");
}

/// The refusal for a command a tab may not call.
fn refused_command() -> Response {
    (StatusCode::FORBIDDEN, Json(json!(MAY_NOT))).into_response()
}

async fn events(State(app): State<Arc<App>>, Extension(side): Extension<Side>) -> Response {
    // A session tab shows one session; the stream of everything that
    // happens in Forager is not for it.
    if side == Side::Session {
        return refused_command();
    }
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
        .into_response()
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

/// The stylesheet of the skin. Forager's own look is the built `skin.css`, which
/// sets nothing. It is that look too when the background service does not answer.
///
/// The skin comes from the last state the service sent (`crate::watch`), so a
/// page is not held up while the service is busy — waiting for `hivectl` to
/// stop a relay, say — and does not answer a new connection (#976). Only
/// before the first state, or after the service went, is the service asked.
async fn skin(State(app): State<Arc<App>>, request: Request) -> Response {
    if request.uri().path() != "/skin.css"
        && request
            .extensions()
            .get::<Arc<session::Watched>>()
            .is_none()
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let last = app.last_state.lock().unwrap().clone();
    let state = match last.and_then(|state| serde_json::from_value(state).ok()) {
        Some(state) => Some(state),
        None => forager_core::service::get_service_state().await.ok(),
    };
    let stylesheet = app.skins.stylesheet(state.as_ref()).await;
    if stylesheet.is_empty() {
        return file(State(app), request).await;
    }
    (
        [(header::CONTENT_TYPE, content_type("skin.css"))],
        stylesheet,
    )
        .into_response()
}

/// A file of the built frontend; `/` is `index.html`.
async fn file(State(app): State<Arc<App>>, request: Request) -> Response {
    let mut path = request.uri().path();
    if request.extensions().get::<Side>() == Some(&Side::Session) {
        let Some((_, relative)) = session_path(path) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let asset = &relative[1..];
        if asset.contains('/')
            || !(asset == "session.html" || asset.ends_with(".js") || asset.ends_with(".css"))
        {
            return StatusCode::NOT_FOUND.into_response();
        }
        path = relative;
    }
    let Some(relative) = file_path(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match app.ui.read(&relative).await {
        Some(bytes) => {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(content_type(&relative)),
            );
            (headers, bytes).into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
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
