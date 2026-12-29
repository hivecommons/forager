use super::*;

const PORT: u16 = 47001;
const SESSION_PORT: u16 = 47002;
const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const TOKEN: &str = "fedcba0987654321fedcba0987654321fedcba0987654321fedcba0987654321";
const HOST: &str = "127.0.0.1:47001";
const ORIGIN: &str = "http://127.0.0.1:47001";
const SESSION_HOST: &str = "127.0.0.2:47002";
const SESSION_ORIGIN: &str = "http://127.0.0.2:47002";
const COOKIE_HEADER: &str =
    "other=1; forager=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SESSION_COOKIE_HEADER: &str = "other=1; forager-session=fedcba0987654321fedcba0987654321fedcba0987654321fedcba0987654321";

/// A call of a command from one of Forager's own pages.
fn own_call() -> Request<'static> {
    Request {
        method_is_get: false,
        host: Some(HOST),
        origin: Some(ORIGIN),
        sec_fetch_site: Some("same-origin"),
        cookie: Some(COOKIE_HEADER),
        secret_header: None,
        request_header: true,
    }
}

fn own_page() -> Request<'static> {
    Request {
        method_is_get: true,
        origin: None,
        request_header: false,
        ..own_call()
    }
}

/// A call of a session command from a session tab.
fn session_call() -> Request<'static> {
    Request {
        method_is_get: false,
        host: Some(SESSION_HOST),
        origin: Some(SESSION_ORIGIN),
        sec_fetch_site: Some("same-origin"),
        cookie: Some(SESSION_COOKIE_HEADER),
        secret_header: None,
        request_header: true,
    }
}

fn session_page() -> Request<'static> {
    Request {
        method_is_get: true,
        origin: None,
        request_header: false,
        ..session_call()
    }
}

fn pages(kind: Kind, request: &Request) -> Result<(), Refusal> {
    check(kind, request, Side::Pages, PORT, SESSION_PORT, &Known::Secret(SECRET))
}

fn sessions(kind: Kind, request: &Request, token: Option<&str>) -> Result<(), Refusal> {
    check(
        kind,
        request,
        Side::Session,
        PORT,
        SESSION_PORT,
        &Known::Session(token),
    )
}

#[test]
fn own_pages_and_calls_are_answered() {
    assert_eq!(pages(Kind::Api, &own_call()), Ok(()));
    assert_eq!(pages(Kind::Page, &own_page()), Ok(()));
    // An address the person typed, or that Forager opened.
    let typed = Request {
        sec_fetch_site: Some("none"),
        ..own_page()
    };
    assert_eq!(pages(Kind::Page, &typed), Ok(()));
}

#[test]
fn a_session_tab_s_page_and_calls_are_answered_with_its_token() {
    assert_eq!(sessions(Kind::Api, &session_call(), Some(TOKEN)), Ok(()));
    assert_eq!(sessions(Kind::Page, &session_page(), Some(TOKEN)), Ok(()));
    let typed = Request {
        sec_fetch_site: Some("none"),
        ..session_page()
    };
    assert_eq!(sessions(Kind::Page, &typed, Some(TOKEN)), Ok(()));
    // A token that names no open session, or none at all, is refused.
    assert_eq!(
        sessions(Kind::Api, &session_call(), None),
        Err(Refusal::Secret)
    );
    assert_eq!(
        sessions(Kind::Api, &session_call(), Some("0".repeat(64).as_str())),
        Err(Refusal::Secret)
    );
    // The secret of the pages does not stand in for a session's token.
    let with_secret = Request {
        cookie: Some(COOKIE_HEADER),
        ..session_call()
    };
    assert_eq!(
        sessions(Kind::Api, &with_secret, Some(TOKEN)),
        Err(Refusal::Secret)
    );
    // And a session's token is not the secret of the pages.
    let with_token = Request {
        cookie: Some(SESSION_COOKIE_HEADER),
        ..own_call()
    };
    assert_eq!(pages(Kind::Api, &with_token), Err(Refusal::Secret));
}

#[test]
fn another_host_name_is_refused_even_one_for_this_computer() {
    for host in [
        None,
        Some("localhost:47001"),
        Some("attacker.example:47001"),
        Some("127.0.0.1"),
        Some("127.0.0.1:47002"),
        Some("[::1]:47001"),
        Some("127.0.0.1:47001.attacker.example"),
        // The other origin's host, on the wrong port.
        Some("127.0.0.2:47001"),
    ] {
        let call = Request { host, ..own_call() };
        assert_eq!(pages(Kind::Api, &call), Err(Refusal::Host), "{host:?}");
        let page = Request { host, ..own_page() };
        assert_eq!(pages(Kind::Page, &page), Err(Refusal::Host), "{host:?}");
        let open = Request {
            host,
            cookie: None,
            ..own_page()
        };
        assert_eq!(pages(Kind::Open, &open), Err(Refusal::Host), "{host:?}");
    }
    // A session tab's host, but on the pages' port.
    for host in [Some("127.0.0.1:47002"), Some("127.0.0.1:47001")] {
        let call = Request {
            host,
            ..session_call()
        };
        assert_eq!(
            sessions(Kind::Api, &call, Some(TOKEN)),
            Err(Refusal::Host),
            "{host:?}"
        );
    }
}

#[test]
fn another_website_is_refused_for_reading_and_for_changing() {
    for origin in [
        "https://attacker.example",
        "http://localhost:47001",
        "http://127.0.0.1:47002",
        // The session origin asking the pages: another origin.
        "http://127.0.0.2:47002",
        "null",
    ] {
        let call = Request {
            origin: Some(origin),
            ..own_call()
        };
        assert_eq!(pages(Kind::Api, &call), Err(Refusal::Origin), "{origin}");
        let read = Request {
            origin: Some(origin),
            method_is_get: true,
            ..own_call()
        };
        assert_eq!(pages(Kind::Api, &read), Err(Refusal::Origin), "{origin}");
    }
    // And the pages' origin asking a session tab: refused there too.
    for origin in ["http://127.0.0.1:47001", "https://attacker.example"] {
        let call = Request {
            origin: Some(origin),
            ..session_call()
        };
        assert_eq!(
            sessions(Kind::Api, &call, Some(TOKEN)),
            Err(Refusal::Origin),
            "{origin}"
        );
    }
    for site in ["cross-site", "same-site"] {
        let call = Request {
            sec_fetch_site: Some(site),
            ..own_call()
        };
        assert_eq!(pages(Kind::Api, &call), Err(Refusal::Origin), "{site}");
        // A link or a frame on another website that leads to a page.
        let page = Request {
            sec_fetch_site: Some(site),
            ..own_page()
        };
        assert_eq!(pages(Kind::Page, &page), Err(Refusal::Origin), "{site}");
        // `/open` takes the navigation from the pages' origin to the session
        // origin, which a browser calls cross-site: the one-time ticket is
        // the protection there, and a request from elsewhere fails on its
        // ticket.
        let open = Request {
            sec_fetch_site: Some(site),
            cookie: None,
            ..own_page()
        };
        assert_eq!(pages(Kind::Open, &open), Ok(()), "{site}");
        let session_open = Request {
            host: Some(SESSION_HOST),
            ..open
        };
        assert_eq!(sessions(Kind::Open, &session_open, None), Ok(()), "{site}");
    }
}

#[test]
fn a_call_without_forager_s_header_is_refused() {
    // A plain form or `fetch` of another website can send none: adding it
    // makes the browser ask first, and this server never agrees.
    let call = Request {
        request_header: false,
        ..own_call()
    };
    assert_eq!(pages(Kind::Api, &call), Err(Refusal::Origin));
}

#[test]
fn a_call_or_page_without_the_secret_is_refused() {
    for cookie in [
        None,
        Some(""),
        Some("other=1"),
        Some("forager="),
        Some("xforager=x"),
    ] {
        let call = Request {
            cookie,
            ..own_call()
        };
        assert_eq!(
            pages(Kind::Api, &call),
            Err(Refusal::Secret),
            "{cookie:?}"
        );
        let page = Request {
            cookie,
            ..own_page()
        };
        assert_eq!(
            pages(Kind::Page, &page),
            Err(Refusal::Secret),
            "{cookie:?}"
        );
    }
}

#[test]
fn the_secret_of_an_earlier_start_is_refused() {
    let old = format!("forager={}", "f".repeat(64));
    let call = Request {
        cookie: Some(old.as_str()),
        ..own_call()
    };
    assert_eq!(pages(Kind::Api, &call), Err(Refusal::Secret));
}

#[test]
fn the_secret_in_a_header_does_not_stand_in_for_the_cookie() {
    let call = Request {
        cookie: None,
        secret_header: Some(SECRET),
        ..own_call()
    };
    assert_eq!(pages(Kind::Api, &call), Err(Refusal::Secret));
}

#[test]
fn a_second_start_reaches_the_first_with_the_secret_only() {
    let launch = Request {
        method_is_get: false,
        host: Some(HOST),
        secret_header: Some(SECRET),
        ..Request::default()
    };
    assert_eq!(pages(Kind::Launch, &launch), Ok(()));
    let without = Request {
        secret_header: None,
        ..launch
    };
    assert_eq!(pages(Kind::Launch, &without), Err(Refusal::Secret));
    let wrong = Request {
        secret_header: Some("0"),
        ..launch
    };
    assert_eq!(pages(Kind::Launch, &wrong), Err(Refusal::Secret));
    // A page, even Forager's own with the cookie, cannot ask for a ticket.
    let page = Request {
        cookie: Some(COOKIE_HEADER),
        origin: Some(ORIGIN),
        ..launch
    };
    assert_eq!(pages(Kind::Launch, &page), Err(Refusal::Origin));
    // Nor can a session tab's origin, with the secret itself.
    let from_sessions = Request {
        host: Some(SESSION_HOST),
        secret_header: Some(SECRET),
        ..Request::default()
    };
    assert_eq!(
        sessions(Kind::Launch, &from_sessions, None),
        Err(Refusal::Host)
    );
}

#[test]
fn kinds_follow_the_path() {
    assert_eq!(Kind::of("/open"), Kind::Open);
    assert_eq!(Kind::of("/opener"), Kind::Page);
    assert_eq!(Kind::of("/launch/ticket"), Kind::Launch);
    assert_eq!(Kind::of("/api/invoke/get_state"), Kind::Api);
    assert_eq!(Kind::of("/api"), Kind::Api);
    assert_eq!(Kind::of("/apix"), Kind::Page);
    assert_eq!(Kind::of("/index.html"), Kind::Page);
}

#[test]
fn the_cookie_is_found_among_others() {
    assert_eq!(cookie_value("a=1; forager=xyz; b=2", COOKIE), Some("xyz"));
    assert_eq!(cookie_value("forager=xyz", COOKIE), Some("xyz"));
    assert_eq!(cookie_value("xforager=xyz", COOKIE), None);
    assert_eq!(
        cookie_value("forager=x; forager-session=tok", SESSION_COOKIE),
        Some("tok")
    );
    assert_eq!(cookie_value("forager-session=tok", COOKIE), None);
}

#[test]
fn each_side_is_named_by_its_own_host() {
    assert_eq!(side(Some(HOST), PORT, SESSION_PORT), Some(Side::Pages));
    assert_eq!(
        side(Some(SESSION_HOST), PORT, SESSION_PORT),
        Some(Side::Session)
    );
    for host in [
        None,
        Some("localhost:47001"),
        Some("127.0.0.1:47002"),
        Some("127.0.0.2:47001"),
        Some("attacker.example:47001"),
    ] {
        assert_eq!(side(host, PORT, SESSION_PORT), None, "{host:?}");
    }
    assert_eq!(Side::Pages.cookie(), COOKIE);
    assert_eq!(Side::Session.cookie(), SESSION_COOKIE);
}
