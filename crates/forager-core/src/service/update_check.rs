//! Tell the contributor when a newer Forager release is published, and
//! when the running version was withdrawn as faulty. Forager only says
//! so; it never updates itself.

use crate::hive::HiveError;
use crate::version::compare_versions;
use reqwest::{Client, StatusCode, redirect::Policy};
use std::time::Duration;

/// The latest published hivecommons/forager release. Drafts and
/// pre-releases are not "latest".
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/hivecommons/forager/releases/latest";

/// The repository's list of versions that were published and then
/// withdrawn as faulty, on the branch the releases are cut from.
pub const KNOWN_BAD_VERSIONS_URL: &str =
    "https://raw.githubusercontent.com/hivecommons/forager/main/known-bad-versions";

/// The version of this build.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the daily update check found: a strictly newer published release,
/// and whether the running version was withdrawn. Both can be true at
/// once — a withdrawn version and its fix-forward patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCheck {
    /// A newer release's version, or `None` when this build is current or
    /// nothing is published yet.
    pub newer: Option<String>,
    /// The running version was published and then withdrawn as faulty.
    pub withdrawn: bool,
}

/// The newer release's version, and whether the running version was
/// withdrawn.
pub async fn check() -> Result<UpdateCheck, HiveError> {
    check_at(LATEST_RELEASE_URL, KNOWN_BAD_VERSIONS_URL, CURRENT_VERSION).await
}

/// `check()` against `latest_url`'s release and `known_bad_url`'s list, for
/// the running `current` version.
async fn check_at(
    latest_url: &str,
    known_bad_url: &str,
    current: &str,
) -> Result<UpdateCheck, HiveError> {
    let latest = latest_release_at(latest_url).await?;
    let known_bad = known_bad_versions_at(known_bad_url).await?;
    Ok(UpdateCheck {
        newer: latest.filter(|latest| is_newer(latest, current)),
        withdrawn: is_known_bad(current, &known_bad),
    })
}

/// The tag of the latest release at `url`, or `None` when there is none.
pub async fn latest_release_at(url: &str) -> Result<Option<String>, HiveError> {
    let body = match fetch_body(url, "application/vnd.github+json").await? {
        Some(body) => body,
        None => return Ok(None),
    };
    let release: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| HiveError::JsonParseFailed(e.to_string()))?;
    Ok(release
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .map(|tag| tag.trim().trim_start_matches('v').to_string())
        .filter(|tag| compare_versions(tag, tag).is_some()))
}

/// The versions published and then withdrawn, as listed at `url`: one
/// version per line, `#` comments and blank lines ignored. Empty when
/// there is no list yet.
pub async fn known_bad_versions_at(url: &str) -> Result<Vec<String>, HiveError> {
    let body = match fetch_body(url, "text/plain").await? {
        Some(body) => body,
        None => return Ok(Vec::new()),
    };
    Ok(body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.trim_start_matches('v'))
        .filter(|line| compare_versions(line, line).is_some())
        .map(str::to_string)
        .collect())
}

/// Whether release `latest` is newer than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    compare_versions(latest, current).is_some_and(|order| order.is_gt())
}

/// Whether `version` is one of the withdrawn `known_bad` versions.
pub fn is_known_bad(version: &str, known_bad: &[String]) -> bool {
    known_bad.iter().any(|bad| bad.as_str() == version)
}

/// The body at `url`, or `None` on 404. Sends no credentials, cookies or
/// identifying data beyond the product name GitHub requires as a user
/// agent, and follows no redirects.
async fn fetch_body(url: &str, accept: &str) -> Result<Option<String>, HiveError> {
    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(20))
        .user_agent("forager")
        .build()
        .map_err(|e| HiveError::HttpFailed(e.to_string()))?;
    let response = client
        .get(url)
        .header("accept", accept)
        .send()
        .await
        .map_err(|e| HiveError::HttpFailed(e.to_string()))?;

    let status = response.status();
    if status.is_redirection() {
        return Err(HiveError::RedirectRefused {
            from: url.to_string(),
            to: response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("unknown")
                .to_string(),
        });
    }
    if status == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(HiveError::HttpFailed(format!("HTTP {status} from {url}")));
    }
    Ok(Some(
        response
            .text()
            .await
            .map_err(|e| HiveError::HttpFailed(e.to_string()))?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Answer one request with `status` and `body`; return what was asked.
    async fn serve_once(
        status: u16,
        extra: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/repos/hivecommons/forager/releases/latest",
            listener.local_addr().unwrap()
        );
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).await.unwrap();
                assert!(n > 0, "client closed before sending a request");
                raw.extend_from_slice(&buf[..n]);
            }
            let reply = format!(
                "HTTP/1.1 {status} X\r\n{extra}content-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).await.unwrap();
            stream.shutdown().await.unwrap();
            String::from_utf8_lossy(&raw).into_owned()
        });
        (url, server)
    }

    #[tokio::test]
    async fn reads_the_latest_tag_and_sends_nothing_identifying() {
        let (url, server) = serve_once(200, "", r#"{"tag_name":"v0.2.0","html_url":"x"}"#).await;
        assert_eq!(
            latest_release_at(&url).await.unwrap(),
            Some("0.2.0".to_string())
        );
        let request = server.await.unwrap().to_ascii_lowercase();
        assert!(request.contains("user-agent: forager\r\n"), "{request}");
        assert!(!request.contains("authorization"), "{request}");
        assert!(!request.contains("cookie"), "{request}");
    }

    #[tokio::test]
    async fn no_release_yet_is_not_an_error() {
        let (url, _server) = serve_once(404, "", r#"{"message":"Not Found"}"#).await;
        assert_eq!(latest_release_at(&url).await.unwrap(), None);
    }

    #[tokio::test]
    async fn redirects_are_refused() {
        let (url, _server) = serve_once(302, "location: https://evil.example/\r\n", "").await;
        assert!(matches!(
            latest_release_at(&url).await,
            Err(HiveError::RedirectRefused { .. })
        ));
    }

    #[tokio::test]
    async fn a_server_error_is_reported_not_treated_as_no_release() {
        let (url, _server) = serve_once(500, "", r#"{"message":"boom"}"#).await;
        assert!(matches!(
            latest_release_at(&url).await,
            Err(HiveError::HttpFailed(message)) if message.contains("500")
        ));
    }

    #[tokio::test]
    async fn an_unreadable_body_is_a_parse_error() {
        let (url, _server) = serve_once(200, "", "not json").await;
        assert!(matches!(
            latest_release_at(&url).await,
            Err(HiveError::JsonParseFailed(_))
        ));
    }

    #[tokio::test]
    async fn a_tag_that_is_not_a_version_is_ignored() {
        let (url, _server) = serve_once(200, "", r#"{"tag_name":"nightly"}"#).await;
        assert_eq!(latest_release_at(&url).await.unwrap(), None);
    }

    #[tokio::test]
    async fn reads_the_withdrawn_versions_and_sends_nothing_identifying() {
        let (url, server) =
            serve_once(200, "", "# published, then withdrawn\n0.1.0\n\nv0.2.0\nnightly\n").await;
        assert_eq!(
            known_bad_versions_at(&url).await.unwrap(),
            vec!["0.1.0".to_string(), "0.2.0".to_string()]
        );
        let request = server.await.unwrap().to_ascii_lowercase();
        assert!(request.contains("user-agent: forager\r\n"), "{request}");
        assert!(!request.contains("authorization"), "{request}");
        assert!(!request.contains("cookie"), "{request}");
    }

    #[tokio::test]
    async fn no_withdrawn_versions_list_yet_is_not_an_error() {
        let (url, _server) = serve_once(404, "", "not found").await;
        assert_eq!(
            known_bad_versions_at(&url).await.unwrap(),
            Vec::<String>::new()
        );
    }

    #[tokio::test]
    async fn a_withdrawn_versions_list_redirect_is_refused() {
        let (url, _server) = serve_once(302, "location: https://evil.example/\r\n", "").await;
        assert!(matches!(
            known_bad_versions_at(&url).await,
            Err(HiveError::RedirectRefused { .. })
        ));
    }

    #[tokio::test]
    async fn a_withdrawn_versions_list_server_error_is_reported() {
        let (url, _server) = serve_once(500, "", "boom").await;
        assert!(matches!(
            known_bad_versions_at(&url).await,
            Err(HiveError::HttpFailed(message)) if message.contains("500")
        ));
    }

    #[test]
    fn withdrawn_means_the_running_version_is_listed() {
        let list = vec!["0.1.0".to_string(), "0.2.0".to_string()];
        assert!(is_known_bad("0.1.0", &list));
        assert!(is_known_bad("0.2.0", &list));
        assert!(!is_known_bad("0.3.0", &list));
        assert!(!is_known_bad("0.1.0-test.1", &list));
    }

    #[tokio::test]
    async fn a_withdrawn_running_version_is_reported_even_when_latest_is_older() {
        let (latest_url, _latest) = serve_once(200, "", r#"{"tag_name":"v0.1.0"}"#).await;
        let (known_bad_url, _known_bad) = serve_once(200, "", "0.2.0\n").await;
        let update = check_at(&latest_url, &known_bad_url, "0.2.0").await.unwrap();
        assert_eq!(
            update,
            UpdateCheck {
                newer: None,
                withdrawn: true,
            }
        );
    }

    #[tokio::test]
    async fn an_unlisted_running_version_gets_only_the_newer_notice() {
        let (latest_url, _latest) = serve_once(200, "", r#"{"tag_name":"v0.3.0"}"#).await;
        let (known_bad_url, _known_bad) = serve_once(200, "", "0.1.0\n").await;
        let update = check_at(&latest_url, &known_bad_url, "0.2.0").await.unwrap();
        assert_eq!(
            update,
            UpdateCheck {
                newer: Some("0.3.0".to_string()),
                withdrawn: false,
            }
        );
    }

    #[test]
    fn newer_means_a_higher_version() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("nightly", "0.1.0"));
    }
}
