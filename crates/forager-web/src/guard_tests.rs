use super::*;

const PORT: u16 = 47001;
const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const HOST: &str = "127.0.0.1:47001";
const ORIGIN: &str = "http://127.0.0.1:47001";
const COOKIE_HEADER: &str =
    "other=1; forager=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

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

#[test]
fn own_pages_and_calls_are_answered() {
    assert_eq!(check(Kind::Api, &own_call(), PORT, SECRET), Ok(()));
    assert_eq!(check(Kind::Page, &own_page(), PORT, SECRET), Ok(()));
    // An address the person typed, or that Forager opened.
    let typed = Request {
        sec_fetch_site: Some("none"),
        ..own_page()
    };
    assert_eq!(check(Kind::Page, &typed, PORT, SECRET), Ok(()));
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
    ] {
        let call = Request { host, ..own_call() };
        assert_eq!(
            check(Kind::Api, &call, PORT, SECRET),
            Err(Refusal::Host),
            "{host:?}"
        );
        let page = Request { host, ..own_page() };
        assert_eq!(
            check(Kind::Page, &page, PORT, SECRET),
            Err(Refusal::Host),
            "{host:?}"
        );
        let open = Request {
            host,
            cookie: None,
            ..own_page()
        };
        assert_eq!(
            check(Kind::Open, &open, PORT, SECRET),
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
        "null",
    ] {
        let call = Request {
            origin: Some(origin),
            ..own_call()
        };
        assert_eq!(
            check(Kind::Api, &call, PORT, SECRET),
            Err(Refusal::Origin),
            "{origin}"
        );
        let read = Request {
            origin: Some(origin),
            method_is_get: true,
            ..own_call()
        };
        assert_eq!(
            check(Kind::Api, &read, PORT, SECRET),
            Err(Refusal::Origin),
            "{origin}"
        );
    }
    for site in ["cross-site", "same-site"] {
        let call = Request {
            sec_fetch_site: Some(site),
            ..own_call()
        };
        assert_eq!(
            check(Kind::Api, &call, PORT, SECRET),
            Err(Refusal::Origin),
            "{site}"
        );
        // A link or a frame on another website that leads to a page.
        let page = Request {
            sec_fetch_site: Some(site),
            ..own_page()
        };
        assert_eq!(
            check(Kind::Page, &page, PORT, SECRET),
            Err(Refusal::Origin),
            "{site}"
        );
        let open = Request {
            sec_fetch_site: Some(site),
            cookie: None,
            ..own_page()
        };
        assert_eq!(
            check(Kind::Open, &open, PORT, SECRET),
            Err(Refusal::Origin),
            "{site}"
        );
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
    assert_eq!(check(Kind::Api, &call, PORT, SECRET), Err(Refusal::Origin));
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
            check(Kind::Api, &call, PORT, SECRET),
            Err(Refusal::Secret),
            "{cookie:?}"
        );
        let page = Request {
            cookie,
            ..own_page()
        };
        assert_eq!(
            check(Kind::Page, &page, PORT, SECRET),
            Err(Refusal::Secret),
            "{cookie:?}"
        );
    }
}

#[test]
fn the_secret_of_an_earlier_start_is_refused() {
    let old = format!("forager={}", "f".repeat(64));
    let call = Request {
        cookie: Some(&old),
        ..own_call()
    };
    assert_eq!(check(Kind::Api, &call, PORT, SECRET), Err(Refusal::Secret));
}

#[test]
fn the_secret_in_a_header_does_not_stand_in_for_the_cookie() {
    let call = Request {
        cookie: None,
        secret_header: Some(SECRET),
        ..own_call()
    };
    assert_eq!(check(Kind::Api, &call, PORT, SECRET), Err(Refusal::Secret));
}

#[test]
fn a_second_start_reaches_the_first_with_the_secret_only() {
    let launch = Request {
        method_is_get: false,
        host: Some(HOST),
        secret_header: Some(SECRET),
        ..Request::default()
    };
    assert_eq!(check(Kind::Launch, &launch, PORT, SECRET), Ok(()));
    let without = Request {
        secret_header: None,
        ..launch
    };
    assert_eq!(
        check(Kind::Launch, &without, PORT, SECRET),
        Err(Refusal::Secret)
    );
    let wrong = Request {
        secret_header: Some("0"),
        ..launch
    };
    assert_eq!(
        check(Kind::Launch, &wrong, PORT, SECRET),
        Err(Refusal::Secret)
    );
    // A page, even Forager's own with the cookie, cannot ask for a ticket.
    let page = Request {
        cookie: Some(COOKIE_HEADER),
        origin: Some(ORIGIN),
        ..launch
    };
    assert_eq!(
        check(Kind::Launch, &page, PORT, SECRET),
        Err(Refusal::Origin)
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
    assert_eq!(cookie_value("a=1; forager=xyz; b=2"), Some("xyz"));
    assert_eq!(cookie_value("forager=xyz"), Some("xyz"));
    assert_eq!(cookie_value("xforager=xyz"), None);
}
