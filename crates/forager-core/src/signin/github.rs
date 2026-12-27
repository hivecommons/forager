//! GitHub device authorization. Only the user code is exposed to the window.

use reqwest::{redirect::Policy, Client};
use serde::{de::DeserializeOwned, Deserialize};
use std::time::Duration;
use tokio::time::{sleep, timeout_at, Instant};

/// The two OAuth endpoints of the device flow. Production always uses
/// [`Endpoints::GITHUB`]; tests point them at a local server.
struct Endpoints<'a> {
    device_code: &'a str,
    access_token: &'a str,
}

impl Endpoints<'static> {
    const GITHUB: Self = Self {
        device_code: "https://github.com/login/device/code",
        access_token: "https://github.com/login/oauth/access_token",
    };
}

pub const VERIFICATION_URL: &str = "https://github.com/login/device";
const SCOPES: &str = "repo read:org workflow";
const GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const RESPONSE_ERROR: &str = "GitHub did not return a valid sign-in response.";
const UNREACHABLE: &str = "Could not reach GitHub for sign-in.";
const EXPIRED: &str = "The GitHub sign-in code expired. Start sign-in again.";

#[derive(Deserialize)]
struct DeviceAuthorization {
    device_code: String,
    user_code: String,
    expires_in: u64,
    interval: u64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    error: Option<String>,
}

pub async fn authorize(
    client_id: &str,
    show_code: impl FnOnce(&str) -> Result<(), &'static str>,
) -> Result<String, &'static str> {
    authorize_at(&Endpoints::GITHUB, client_id, show_code).await
}

async fn authorize_at(
    endpoints: &Endpoints<'_>,
    client_id: &str,
    show_code: impl FnOnce(&str) -> Result<(), &'static str>,
) -> Result<String, &'static str> {
    device_flow(endpoints, client_id, show_code)
        .await
        .inspect_err(|e| super::log_failure("GitHub", e))
}

async fn device_flow(
    endpoints: &Endpoints<'_>,
    client_id: &str,
    show_code: impl FnOnce(&str) -> Result<(), &'static str>,
) -> Result<String, &'static str> {
    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "Could not initialize GitHub sign-in.")?;

    let started = Instant::now();
    let authorization: DeviceAuthorization = post(
        &client,
        endpoints.device_code,
        &[("client_id", client_id), ("scope", SCOPES)],
    )
    .await?;

    if authorization.device_code.is_empty()
        || authorization.user_code.is_empty()
        || authorization.user_code.len() > 16
        || !authorization
            .user_code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        || authorization.interval == 0
        || authorization.expires_in == 0
        || authorization.expires_in > 3600
        || authorization.interval > authorization.expires_in
    {
        return Err(RESPONSE_ERROR);
    }

    show_code(&authorization.user_code)?;
    timeout_at(
        started + Duration::from_secs(authorization.expires_in),
        poll_token(&client, endpoints.access_token, client_id, authorization),
    )
    .await
    .map_err(|_| EXPIRED)?
}

async fn poll_token(
    client: &Client,
    endpoint: &str,
    client_id: &str,
    authorization: DeviceAuthorization,
) -> Result<String, &'static str> {
    let mut interval = Duration::from_secs(authorization.interval);
    let params = [
        ("client_id", client_id),
        ("device_code", authorization.device_code.as_str()),
        ("grant_type", GRANT),
    ];
    loop {
        sleep(interval).await;
        let reply: TokenResponse = match post(client, endpoint, &params).await {
            Ok(reply) => reply,
            // A poll that could not reach GitHub is made again, five seconds
            // slower (RFC 8628, section 3.5). The code's expiry in
            // `authorize_at` ends the retries.
            Err(UNREACHABLE) => {
                interval += Duration::from_secs(5);
                continue;
            }
            Err(error) => return Err(error),
        };
        match (reply.access_token, reply.error.as_deref()) {
            (Some(token), None) if !token.is_empty() && !token.chars().any(char::is_whitespace) => {
                return Ok(token);
            }
            (None, Some("authorization_pending")) => {}
            (None, Some("slow_down")) => interval += Duration::from_secs(5),
            (None, Some("expired_token")) => return Err(EXPIRED),
            (None, Some("access_denied")) => return Err("GitHub sign-in was declined."),
            _ => return Err(RESPONSE_ERROR),
        }
    }
}

async fn post<T: DeserializeOwned>(
    client: &Client,
    endpoint: &str,
    params: &[(&str, &str)],
) -> Result<T, &'static str> {
    let response = client
        .post(endpoint)
        .header(reqwest::header::ACCEPT, "application/json")
        .form(params)
        .send()
        .await
        .map_err(|_| UNREACHABLE)?;
    // OAuth polling errors can carry a non-success status with a JSON body.
    if response.status().is_redirection() || response.status().is_server_error() {
        return Err(RESPONSE_ERROR);
    }
    response.json().await.map_err(|_| RESPONSE_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const CODE: &str =
        r#"{"device_code":"dev-123","user_code":"ABCD-1234","expires_in":900,"interval":1}"#;

    struct Request {
        path: String,
        body: String,
        at: Instant,
    }

    /// Serves `replies` (status, JSON body) in order, one per connection, on a
    /// loopback listener in the test's own runtime so paused time stays exact.
    /// A reply with status 0 is no reply: the request is read and the
    /// connection is closed without an answer.
    async fn serve(replies: Vec<(u16, &'static str)>) -> (String, Arc<Mutex<Vec<Request>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            for (status, body) in replies {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let (head_end, length) = loop {
                    let n = stream.read(&mut buf).await.unwrap();
                    assert!(n > 0, "client closed before sending a request");
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&raw[..end]).to_lowercase();
                        let length = head
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length:"))
                            .map_or(0, |value| value.trim().parse().unwrap());
                        break (end + 4, length);
                    }
                };
                while raw.len() < head_end + length {
                    let n = stream.read(&mut buf).await.unwrap();
                    raw.extend_from_slice(&buf[..n]);
                }
                let head = String::from_utf8_lossy(&raw[..head_end]).into_owned();
                log.lock().unwrap().push(Request {
                    path: head.split_whitespace().nth(1).unwrap().to_owned(),
                    body: String::from_utf8_lossy(&raw[head_end..]).into_owned(),
                    at: Instant::now(),
                });
                if status == 0 {
                    continue;
                }
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).await.unwrap();
                stream.shutdown().await.unwrap();
            }
        });
        (base, seen)
    }

    fn secs_between(earlier: &Request, later: &Request) -> u64 {
        (later.at - earlier.at).as_secs_f64().round() as u64
    }

    async fn run(base: &str) -> (Result<String, &'static str>, Option<String>) {
        let device_code = format!("{base}/device");
        let access_token = format!("{base}/token");
        let endpoints = Endpoints {
            device_code: &device_code,
            access_token: &access_token,
        };
        let mut shown = None;
        let result = authorize_at(&endpoints, "client-1", |code| {
            shown = Some(code.to_owned());
            Ok(())
        })
        .await;
        (result, shown)
    }

    #[tokio::test]
    async fn rejects_invalid_device_authorizations() {
        for body in [
            r#"{"device_code":"dev","user_code":"AB_D-1234","expires_in":900,"interval":5}"#,
            r#"{"device_code":"dev","user_code":"ABCDEFGHIJKLMNOPQ","expires_in":900,"interval":5}"#,
            r#"{"device_code":"dev","user_code":"","expires_in":900,"interval":5}"#,
            r#"{"device_code":"","user_code":"ABCD-1234","expires_in":900,"interval":5}"#,
            r#"{"device_code":"dev","user_code":"ABCD-1234","expires_in":900,"interval":0}"#,
            r#"{"device_code":"dev","user_code":"ABCD-1234","expires_in":0,"interval":5}"#,
            r#"{"device_code":"dev","user_code":"ABCD-1234","expires_in":3601,"interval":5}"#,
            r#"{"device_code":"dev","user_code":"ABCD-1234","expires_in":10,"interval":11}"#,
            r#"{"device_code":"dev","user_code":"ABCD-1234"}"#,
        ] {
            let (base, _) = serve(vec![(200, body)]).await;
            let (result, shown) = run(&base).await;
            assert_eq!(result, Err(RESPONSE_ERROR), "{body}");
            assert_eq!(shown, None, "{body}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn polls_while_pending_and_returns_the_token() {
        let (base, seen) = serve(vec![
            (200, CODE),
            (400, r#"{"error":"authorization_pending"}"#),
            (200, r#"{"access_token":"gho_token"}"#),
        ])
        .await;
        let (result, shown) = run(&base).await;
        assert_eq!(result, Ok("gho_token".to_owned()));
        assert_eq!(shown.as_deref(), Some("ABCD-1234"));

        let seen = seen.lock().unwrap();
        let paths: Vec<_> = seen.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, ["/device", "/token", "/token"]);
        assert!(seen[0].body.contains("client_id=client-1"));
        assert!(seen[0].body.contains("scope=repo+read%3Aorg+workflow"));
        assert!(seen[1].body.contains("device_code=dev-123"));
        assert!(
            seen[1]
                .body
                .contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code")
        );
        assert_eq!(secs_between(&seen[0], &seen[1]), 1);
        assert_eq!(secs_between(&seen[1], &seen[2]), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn slow_down_lengthens_the_interval_by_five_seconds() {
        let (base, seen) = serve(vec![
            (200, CODE),
            (400, r#"{"error":"slow_down"}"#),
            (400, r#"{"error":"authorization_pending"}"#),
            (200, r#"{"access_token":"gho_token"}"#),
        ])
        .await;
        assert_eq!(run(&base).await.0, Ok("gho_token".to_owned()));

        let seen = seen.lock().unwrap();
        assert_eq!(secs_between(&seen[0], &seen[1]), 1);
        assert_eq!(secs_between(&seen[1], &seen[2]), 6);
        assert_eq!(secs_between(&seen[2], &seen[3]), 6);
    }

    #[tokio::test(start_paused = true)]
    async fn maps_terminal_errors_to_messages() {
        for (reply, expected) in [
            (
                r#"{"error":"access_denied"}"#,
                "GitHub sign-in was declined.",
            ),
            (r#"{"error":"expired_token"}"#, EXPIRED),
            (r#"{"error":"unsupported_grant_type"}"#, RESPONSE_ERROR),
            (
                r#"{"access_token":"gho_token","error":"access_denied"}"#,
                RESPONSE_ERROR,
            ),
            (r#"{}"#, RESPONSE_ERROR),
        ] {
            let (base, _) = serve(vec![(200, CODE), (400, reply)]).await;
            assert_eq!(run(&base).await.0, Err(expected), "{reply}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn rejects_empty_or_whitespace_tokens() {
        for reply in [
            r#"{"access_token":"gho_tok en"}"#,
            r#"{"access_token":"gho_token\n"}"#,
            r#"{"access_token":""}"#,
        ] {
            let (base, _) = serve(vec![(200, CODE), (200, reply)]).await;
            assert_eq!(run(&base).await.0, Err(RESPONSE_ERROR), "{reply}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn rejects_redirect_and_server_error_responses() {
        for status in [302, 500, 503] {
            let (base, _) = serve(vec![(status, CODE)]).await;
            let (result, shown) = run(&base).await;
            assert_eq!(result, Err(RESPONSE_ERROR), "device code {status}");
            assert_eq!(shown, None);

            let token = r#"{"access_token":"gho_token"}"#;
            let (base, _) = serve(vec![(200, CODE), (status, token)]).await;
            assert_eq!(run(&base).await.0, Err(RESPONSE_ERROR), "token {status}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn gives_up_when_the_code_expires() {
        let pending = (400, r#"{"error":"authorization_pending"}"#);
        let (base, seen) = serve(vec![
            // Polls at 2s, then the next one (4s) falls after the 3s expiry.
            (
                200,
                r#"{"device_code":"dev","user_code":"ABCD-1234","expires_in":3,"interval":2}"#,
            ),
            pending,
            pending,
        ])
        .await;
        assert_eq!(run(&base).await.0, Err(EXPIRED));
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn show_code_errors_stop_before_polling() {
        let (base, seen) = serve(vec![(200, CODE)]).await;
        let device_code = format!("{base}/device");
        let access_token = format!("{base}/token");
        let endpoints = Endpoints {
            device_code: &device_code,
            access_token: &access_token,
        };
        crate::captured_log::start();
        let result = authorize_at(&endpoints, "client-1", |_| Err("no window")).await;
        assert_eq!(result, Err("no window"));
        assert_eq!(
            crate::captured_log::take(&["sign-in"]),
            ["WARN GitHub sign-in failed: no window"]
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    /// One poll that gets no answer must not end the sign-in: the
    /// contributor may still be typing the code. The poll is made again,
    /// five seconds slower. The first request still fails at once.
    #[tokio::test(start_paused = true)]
    async fn a_poll_that_gets_no_answer_is_made_again() {
        let (base, seen) = serve(vec![(0, "")]).await;
        let (result, shown) = run(&base).await;
        assert_eq!(result, Err("Could not reach GitHub for sign-in."));
        assert_eq!(shown, None);
        assert_eq!(seen.lock().unwrap().len(), 1);

        let (base, seen) = serve(vec![
            (200, CODE),
            (0, ""),
            (200, r#"{"access_token":"gho_token"}"#),
        ])
        .await;
        assert_eq!(run(&base).await.0, Ok("gho_token".to_owned()));

        let seen = seen.lock().unwrap();
        assert_eq!(secs_between(&seen[0], &seen[1]), 1);
        assert_eq!(secs_between(&seen[1], &seen[2]), 6);
    }
}
