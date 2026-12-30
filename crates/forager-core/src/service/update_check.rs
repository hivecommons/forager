//! Tell the contributor when a newer Forager release is published, and
//! when the running one was withdrawn as faulty. Forager only says so; it
//! never updates itself.

use crate::hive::HiveError;
use crate::state::KnownBadRelease;
use crate::version::compare_versions;
use reqwest::{Client, StatusCode, redirect::Policy};
use std::time::Duration;

/// The latest published hivecommons/forager release. Drafts and
/// pre-releases are not "latest".
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/hivecommons/forager/releases/latest";

/// The maintainer's list of published Forager releases that were withdrawn
/// because of a fault, each with the version to install instead. Served
/// from the repository's default branch so a rollback can add to it after
/// the faulty release is out.
pub const KNOWN_BAD_URL: &str =
    "https://raw.githubusercontent.com/hivecommons/forager/main/known-bad-releases.json";

/// The version of this build.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The newer release's version, or `None` when this build is current or
/// nothing is published yet.
pub async fn check() -> Result<Option<String>, HiveError> {
    let latest = latest_release_at(LATEST_RELEASE_URL).await?;
    Ok(latest.filter(|latest| is_newer(latest, CURRENT_VERSION)))
}

/// The running version was withdrawn as faulty, with the version to
/// install instead, or `None` when no list is published or the running
/// version is not on it.
pub async fn check_known_bad() -> Result<Option<KnownBadRelease>, HiveError> {
    known_bad_at(KNOWN_BAD_URL, CURRENT_VERSION).await
}

/// The tag of the latest release at `url`, or `None` when there is none.
/// Sends no credentials, cookies or identifying data beyond the product name
/// GitHub requires as a user agent, and follows no redirects.
pub async fn latest_release_at(url: &str) -> Result<Option<String>, HiveError> {
    let Some(release) = get_json(url).await? else {
        return Ok(None);
    };
    Ok(release
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .map(|tag| tag.trim().trim_start_matches('v').to_string())
        .filter(|tag| compare_versions(tag, tag).is_some()))
}

/// The known-bad entry naming `current` at `url`, or `None` when no list
/// is published or the running version is not on it. Sends no credentials,
/// cookies or identifying data beyond the product name GitHub requires as
/// a user agent, and follows no redirects.
///
/// A list this build cannot read — an unknown schema, or entries that are
/// not versions — is ignored rather than guessed at, so a withdrawal is
/// never claimed on a technicality. The strictly-newer notice is
/// unaffected either way.
pub async fn known_bad_at(url: &str, current: &str) -> Result<Option<KnownBadRelease>, HiveError> {
    let Some(list) = get_json(url).await? else {
        return Ok(None);
    };
    if list.get("schema").and_then(serde_json::Value::as_u64) != Some(1) {
        return Ok(None);
    }
    Ok(list
        .get("known_bad")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let version = entry.get("version")?.as_str()?.trim().trim_start_matches('v');
            let install = entry.get("install")?.as_str()?.trim().trim_start_matches('v');
            // Only versions can be matched or installed, so anything else
            // the list carries is ignored, as a non-version tag is above.
            if compare_versions(version, version).is_none()
                || compare_versions(install, install).is_none()
            {
                return None;
            }
            Some((version, install))
        })
        .find(|(version, _)| compare_versions(version, current).is_some_and(|o| o.is_eq()))
        .map(|(version, install)| KnownBadRelease {
            version: version.to_string(),
            install: install.to_string(),
        }))
}

/// GET `url` and read it as JSON, or `None` when there is nothing there.
/// Sends no credentials, cookies or identifying data beyond the product
/// name GitHub requires as a user agent, and follows no redirects.
pub(crate) async fn get_json(url: &str) -> Result<Option<serde_json::Value>, HiveError> {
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
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|e| HiveError::JsonParseFailed(e.to_string()))?;
    Ok(Some(body))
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

    #[test]
    fn a_numbered_release_is_newer_than_the_0_1_0_pre_releases() {
        // v0.1.0-rc1 and v0.1.0-rc2 report 0.1.0: the suffix is not in the
        // program. The first build numbered by year, month and count is
        // newer, so their runners are told about it (#920).
        assert!(is_newer("2027.1.0", "0.1.0"));
        assert!(is_newer("2027.1.0-rc", "0.1.0"));
        assert!(is_newer("2027.1.1", "0.1.0"));
        assert!(is_newer("2026.12.0", "0.1.0"));
    }

    #[test]
    fn a_test_build_is_told_about_the_next_full_release() {
        // Every build has a number of its own (#920): a test build such as
        // v2027.1.0-rc reports 2027.1.0, and the full release after it is
        // the next count. A full release with the same number as a test
        // build is not newer, which is why the numbers no longer repeat.
        assert!(is_newer("2027.1.1", "2027.1.0"));
        assert!(is_newer("2027.1.1", "2027.1.0-rc"));
        assert!(is_newer("2027.10.0", "2027.9.3"));
        assert!(!is_newer("2027.1.0", "2027.1.0-rc"));
        assert!(!is_newer("2026.12.5", "2027.1.0"));
    }

    #[tokio::test]
    async fn a_version_on_the_known_bad_list_is_reported_with_its_replacement() {
        let (url, _server) = serve_once(
            200,
            "",
            r#"{"schema":1,"known_bad":[{"version":"v0.1.0","install":"0.0.9"}]}"#,
        )
        .await;
        assert_eq!(
            known_bad_at(&url, "0.1.0").await.unwrap(),
            Some(KnownBadRelease {
                version: "0.1.0".to_string(),
                install: "0.0.9".to_string()
            })
        );
    }

    #[tokio::test]
    async fn a_version_not_on_the_known_bad_list_is_not_reported() {
        let (url, _server) = serve_once(
            200,
            "",
            r#"{"schema":1,"known_bad":[{"version":"0.3.0","install":"0.2.0"}]}"#,
        )
        .await;
        assert_eq!(known_bad_at(&url, "0.2.0").await.unwrap(), None);
    }

    #[tokio::test]
    async fn the_same_version_spelled_fewer_parts_still_matches() {
        let (url, _server) = serve_once(
            200,
            "",
            r#"{"schema":1,"known_bad":[{"version":"0.1.0","install":"0.0.9"}]}"#,
        )
        .await;
        assert!(known_bad_at(&url, "0.1").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn no_known_bad_list_is_not_an_error() {
        let (url, _server) = serve_once(404, "", r#"{"message":"Not Found"}"#).await;
        assert_eq!(known_bad_at(&url, "0.1.0").await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_known_bad_list_this_build_cannot_read_is_ignored() {
        let (url, _server) = serve_once(
            200,
            "",
            r#"{"schema":2,"known_bad":[{"version":"0.1.0","install":"0.0.9"}]}"#,
        )
        .await;
        assert_eq!(known_bad_at(&url, "0.1.0").await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_known_bad_entry_that_is_not_a_version_is_ignored() {
        let (url, _server) = serve_once(
            200,
            "",
            r#"{"schema":1,"known_bad":[{"version":"nightly","install":"0.0.9"},{"version":"0.1.0","install":"soon"}]}"#,
        )
        .await;
        assert_eq!(known_bad_at(&url, "0.1.0").await.unwrap(), None);
    }

    /// What is wrong with a known-bad list, or `None` when it is sound.
    /// `known_bad_at` skips whatever it cannot read without saying so, so a
    /// slip in a hand-edited withdrawal would otherwise reach no one.
    fn known_bad_list_fault(text: &str) -> Option<String> {
        let list: serde_json::Value = match serde_json::from_str(text) {
            Ok(list) => list,
            Err(e) => return Some(format!("not JSON: {e}")),
        };
        if list["schema"].as_u64() != Some(1) {
            return Some("schema is not 1".to_string());
        }
        let Some(entries) = list["known_bad"].as_array() else {
            return Some("known_bad is not a list".to_string());
        };
        let same = |a: &str, b: &str| compare_versions(a, b).is_some_and(|o| o.is_eq());
        let mut withdrawn: Vec<&str> = Vec::new();
        for entry in entries {
            for key in ["version", "install"] {
                if !entry[key]
                    .as_str()
                    .is_some_and(|v| compare_versions(v, v).is_some())
                {
                    return Some(format!("{key} is not a version in {entry}"));
                }
            }
            let version = entry["version"].as_str()?;
            if withdrawn.iter().any(|seen| same(seen, version)) {
                return Some(format!("{version} is listed twice"));
            }
            withdrawn.push(version);
        }
        entries
            .iter()
            .filter_map(|entry| entry["install"].as_str())
            .find(|install| withdrawn.iter().any(|bad| same(bad, install)))
            .map(|install| format!("install {install} is itself withdrawn"))
    }

    #[test]
    fn the_published_known_bad_list_is_one_installed_apps_can_act_on() {
        let published = include_str!("../../../../known-bad-releases.json");
        assert_eq!(known_bad_list_fault(published), None);
    }

    #[test]
    fn a_withdrawal_that_would_reach_no_one_is_a_fault() {
        let sound = r#"{"schema":1,"known_bad":[{"version":"0.2.1","install":"0.2.0"}]}"#;
        assert_eq!(known_bad_list_fault(sound), None);
        for faulty in [
            r#"{"schema":1,"known_bad":[],}"#,
            r#"{"schema":"1","known_bad":[]}"#,
            r#"{"schema":1,"known-bad":[]}"#,
            r#"{"schema":1,"known_bad":[{"version":"0.2.1"}]}"#,
            r#"{"schema":1,"known_bad":[{"version":"0.2.x","install":"0.2.0"}]}"#,
            r#"{"schema":1,"known_bad":[{"version":"0.2.1","install":"0.2.0"},{"version":"v0.2.1","install":"0.1.0"}]}"#,
            r#"{"schema":1,"known_bad":[{"version":"0.2.1","install":"0.2.0"},{"version":"0.2.0","install":"0.1.0"}]}"#,
        ] {
            assert!(known_bad_list_fault(faulty).is_some(), "{faulty}");
        }
    }
}
