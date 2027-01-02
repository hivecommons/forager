use super::*;
use axum::body::to_bytes;
use axum::http::Request as HttpRequest;
use tower::ServiceExt;

const PORT: u16 = 47001;
const SESSION_PORT: u16 = 47002;
const HOST: &str = "127.0.0.1:47001";
const ORIGIN: &str = "http://127.0.0.1:47001";
const SESSION_HOST: &str = "127.0.0.2:47002";
const SESSION_ORIGIN: &str = "http://127.0.0.2:47002";

struct Fixture {
    app: Arc<App>,
    _ui: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let ui = tempfile::tempdir().unwrap();
    std::fs::write(ui.path().join("index.html"), "<!DOCTYPE html><p>Status</p>").unwrap();
    std::fs::write(ui.path().join("main.js"), "export {};").unwrap();
    std::fs::write(ui.path().join("session.html"), "<!DOCTYPE html><p>Session</p>").unwrap();
    std::fs::create_dir(ui.path().join("help")).unwrap();
    std::fs::write(ui.path().join("help/troubleshooting.html"), "<p>Help</p>").unwrap();
    std::fs::write(ui.path().join("skin.css"), "/* own look */").unwrap();
    std::fs::write(ui.path().join(".hidden"), "no").unwrap();
    let app = App::new(
        PORT,
        SESSION_PORT,
        crate::secret::random_hex(),
        ui.path().to_path_buf(),
    );
    Fixture { app, _ui: ui }
}

impl Fixture {
    fn cookie(&self) -> String {
        format!("forager={}", self.app.secret)
    }

    async fn send(&self, request: HttpRequest<Body>) -> (StatusCode, HeaderMap, String) {
        let response = router(self.app.clone()).oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, headers, String::from_utf8_lossy(&body).to_string())
    }

    /// A call of `command` from one of Forager's own pages.
    fn call(&self, command: &str) -> axum::http::request::Builder {
        HttpRequest::post(format!("/api/invoke/{command}"))
            .header("host", HOST)
            .header("origin", ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header("content-type", "application/json")
            .header(guard::REQUEST_HEADER, "1")
            .header("cookie", self.cookie())
    }

    /// A call of `command` from a tab that shows the session of `relay`.
    fn session_call(&self, relay: &str, command: &str) -> axum::http::request::Builder {
        let watched = self.app.sessions.watch_for(relay);
        let token = &watched.token;
        HttpRequest::post(format!("/session/{}/api/invoke/{command}", watched.id))
            .header("host", SESSION_HOST)
            .header("origin", SESSION_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header("content-type", "application/json")
            .header(guard::REQUEST_HEADER, "1")
            .header("cookie", format!("{}={token}", guard::SESSION_COOKIE))
    }

    fn page(&self, path: &str) -> axum::http::request::Builder {
        HttpRequest::get(path)
            .header("host", HOST)
            .header("sec-fetch-site", "same-origin")
            .header("cookie", self.cookie())
    }
}

fn body(args: Value) -> Body {
    Body::from(args.to_string())
}

#[tokio::test]
async fn an_own_call_is_answered() {
    let f = fixture();
    let args = json!({ "tool": "claude" });
    let (status, _, text) = f
        .send(f.call("tool_models").body(body(args)).unwrap())
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.starts_with('['), "{text}");
}

#[tokio::test]
async fn a_call_from_another_website_is_refused_and_runs_nothing() {
    let f = fixture();
    let args = json!({ "page": "troubleshooting" });
    let request = f
        .call("open_help")
        .header("origin", "https://attacker.example")
        .body(body(args))
        .unwrap();
    // Two origins, the first Forager's own: refused, whichever counts.
    let (status, _, text) = f.send(request).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(!text.contains("help/troubleshooting"));

    let cross = HttpRequest::post("/api/invoke/open_help")
        .header("host", HOST)
        .header("origin", "https://attacker.example")
        .header("sec-fetch-site", "cross-site")
        .header(guard::REQUEST_HEADER, "1")
        .header("cookie", f.cookie())
        .body(body(json!({ "page": "troubleshooting" })))
        .unwrap();
    assert_eq!(f.send(cross).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn reading_from_another_website_is_refused() {
    let f = fixture();
    let read = HttpRequest::get("/api/events")
        .header("host", HOST)
        .header("origin", "https://attacker.example")
        .header("sec-fetch-site", "cross-site")
        .header(guard::REQUEST_HEADER, "1")
        .header("cookie", f.cookie())
        .body(Body::empty())
        .unwrap();
    assert_eq!(f.send(read).await.0, StatusCode::FORBIDDEN);
    let page = HttpRequest::get("/index.html")
        .header("host", HOST)
        .header("sec-fetch-site", "cross-site")
        .header("cookie", f.cookie())
        .body(Body::empty())
        .unwrap();
    let (status, _, text) = f.send(page).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!text.contains("Status"));
}

#[tokio::test]
async fn another_host_name_is_refused() {
    let f = fixture();
    let request = HttpRequest::get("/index.html")
        .header("host", "rebound.example:47001")
        .header("cookie", f.cookie())
        .body(Body::empty())
        .unwrap();
    let (status, _, text) = f.send(request).await;
    assert_eq!(status, StatusCode::MISDIRECTED_REQUEST);
    assert!(!text.contains("Status"));
}

#[tokio::test]
async fn a_request_without_the_secret_or_with_an_old_one_is_refused() {
    let f = fixture();
    for cookie in [None, Some(format!("forager={}", "0".repeat(64)))] {
        let mut request = HttpRequest::get("/index.html").header("host", HOST);
        if let Some(cookie) = &cookie {
            request = request.header("cookie", cookie);
        }
        let (status, _, text) = f.send(request.body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(text.contains("no longer running"), "{text}");
        assert!(!text.contains("Status"));
    }
}

#[tokio::test]
async fn a_ticket_gives_the_cookie_once_and_no_page_holds_the_secret() {
    let f = fixture();
    let address = f.app.tab_address("/index.html");
    let path = address
        .strip_prefix(&format!("http://{HOST}"))
        .unwrap()
        .to_string();
    let open = || {
        HttpRequest::get(path.as_str())
            .header("host", HOST)
            .header("sec-fetch-site", "none")
            .body(Body::empty())
            .unwrap()
    };
    let (status, headers, text) = f.send(open()).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/index.html");
    let cookie = headers[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.starts_with(&format!("forager={};", f.app.secret)));
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    assert!(!text.contains(&f.app.secret));
    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    for part in [
        "default-src 'self'",
        "connect-src 'self'",
        "object-src 'none'",
        "base-uri 'none'",
        "form-action 'none'",
        "frame-ancestors 'none'",
    ] {
        assert!(csp.contains(part), "{part} missing from {csp}");
    }
    assert!(!csp.contains("unsafe-") && !csp.contains("ipc:"), "{csp}");

    let (again, headers, _) = f.send(open()).await;
    assert_eq!(again, StatusCode::FORBIDDEN);
    assert!(headers.get(header::SET_COOKIE).is_none());

    let (status, _, text) = f.send(f.page("/").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(text.contains("Status") && !text.contains(&f.app.secret));
}

#[tokio::test]
async fn a_second_start_gets_a_ticket_and_a_page_does_not() {
    let _turn = crate::watch::TEST_TURN.lock().unwrap();
    let f = fixture();
    let ask = |secret: &str| {
        HttpRequest::post("/launch/ticket")
            .header("host", HOST)
            .header(guard::SECRET_HEADER, secret)
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap()
    };
    let (status, _, text) = f.send(ask(&f.app.secret.clone())).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("/open?ticket="));
    assert!(!text.contains(&f.app.secret));
    assert_eq!(f.send(ask("wrong")).await.0, StatusCode::FORBIDDEN);

    let from_a_page = HttpRequest::post("/launch/ticket")
        .header("host", HOST)
        .header("origin", ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("cookie", f.cookie())
        .header(guard::REQUEST_HEADER, "1")
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(f.send(from_a_page).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_link_names_the_page_a_second_starts_tab_opens_at() {
    // The scripted service of another test must not answer here.
    let _turn = crate::watch::TEST_TURN.lock().unwrap();
    let f = fixture();
    // The hive a link named decides the page, and only the address's own
    // page is named: nothing the caller says picks another one.
    let ask = |args: Value| {
        HttpRequest::post("/launch/ticket")
            .header("host", HOST)
            .header(guard::SECRET_HEADER, f.app.secret.clone())
            .header("content-type", "application/json")
            .body(body(args))
            .unwrap()
    };
    let linked = |hive: &str| {
        let page = format!("/choose-hive.html?hive={}", crate::link::encode_query(hive));
        (json!({ "hive": hive }), page)
    };
    // A service that does not answer decides nothing: the Hives page, and
    // Status without a link. (No service runs here, which is that case.)
    for (args, page) in [
        linked("https://hub.example/bees"),
        linked("https://hub.example/bees/../../other/page.html"),
        (json!({}), "/simple-view.html".into()),
    ] {
        let (status, _, text) = f.send(ask(args)).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let address = serde_json::from_str::<Value>(&text).unwrap()["address"]
            .as_str()
            .unwrap()
            .strip_prefix(&format!("http://{HOST}"))
            .unwrap()
            .to_string();
        let open = HttpRequest::get(address.as_str())
            .header("host", HOST)
            .header("sec-fetch-site", "none")
            .body(Body::empty())
            .unwrap();
        let (status, headers, _) = f.send(open).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        assert_eq!(headers[header::LOCATION], page.as_str());
    }
}

/// The pages of a program that has no background service: they load the skin,
/// and it is Forager's own look, the file that was built.
#[tokio::test]
async fn the_skin_is_a_stylesheet_of_forager_and_only_for_its_own_tabs() {
    let _turn = crate::watch::TEST_TURN.lock().unwrap();
    let f = fixture();
    let (status, headers, text) = f.send(f.page("/skin.css").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(headers[header::CONTENT_TYPE], "text/css; charset=utf-8");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(text, "/* own look */");

    let stranger = HttpRequest::get("/skin.css").header("host", HOST).body(Body::empty()).unwrap();
    let (status, _, _) = f.send(stranger).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// A page opened while the service is busy, and answers no new connection,
/// wears the skin of the last state it sent, at once (#976). Here there is no
/// service at all: asking it would give Forager's own look.
#[tokio::test]
async fn the_skin_is_that_of_the_last_state_without_asking_the_service() {
    let _turn = crate::watch::TEST_TURN.lock().unwrap();
    let f = fixture();
    let mut state = serde_json::to_value(
        forager_core::service::state_machine::ServiceStateMachine::initial_state(),
    )
    .unwrap();
    state["skin"] = json!("nord");
    f.app.publish("forager://state", state);
    let (status, _, text) = f.send(f.page("/skin.css").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let nord = forager_core::skin::Skin::built_in("nord").unwrap().stylesheet();
    assert_eq!(text, nord);

    // Once the service has gone, the last state is not worn any more.
    f.app.publish("forager://disconnected", Value::Null);
    let (_, _, text) = f.send(f.page("/skin.css").body(Body::empty()).unwrap()).await;
    assert_eq!(text, "/* own look */");
}

#[tokio::test]
async fn files_outside_the_frontend_are_not_served() {
    let f = fixture();
    for path in [
        "/../Cargo.toml",
        "/%2e%2e/Cargo.toml",
        "/.hidden",
        "/help/../../x",
        "//etc/passwd",
    ] {
        let (status, _, text) = f.send(f.page(path).body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {text}");
    }
    let (status, headers, _) = f
        .send(f.page("/main.js").body(Body::empty()).unwrap())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers[header::CONTENT_TYPE],
        "text/javascript; charset=utf-8"
    );
    let help = f
        .page("/help/troubleshooting.html")
        .body(Body::empty())
        .unwrap();
    assert_eq!(f.send(help).await.0, StatusCode::OK);
}

#[test]
fn a_ticket_leads_to_forager_s_own_pages_only() {
    assert!(is_own_page("/"));
    assert!(is_own_page("/choose-hive.html?hive=x"));
    for next in [
        "https://attacker.example/",
        "//attacker.example/",
        "/\\attacker",
        "x",
        "/../x",
    ] {
        assert!(!is_own_page(next), "{next}");
    }
}

#[tokio::test]
async fn every_tab_hears_the_state_and_the_last_one_first() {
    let f = fixture();
    f.app.publish("forager://state", json!({ "n": 1 }));
    let first = f
        .app
        .last_state
        .lock()
        .unwrap()
        .clone()
        .map(|s| ("forager://state".to_string(), s));
    let mut stream = Box::pin(event_stream(first, f.app.events.subscribe()));
    f.app.publish("forager://state", json!({ "n": 2 }));
    f.app.publish("forager://exited", Value::Null);
    let mut events = Vec::new();
    for _ in 0..3 {
        events.push(stream.next().await.expect("an event").expect("infallible"));
    }
    // Read what a tab reads: the stream as the text it is sent as.
    let sent = axum::response::Sse::new(stream::iter(events.into_iter().map(Ok::<_, Infallible>)))
        .into_response();
    let text = String::from_utf8(to_bytes(sent.into_body(), usize::MAX).await.unwrap().to_vec())
        .unwrap();
    assert_eq!(
        text,
        "event: forager://state\ndata: {\"n\":1}\n\n\
         event: forager://state\ndata: {\"n\":2}\n\n\
         event: forager://exited\ndata: null\n\n"
    );
    assert_eq!(*f.app.last_state.lock().unwrap(), None);
}

#[tokio::test]
async fn a_session_tab_is_opened_on_an_origin_of_its_own() {
    let f = fixture();
    let address = f.app.session_tab_address("Bees");
    let prefix = format!("http://{SESSION_HOST}/open?ticket=");
    assert!(address.starts_with(&prefix));
    assert!(
        address
            .strip_prefix(&prefix)
            .is_some_and(|ticket| ticket.chars().all(|c| c.is_ascii_hexdigit()))
    );
    // Opened by the pages' tab with `window.open`: a navigation from one
    // origin of Forager's to the other, which a browser calls cross-site.
    let open = || {
        HttpRequest::get(address.clone())
            .header("host", SESSION_HOST)
            .header("sec-fetch-site", "cross-site")
            .body(Body::empty())
            .unwrap()
    };
    let (status, headers, text) = f.send(open()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    // The ticket buys a page of Forager's own that moves the tab on to the
    // session page itself: the tab makes that navigation, same-origin and
    // with its cookie, where a redirect would be a cross-site one.
    // It does so without a script, which the policy of every answer blocks.
    let watched = f.app.sessions.watch_for("Bees");
    let scope = format!("/session/{}/", watched.id);
    let path = format!("{scope}session.html");
    assert!(
        text.contains(&format!("content=\"0;url={path}\"")),
        "{text}"
    );
    assert!(!text.contains("<script"), "{text}");
    let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(csp.starts_with("default-src 'self'"), "{csp}");
    let cookie = headers[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.starts_with("forager-session="));
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    assert!(cookie.ends_with(&format!("Path={scope}")));
    assert!(!text.contains("forager-session="));
    assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
    // The address works once, like a page's.
    assert_eq!(f.send(open()).await.0, StatusCode::FORBIDDEN);

    // With that cookie, the tab is served the session page, and only on
    // that origin.
    let token = cookie.split(';').next().unwrap().to_string();
    let page = HttpRequest::get(path)
        .header("host", SESSION_HOST)
        .header("sec-fetch-site", "same-origin")
        .header("cookie", token)
        .body(Body::empty())
        .unwrap();
    let (status, _, text) = f.send(page).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("Session"));
}

#[tokio::test]
async fn a_ticket_is_redeemed_on_the_origin_it_was_issued_for() {
    let f = fixture();
    let page = f.app.tab_address("/index.html");
    let page_path = page
        .strip_prefix(&format!("http://{HOST}"))
        .unwrap()
        .to_string();
    let session = f.app.session_tab_address("Bees");
    let session_path = session
        .strip_prefix(&format!("http://{SESSION_HOST}"))
        .unwrap()
        .to_string();
    let get = |path: &str, host: &str| {
        HttpRequest::get(path.to_string())
            .header("host", host)
            .header("sec-fetch-site", "none")
            .body(Body::empty())
            .unwrap()
    };
    // A page's ticket does not give the session origin the pages' secret.
    assert_eq!(
        f.send(get(&page_path, SESSION_HOST)).await.0,
        StatusCode::FORBIDDEN
    );
    // A session's ticket does not open a tab among the pages.
    assert_eq!(f.send(get(&session_path, HOST)).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_session_tab_may_only_watch_and_control_its_session() {
    let f = fixture();
    // The commands of a session are refused on the origin of the pages,
    // where no page calls them.
    for command in ["session_view", "take_control", "session_keys", "let_go"] {
        let (status, _, text) = f.send(f.call(command).body(body(json!({}))).unwrap()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{command}: {text}");
        assert_eq!(text, "\"This tab may not do that.\"", "{command}");
    }
    // And a session tab may call nothing else, not for reading nor for
    // changing: whatever may come to run in it.
    for command in ["get_state", "quit_forager", "open_help", "pause"] {
        let (status, _, text) = f
            .send(
                f.session_call("Bees", command)
                    .body(body(json!({})))
                    .unwrap(),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{command}: {text}");
        assert_eq!(text, "\"This tab may not do that.\"", "{command}");
    }
    // The stream of everything that happens in Forager is not for it either.
    let watched = f.app.sessions.watch_for("Bees");
    let token = &watched.token;
    let events = HttpRequest::get(format!("/session/{}/api/events", watched.id))
        .header("host", SESSION_HOST)
        .header("origin", SESSION_ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("cookie", format!("{}={token}", guard::SESSION_COOKIE))
        .body(Body::empty())
        .unwrap();
    assert_eq!(f.send(events).await.0, StatusCode::NOT_FOUND);

    // Its own commands are answered: `let_go` needs no running service.
    let (status, _, text) = f
        .send(
            f.session_call("Bees", "let_go")
                .body(body(json!({})))
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(text, "null");
}

#[tokio::test]
async fn a_session_tab_reaches_only_its_own_relay_and_only_from_its_origin() {
    let f = fixture();
    // A script in a session tab cannot reach the pages' origin, even with
    // the pages' own cookie: its origin is another one, for reading as for
    // changing.
    let from_a_session = HttpRequest::post("/api/invoke/quit_forager")
        .header("host", HOST)
        .header("origin", SESSION_ORIGIN)
        .header("sec-fetch-site", "same-site")
        .header("content-type", "application/json")
        .header(guard::REQUEST_HEADER, "1")
        .header("cookie", f.cookie())
        .body(body(json!({ "finishFirst": false, "anyway": false })))
        .unwrap();
    let (status, _, text) = f.send(from_a_session).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    let read = HttpRequest::get("/api/events")
        .header("host", HOST)
        .header("origin", SESSION_ORIGIN)
        .header("sec-fetch-site", "same-site")
        .header("cookie", f.cookie())
        .body(Body::empty())
        .unwrap();
    assert_eq!(f.send(read).await.0, StatusCode::FORBIDDEN);

    // The pages' secret does not stand in for a session's token, and a
    // cookie that names no session of this Forager is refused.
    let session = f.app.sessions.watch_for("Bees");
    for cookie in [
        f.cookie(),
        format!("{}={}", guard::SESSION_COOKIE, "0".repeat(64)),
    ] {
        let page = HttpRequest::get(format!("/session/{}/session.html", session.id))
            .header("host", SESSION_HOST)
            .header("sec-fetch-site", "same-origin")
            .header("cookie", cookie)
            .body(Body::empty())
            .unwrap();
        let (status, _, text) = f.send(page).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(
            text.contains("choose Open session on the relay's card"),
            "{text}"
        );
    }
}

#[tokio::test]
async fn restarting_forager_requires_opening_a_fresh_session_tab() {
    let old = fixture();
    let restarted = fixture();
    let session = old.app.sessions.watch_for("Bees");
    let page = HttpRequest::get(format!("/session/{}/session.html", session.id))
        .header("host", SESSION_HOST)
        .header("sec-fetch-site", "none")
        .header(
            header::COOKIE,
            format!("{}={}", guard::SESSION_COOKIE, session.token),
        )
        .body(Body::empty())
        .unwrap();
    let (status, _, text) = restarted.send(page).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(text.contains("choose Open session on the relay's card"));

    let open = HttpRequest::get(restarted.app.session_tab_address("Bees"))
        .header("host", SESSION_HOST)
        .header("sec-fetch-site", "cross-site")
        .body(Body::empty())
        .unwrap();
    let (status, headers, _) = restarted.send(open).await;
    assert_eq!(status, StatusCode::OK);
    let cookie = headers[header::SET_COOKIE].to_str().unwrap();
    let fresh = restarted.app.sessions.watch_for("Bees");
    let page = HttpRequest::get(format!("/session/{}/session.html", fresh.id))
        .header("host", SESSION_HOST)
        .header("sec-fetch-site", "same-origin")
        .header(header::COOKIE, cookie.split_once(';').unwrap().0)
        .body(Body::empty())
        .unwrap();
    assert_eq!(restarted.send(page).await.0, StatusCode::OK);
}

/// A start that asks for a tab while the service is busy — one ending a
/// relay does not answer its state — is answered anyway, and from the state
/// the watcher heard: a fresh ask of the service was held back until a
/// second start stopped waiting and started a second web server (#977).
#[tokio::test]
async fn a_tab_is_answered_while_the_service_is_busy() {
    let _turn = crate::watch::TEST_TURN.lock().unwrap();
    let f = fixture();
    // A scripted service that takes the Hello and never answers, as one
    // does that is busy ending a relay: the connection stays open.
    let runtime = tempfile::tempdir().unwrap();
    let dir = runtime.path().join("forager");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("token"), "a scripted service's token").unwrap();
    let listener = tokio::net::UnixListener::bind(dir.join("socket")).unwrap();
    tokio::spawn(async move {
        use tokio::io::AsyncBufReadExt;
        let (stream, _) = listener.accept().await.unwrap();
        let (rd, _wr) = stream.into_split();
        let mut lines = tokio::io::BufReader::new(rd).lines();
        let _hello = lines.next_line().await.unwrap().unwrap();
        std::future::pending::<()>().await;
    });
    let _runtime_dir = crate::test_env::EnvVar::set("XDG_RUNTIME_DIR", runtime.path());

    // What the watcher heard before the service got busy: a contributor
    // who has not agreed to the consent statement yet.
    let state = forager_core::service::state_machine::ServiceStateMachine::initial_state();
    f.app.publish("forager://state", json!(state));

    let ask = HttpRequest::post("/launch/ticket")
        .header("host", HOST)
        .header(guard::SECRET_HEADER, f.app.secret.clone())
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    // Two seconds: less than the five the service's answer was waited for.
    let (status, _, text) =
        tokio::time::timeout(std::time::Duration::from_secs(2), f.send(ask))
            .await
            .expect("the busy service held the tab back");
    assert_eq!(status, StatusCode::OK, "{text}");
    let address = serde_json::from_str::<Value>(&text).unwrap()["address"]
        .as_str()
        .unwrap()
        .to_string();
    let ticket = address
        .strip_prefix(&format!("http://{HOST}/open?ticket="))
        .unwrap();
    // The page is the one the state the watcher heard picks.
    assert_eq!(
        f.app.tickets.redeem(ticket),
        Some(crate::secret::Leads::Page("/first-run.html".into()))
    );
}
