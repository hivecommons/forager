//! Tell the contributor when a newer Forager release is published. Forager
//! only says so; it never updates itself.

use crate::hive::HiveError;
use crate::service::policy::compare_versions;
use reqwest::{Client, StatusCode, redirect::Policy};
use std::time::Duration;

/// The latest published hivecommons/forager release. Drafts and
/// pre-releases are not "latest".
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/hivecommons/forager/releases/latest";

/// The version of this build.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The newer release's version, or `None` when this build is current or
/// nothing is published yet.
pub async fn check() -> Result<Option<String>, HiveError> {
    let latest = latest_release_at(LATEST_RELEASE_URL).await?;
    Ok(latest.filter(|latest| is_newer(latest, CURRENT_VERSION)))
}

/// The tag of the latest release at `url`, or `None` when there is none.
/// Sends no credentials, cookies or identifying data beyond the product name
/// GitHub requires as a user agent, and follows no redirects.
pub async fn latest_release_at(url: &str) -> Result<Option<String>, HiveError> {
    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(20))
        .user_agent("forager")
        .build()
        .map_err(|e| HiveError::HttpFailed(e.to_string()))?;
    let response = client
        .get(url)
        .header("accept", "application/vnd.github+json")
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
    let release: serde_json::Value = response
        .json()
        .await
        .map_err(|e| HiveError::JsonParseFailed(e.to_string()))?;
    Ok(release
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .map(|tag| tag.trim().trim_start_matches('v').to_string())
        .filter(|tag| compare_versions(tag, tag).is_some()))
}

/// Whether release `latest` is newer than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    compare_versions(latest, current).is_some_and(|order| order.is_gt())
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
