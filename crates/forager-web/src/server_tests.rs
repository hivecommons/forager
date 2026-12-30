use super::*;
use axum::body::to_bytes;
use axum::http::Request as HttpRequest;
use tower::ServiceExt;

const PORT: u16 = 47001;
const HOST: &str = "127.0.0.1:47001";
const ORIGIN: &str = "http://127.0.0.1:47001";

struct Fixture {
    app: Arc<App>,
    _ui: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let ui = tempfile::tempdir().unwrap();
    std::fs::write(ui.path().join("index.html"), "<!DOCTYPE html><p>Status</p>").unwrap();
    std::fs::write(ui.path().join("main.js"), "export {};").unwrap();
    std::fs::create_dir(ui.path().join("help")).unwrap();
    std::fs::write(ui.path().join("help/troubleshooting.html"), "<p>Help</p>").unwrap();
    std::fs::write(ui.path().join(".hidden"), "no").unwrap();
    let app = App::new(PORT, crate::secret::random_hex(), ui.path().to_path_buf());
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
    assert!(
        cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"),
        "{cookie}"
    );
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
    for _ in 0..3 {
        assert!(stream.next().await.is_some());
    }
    assert_eq!(*f.app.last_state.lock().unwrap(), None);
}
