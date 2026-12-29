//! Which requests Forager's web server answers.
//!
//! Any website a person visits can make their browser send requests to their
//! own computer, and other programs and other users can be on it too. So a
//! request is answered only when all of these hold:
//!
//! - it names this server by the address it listens on, `127.0.0.1:<port>`,
//!   and no other host name, even one that points at this computer (DNS
//!   rebinding);
//! - it does not come from another website: a browser's `Origin` is this
//!   server's own, and its `Sec-Fetch-Site` is `same-origin` (or `none`, for a
//!   page the person opened themselves);
//! - it carries the secret of the Forager that runs now, in the cookie the
//!   browser got with a one-time ticket (`crate::secret`). A secret of an
//!   earlier start is refused like none.
//!
//! A call of a command (a `POST`) must also carry [`REQUEST_HEADER`], which no other
//! website can add without the browser first asking this server, which never
//! agrees. The peer's user is checked before any of this, when the connection
//! is accepted (`crate::peer`).

use crate::secret::same;

/// The header every call of a command carries.
pub const REQUEST_HEADER: &str = "x-forager-request";

/// The cookie that holds the secret in the browser.
pub const COOKIE: &str = "forager";

/// The header the program itself uses to reach a Forager that already runs.
pub const SECRET_HEADER: &str = "x-forager-secret";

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
    /// No secret, or the secret of a Forager that no longer runs.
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

/// Decide whether the request `request` of kind `kind` is answered by the
/// server on `port` whose secret is `secret`.
pub fn check(kind: Kind, request: &Request, port: u16, secret: &str) -> Result<(), Refusal> {
    let own = format!("127.0.0.1:{port}");
    if request.host != Some(own.as_str()) {
        return Err(Refusal::Host);
    }
    if kind == Kind::Launch {
        // The program, not a browser: a browser always says where it comes
        // from on a POST, and none can set this header without asking first.
        if request.origin.is_some() || request.sec_fetch_site.is_some() {
            return Err(Refusal::Origin);
        }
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
    let navigation = matches!(kind, Kind::Open | Kind::Page) && request.method_is_get;
    match request.sec_fetch_site {
        None | Some("same-origin") => {}
        // The person opened the address themselves, or Forager opened it.
        Some("none") if navigation => {}
        Some(_) => return Err(Refusal::Origin),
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
            match request.cookie.and_then(cookie_value) {
                Some(given) if same(given, secret) => Ok(()),
                _ => Err(Refusal::Secret),
            }
        }
    }
}

/// The value of the [`COOKIE`] cookie in a `Cookie` header.
pub fn cookie_value(header: &str) -> Option<&str> {
    header.split(';').find_map(|pair| {
        let (name, value) = pair.trim().split_once('=')?;
        (name == COOKIE).then_some(value)
    })
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
