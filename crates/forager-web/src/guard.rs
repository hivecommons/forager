//! Which requests Forager's web server answers.
//!
//! Any website a person visits can make their browser send requests to their
//! own computer, and other programs and other users can be on it too. So a
//! request is answered only when all of these hold:
//!
//! - it names this server by the address it listens on, `127.0.0.1:<port>`
//!   for Forager's own pages and `127.0.0.2:<port>` for the tabs that show
//!   one relay's session, and no other host name, even one that points at
//!   this computer (DNS rebinding);
//! - it does not come from another website: a browser's `Origin` is the
//!   server's own, and its `Sec-Fetch-Site` is `same-origin` (or `none`, for a
//!   page the person opened themselves). `/open?ticket=…` alone also takes a
//!   `cross-site` navigation, because Forager opens a session tab from the
//!   pages' origin on the session origin, another site to a browser; the
//!   one-time ticket is the protection there;
//! - it carries the credential of the origin it names, in the cookie the
//!   browser got with a one-time ticket (`crate::secret`): the secret of the
//!   Forager that runs now for the pages, or the token of one open session
//!   for a session tab. A session token must match the session ID in the
//!   request path, and the browser's session cookie is scoped to
//!   `/session/<id>/`. A secret of an earlier start is refused like none.
//!
//! A call of a command (a `POST`) must also carry [`REQUEST_HEADER`], which no other
//! website can add without the browser first asking this server, which never
//! agrees. The peer's user is checked before any of this, when the connection
//! is accepted (`crate::peer`).
//!
//! The session tabs are on `127.0.0.2`, an origin of their own, because what
//! a session shows is written by an AI at work on other people's
//! repositories. A tab there can only watch or control the session
//! identified by its path and authorized by its cookie (`crate::session`).
//! The two origins cannot read each other's cookies, and the pages refuse
//! requests from the session origin.

use crate::secret::same;
use std::net::Ipv4Addr;

/// The header every call of a command carries.
pub const REQUEST_HEADER: &str = "x-forager-request";

/// The cookie that holds the secret in the browser.
pub const COOKIE: &str = "forager";

/// The cookie that holds a session tab's token. It is scoped to the
/// session's `/session/<id>/` path, and the token must match the session that
/// path names.
pub const SESSION_COOKIE: &str = "forager-session";

/// The header the program itself uses to reach a Forager that already runs.
pub const SECRET_HEADER: &str = "x-forager-secret";

/// The address Forager's own pages are served on.
pub const PAGES_ADDRESS: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 1);

/// The address the session tabs are served on: an origin of their own.
pub const SESSIONS_ADDRESS: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);

/// What kind of request it is, by its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `/open?ticket=…`: the browser comes with a one-time ticket for the
    /// cookie. It has no cookie yet.
    Open,
    /// `/launch/…`: another start of the program, which read the secret from
    /// the file only this user can read. Never a browser.
    Launch,
    /// `/api/…`: a page calls a command or listens for events.
    Api,
    /// A page, a script or a style.
    Page,
}

impl Kind {
    pub fn of(path: &str) -> Self {
        if path == "/open" {
            Kind::Open
        } else if path.starts_with("/launch/") {
            Kind::Launch
        } else if path == "/api" || path.starts_with("/api/") {
            Kind::Api
        } else {
            Kind::Page
        }
    }
}

/// Which of the server's two origins a request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Forager's own pages, on `127.0.0.1`.
    Pages,
    /// A tab that shows one relay's session, on `127.0.0.2`.
    Session,
}

impl Side {
    /// The host header of this side's origin: its address and port.
    pub fn host(self, pages_port: u16, session_port: u16) -> String {
        match self {
            Side::Pages => format!("{PAGES_ADDRESS}:{pages_port}"),
            Side::Session => format!("{SESSIONS_ADDRESS}:{session_port}"),
        }
    }

    /// The cookie that carries this side's credential.
    pub fn cookie(self) -> &'static str {
        match self {
            Side::Pages => COOKIE,
            Side::Session => SESSION_COOKIE,
        }
    }
}

/// Which side the host `host` names, when it is one of this server's two.
pub fn side(host: Option<&str>, pages_port: u16, session_port: u16) -> Option<Side> {
    let pages = Side::Pages.host(pages_port, session_port);
    let sessions = Side::Session.host(pages_port, session_port);
    match host {
        Some(host) if host == pages => Some(Side::Pages),
        Some(host) if host == sessions => Some(Side::Session),
        _ => None,
    }
}

/// The parts of a request that decide whether it is answered.
#[derive(Clone, Copy, Debug, Default)]
pub struct Request<'a> {
    pub method_is_get: bool,
    pub host: Option<&'a str>,
    pub origin: Option<&'a str>,
    pub sec_fetch_site: Option<&'a str>,
    pub cookie: Option<&'a str>,
    pub secret_header: Option<&'a str>,
    pub request_header: bool,
}

/// Why a request was refused. Only these words reach the one who asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Another host name than this server's address.
    Host,
    /// Another website, or a page that is not Forager's.
    Origin,
    /// No credential, or one of a Forager that no longer runs.
    Secret,
}

impl Refusal {
    pub fn text(self) -> &'static str {
        match self {
            Refusal::Host => "This address is not Forager's.",
            Refusal::Origin => "Forager answers its own pages only.",
            Refusal::Secret => {
                "This tab belongs to a Forager that is no longer running. \
                 Start Forager again from the app menu."
            }
        }
    }
}

/// What the cookie of an answered request holds for its side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Known<'a> {
    /// The secret of the running Forager: what the cookie of the pages'
    /// origin must hold.
    Secret(&'a str),
    /// The token of the open session a session tab's cookie names, when it
    /// names one: what the cookie of the session origin must hold. `None`
    /// when it names no session of this Forager.
    Session(Option<&'a str>),
}

/// Decide whether the request `request` of kind `kind` is answered on side
/// `side` of the server whose pages and sessions listen on `pages_port` and
/// `session_port`, and whose cookie must hold `known`.
pub fn check(
    kind: Kind,
    request: &Request,
    side: Side,
    pages_port: u16,
    session_port: u16,
    known: &Known,
) -> Result<(), Refusal> {
    let own = side.host(pages_port, session_port);
    if request.host != Some(own.as_str()) {
        return Err(Refusal::Host);
    }
    if kind == Kind::Launch {
        // Only the program itself, and only on the origin of the pages: a
        // browser always says where it comes from on a POST, and none can
        // set this header without asking first.
        if side != Side::Pages {
            return Err(Refusal::Host);
        }
        if request.origin.is_some() || request.sec_fetch_site.is_some() {
            return Err(Refusal::Origin);
        }
        let Known::Secret(secret) = *known else {
            return Err(Refusal::Secret);
        };
        return match request.secret_header {
            Some(given) if same(given, secret) => Ok(()),
            _ => Err(Refusal::Secret),
        };
    }
    if request
        .origin
        .is_some_and(|origin| origin != format!("http://{own}"))
    {
        return Err(Refusal::Origin);
    }
    // The address with the one-time ticket is opened by Forager itself,
    // from the origin of the pages to the session origin: a navigation
    // between two origins, which a browser calls `cross-site`. There the
    // ticket is the protection, not this header, so `/open` takes any
    // `Sec-Fetch-Site` — a request from elsewhere fails on its ticket. For
    // a page or a call, the header must say the request is Forager's own.
    let navigation = kind == Kind::Page && request.method_is_get;
    if kind != Kind::Open {
        match request.sec_fetch_site {
            None | Some("same-origin") => {}
            // The person opened the address themselves.
            Some("none") if navigation => {}
            Some(_) => return Err(Refusal::Origin),
        }
    }
    match kind {
        // The ticket is checked where it is redeemed.
        Kind::Open => Ok(()),
        Kind::Launch => unreachable!(),
        Kind::Api | Kind::Page => {
            // The stream of events is read with `EventSource`, which cannot
            // add a header: reading is refused by the checks above.
            if kind == Kind::Api && !request.method_is_get && !request.request_header {
                return Err(Refusal::Origin);
            }
            let given = request.cookie.and_then(|c| cookie_value(c, side.cookie()));
            let right = match known {
                Known::Secret(secret) => given.is_some_and(|g| same(g, secret)),
                Known::Session(Some(token)) => given.is_some_and(|g| same(g, token)),
                Known::Session(None) => false,
            };
            if right {
                Ok(())
            } else {
                Err(Refusal::Secret)
            }
        }
    }
}

/// The value of the `cookie` cookie in a `Cookie` header.
pub fn cookie_value<'a>(header: &'a str, cookie: &str) -> Option<&'a str> {
    header.split(';').find_map(|pair| {
        let (name, value) = pair.trim().split_once('=')?;
        (name == cookie).then_some(value)
    })
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
