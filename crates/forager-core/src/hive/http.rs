//! HTTP client for hub and hive API calls — HTTPS, no redirects.

use crate::hive::{Admission, HiveError, HiveListing, HiveRef};
use std::time::Duration;

/// HTTP client for hub/hive API.
pub struct HttpClient {
    client: reqwest::Client,
    hub_url: String,
    auth_token: Option<String>,
}

impl HttpClient {
    /// Create a new HTTP client for a hub.
    pub fn new(hub_url: String, auth_token: Option<String>) -> Result<Self, HiveError> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none()) // Never follow redirects
            .build()
            .map_err(|e| HiveError::HttpFailed(e.to_string()))?;

        // Validate HTTPS
        if !hub_url.starts_with("https://") {
            return Err(HiveError::HttpFailed(
                "hub URL must use HTTPS".to_string(),
            ));
        }

        Ok(Self {
            client,
            hub_url,
            auth_token,
        })
    }

    /// Build request with auth header if token present.
    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let url = format!("{}{}", self.hub_url.trim_end_matches('/'), path);
        let mut req = self.client.request(method, &url);

        if let Some(token) = &self.auth_token {
            req = req.bearer_auth(token);
        }

        req
    }

    /// Check for redirect in response.
    fn check_redirect(&self, response: &reqwest::Response) -> Result<(), HiveError> {
        if response.status().is_redirection() {
            if let Some(location) = response.headers().get("location") {
                let to = location.to_str().unwrap_or("unknown");
                return Err(HiveError::RedirectRefused {
                    from: response.url().to_string(),
                    to: to.to_string(),
                });
            }
        }
        Ok(())
    }

    /// GET `path` and read its JSON body. `Ok(None)` when the hub answers
    /// 404, so a caller can try an endpoint an older hub serves instead.
    async fn get_json(&self, path: &str) -> Result<Option<serde_json::Value>, HiveError> {
        let response = self
            .request(reqwest::Method::GET, path)
            .send()
            .await
            .map_err(|e| HiveError::HttpFailed(e.to_string()))?;

        self.check_redirect(&response)?;

        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(HiveError::HttpFailed(format!(
                "HTTP {}: {}",
                response.status(),
                response.text().await.unwrap_or_default()
            )));
        }

        response
            .json()
            .await
            .map(Some)
            .map_err(|e| HiveError::JsonParseFailed(e.to_string()))
    }

    /// List hives on the hub: the public `GET /api/registry` the hub's own
    /// hive list page reads, or `GET /api/hives` on a hub that does not
    /// serve the registry.
    pub async fn hubs_hives(&self) -> Result<Vec<HiveListing>, HiveError> {
        if let Some(registry) = self.get_json("/api/registry").await? {
            return parse_registry(&registry);
        }
        match self.get_json("/api/hives").await? {
            Some(value) => parse_hub_listing(&value),
            None => Err(HiveError::HttpFailed(
                "HTTP 404: neither GET /api/registry nor GET /api/hives is served".to_string(),
            )),
        }
    }

    /// Ask the hive this client points at whether it would admit a relay
    /// with this backend, model and effort: `GET /api/contribute/check`, the
    /// endpoint `hivectl` and the relay's `--check-admission` ask. It needs
    /// no login.
    pub async fn check_model(
        &self,
        tool: &str,
        model: &str,
        effort: &str,
    ) -> Result<Admission, HiveError> {
        let response = self
            .request(reqwest::Method::GET, "/api/contribute/check")
            .query(&[
                ("backend", tool),
                ("model", model),
                ("effort", effort),
            ])
            .send()
            .await
            .map_err(|e| HiveError::HttpFailed(e.to_string()))?;

        self.check_redirect(&response)?;

        if !response.status().is_success() {
            return Err(HiveError::HttpFailed(format!(
                "HTTP {}: {}",
                response.status(),
                response.text().await.unwrap_or_default()
            )));
        }

        let data: serde_json::Value = response
            .json()
            .await
            .map_err(|e| HiveError::JsonParseFailed(e.to_string()))?;

        Ok(parse_admission(&data))
    }

    /// The hive's own API version, from its public
    /// `GET /api/contribute/status`: the `api_version` field, the
    /// contributor protocol version the hive serves. `None` when the hive
    /// reports none. Needs no login.
    pub async fn hive_api_version(&self) -> Result<Option<String>, HiveError> {
        let response = self
            .request(reqwest::Method::GET, "/api/contribute/status")
            .send()
            .await
            .map_err(|e| HiveError::HttpFailed(e.to_string()))?;

        self.check_redirect(&response)?;

        if !response.status().is_success() {
            return Err(HiveError::HttpFailed(format!(
                "HTTP {}: {}",
                response.status(),
                response.text().await.unwrap_or_default()
            )));
        }

        let data: serde_json::Value = response
            .json()
            .await
            .map_err(|e| HiveError::JsonParseFailed(e.to_string()))?;
        Ok(data
            .get("api_version")
            .and_then(|v| v.as_str())
            .map(str::to_string))
    }

    /// Join a hive (requires auth token).
    pub async fn join(&self, hive: &str) -> Result<HiveRef, HiveError> {
        let token = self.auth_token.as_ref().ok_or_else(|| {
            HiveError::HttpFailed("authentication required to join hive".to_string())
        })?;

        let response = self
            .request(reqwest::Method::POST, &format!("/api/hives/{}/join", hive))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| HiveError::HttpFailed(e.to_string()))?;

        self.check_redirect(&response)?;

        if !response.status().is_success() {
            return Err(HiveError::HttpFailed(format!(
                "HTTP {}: {}",
                response.status(),
                response.text().await.unwrap_or_default()
            )));
        }

        let data: serde_json::Value = response
            .json()
            .await
            .map_err(|e| HiveError::JsonParseFailed(e.to_string()))?;

        let description = data.get("description").and_then(|v| v.as_str()).map(|s| s.to_string());
        let open_work = data.get("open_work").and_then(|v| v.as_u64()).unwrap_or(0) as u32;

        Ok(HiveRef {
            hub_url: self.hub_url.clone(),
            hive_name: hive.to_string(),
            description,
            open_work_count: open_work,
        })
    }
}

/// The HTTP origin of a hub or hive address, as hivectl's `HubHTTPBase`
/// derives it: `wss://` becomes `https://`, a trailing `/contribute` is
/// dropped. Only HTTPS is accepted, since Forager never follows redirects
/// or talks to a hive in clear text.
pub fn http_base(address: &str) -> Result<String, HiveError> {
    let address = address.trim();
    let rest = if let Some(rest) = address.strip_prefix("wss://") {
        rest
    } else if let Some(rest) = address.strip_prefix("https://") {
        rest
    } else {
        return Err(HiveError::HttpFailed(format!(
            "{address} is not an HTTPS or WSS address"
        )));
    };
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix("/contribute").unwrap_or(rest);
    if rest.is_empty() || rest.starts_with('/') {
        return Err(HiveError::HttpFailed(format!("{address} has no host")));
    }
    Ok(format!("https://{rest}"))
}

/// Run `call` against an [`HttpClient`] for `address` and wait for it.
///
/// The [`crate::hive::Hive`] interface is synchronous and is called from
/// blocking threads, some of which belong to an async runtime; a runtime
/// cannot be started inside one, so the request runs on a thread of its own.
pub fn block_on_http<T, F, Fut>(address: &str, call: F) -> Result<T, HiveError>
where
    T: Send + 'static,
    F: FnOnce(HttpClient) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<T, HiveError>>,
{
    let client = HttpClient::new(http_base(address)?, None)?;
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| HiveError::Io(e.to_string()))?;
        runtime.block_on(call(client))
    })
    .join()
    .map_err(|_| HiveError::Other("the HTTP request thread failed".to_string()))?
}

/// Parse a hub's `GET /api/hives` registry.
///
/// Entries carry `project_name`, `org` and `hub_url` (hivectl's
/// `DiscoverHubHives`), and, once docs/hive-changes/hub-descriptions.md
/// lands, `description` and `open_work: {count, as_of}`. The name an entry
/// is joined under is a hivectl profile name made from its project name.
/// Entries without a usable `hub_url` are skipped, as hivectl skips them.
pub fn parse_hub_listing(value: &serde_json::Value) -> Result<Vec<HiveListing>, HiveError> {
    let hives = value
        .get("hives")
        .and_then(|v| v.as_array())
        .ok_or_else(|| HiveError::JsonParseFailed("the hub's registry has no hives list".to_string()))?;

    let text = |entry: &serde_json::Value, key: &str| {
        entry
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    let mut listings: Vec<HiveListing> = Vec::new();
    for entry in hives {
        let Some(hub_url) = text(entry, "hub_url") else { continue };
        if http_base(&hub_url).is_err() {
            continue;
        }
        let title = text(entry, "project_name")
            .or_else(|| text(entry, "name"))
            .or_else(|| text(entry, "id"));
        let Some(name) = title.as_deref().and_then(profile_name) else { continue };
        if listings.iter().any(|l| l.hub_url.as_deref() == Some(hub_url.as_str())) {
            continue;
        }
        let open_work = match entry.get("open_work") {
            Some(serde_json::Value::Object(obj)) => obj.get("count").and_then(|v| v.as_u64()),
            Some(other) => other.as_u64(),
            None => None,
        }
        .map(|n| n.min(u32::MAX as u64) as u32);

        listings.push(HiveListing {
            name,
            description: text(entry, "description"),
            open_work,
            hub_url: Some(hub_url),
            org: text(entry, "org"),
            ..HiveListing::default()
        });
    }
    Ok(listings)
}

/// Parse a hub's public `GET /api/registry`, the list its hive page shows
/// (`handleRegistry` in hivecommons/hive `src/pkg/hub/server.go`).
///
/// Entries where `isPublic` is `false` are left out, as the page leaves
/// them out. A hive's contributor hub is its `dashboardUrl` with
/// `/contribute`, as a `wss://` address for `hivectl hives add --hub`.
/// Entries without an HTTPS `dashboardUrl` are skipped. Open work is
/// `actionableIssues` plus `actionablePRs`. Hosted hives ask for access on
/// the hub's page first, so they are marked `needs_access`.
pub fn parse_registry(value: &serde_json::Value) -> Result<Vec<HiveListing>, HiveError> {
    let hives = value
        .get("hives")
        .and_then(|v| v.as_array())
        .ok_or_else(|| HiveError::JsonParseFailed("the hub's registry has no hives list".to_string()))?;

    let text = |entry: &serde_json::Value, key: &str| {
        entry
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    let mut listings: Vec<HiveListing> = Vec::new();
    for entry in hives {
        if entry.get("isPublic").and_then(|v| v.as_bool()) == Some(false) {
            continue;
        }
        let Some(base) = text(entry, "dashboardUrl").and_then(|url| http_base(&url).ok()) else {
            continue;
        };
        let hub_url = format!("wss://{}/contribute", base.trim_start_matches("https://"));
        if listings.iter().any(|l| l.hub_url.as_deref() == Some(hub_url.as_str())) {
            continue;
        }

        let title = text(entry, "projectName");
        let repository = text(entry, "name");
        // The profile name comes from the project name; a second hive with
        // the same project name is named after its repository instead.
        let candidates = [title.as_deref(), repository.as_deref(), text(entry, "id").as_deref()]
            .into_iter()
            .flatten()
            .filter_map(profile_name)
            .collect::<Vec<_>>();
        let Some(name) = candidates
            .into_iter()
            .find(|name| !listings.iter().any(|l| l.name.eq_ignore_ascii_case(name)))
        else {
            continue;
        };

        let count = |key: &str| entry.get(key).and_then(|v| v.as_u64());
        let open_work = match (count("actionableIssues"), count("actionablePRs")) {
            (None, None) => None,
            (issues, prs) => Some(issues.unwrap_or(0).saturating_add(prs.unwrap_or(0))),
        }
        .map(|n| n.min(u32::MAX as u64) as u32);

        listings.push(HiveListing {
            name,
            description: text(entry, "description").and_then(|d| one_line(&d)),
            open_work,
            hub_url: Some(hub_url),
            org: text(entry, "org"),
            title,
            repository,
            online: entry.get("online").and_then(|v| v.as_bool()),
            needs_access: text(entry, "hiveType").as_deref() == Some("hosted"),
        });
    }
    Ok(listings)
}

/// The longest description Forager shows, in characters.
const MAX_DESCRIPTION_CHARS: usize = 200;

/// A description as one line of plain text: control characters and runs of
/// whitespace become one space, and a long one is cut short with "...".
/// `None` when nothing is left.
pub fn one_line(text: &str) -> Option<String> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    let line = words.join(" ");
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= MAX_DESCRIPTION_CHARS {
        return Some(line);
    }
    let cut: String = line.chars().take(MAX_DESCRIPTION_CHARS - 3).collect();
    Some(format!("{}...", cut.trim_end()))
}

/// Whether `name` is a GitHub `owner/repo` that is safe to put in an API path.
pub fn is_repository_name(name: &str) -> bool {
    let mut parts = name.split('/');
    let part_ok = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
    };
    part_ok(parts.next()) && part_ok(parts.next()) && parts.next().is_none()
}

/// The GitHub API Forager reads repository descriptions from.
const GITHUB_API: &str = "https://api.github.com";

/// How long one description lookup may take before it counts as none.
const DESCRIPTION_TIMEOUT: Duration = Duration::from_secs(5);

/// Fill in a description for each listing that has none, in this order:
///
/// 1. the description the hive's owner set, from the hive's own
///    `GET /api/contribute/status`;
/// 2. the primary repository's GitHub description, from
///    `GET https://api.github.com/repos/<owner>/<repo>` without sign-in.
///
/// A failed, refused or empty answer counts as no description, and the
/// listing is left without one; the window then shows the project name and
/// repository. The lookups run at the same time, each with a short timeout.
pub fn fill_descriptions<'a>(listings: impl IntoIterator<Item = &'a mut HiveListing>) {
    let mut wanted: Vec<&'a mut HiveListing> =
        listings.into_iter().filter(|l| l.description.is_none()).collect();
    if wanted.is_empty() {
        return;
    }
    let lookups: Vec<(Option<String>, Option<String>)> = wanted
        .iter()
        .map(|l| {
            (
                l.hub_url.as_deref().and_then(|h| http_base(h).ok()),
                l.repository.clone().filter(|r| is_repository_name(r)),
            )
        })
        .collect();

    let found = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        runtime.block_on(async move {
            let client = reqwest::Client::builder()
                .timeout(DESCRIPTION_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .user_agent("forager")
                .build()
                .ok()?;
            let mut tasks = tokio::task::JoinSet::new();
            for (index, (base, repository)) in lookups.into_iter().enumerate() {
                let client = client.clone();
                tasks.spawn(async move {
                    (index, describe(&client, base.as_deref(), repository.as_deref()).await)
                });
            }
            let mut found = Vec::new();
            while let Some(result) = tasks.join_next().await {
                if let Ok(answer) = result {
                    found.push(answer);
                }
            }
            Some(found)
        })
    })
    .join()
    .ok()
    .flatten()
    .unwrap_or_default();

    for (index, description) in found {
        if let Some(listing) = wanted.get_mut(index) {
            listing.description = description;
        }
    }
}

/// One hive's description: the owner's, then the repository's.
async fn describe(
    client: &reqwest::Client,
    base: Option<&str>,
    repository: Option<&str>,
) -> Option<String> {
    if let Some(base) = base {
        let owner = fetch_description(client, &format!("{base}/api/contribute/status"), &[]).await;
        if owner.is_some() {
            return owner;
        }
    }
    let repository = repository?;
    fetch_description(
        client,
        &format!("{GITHUB_API}/repos/{repository}"),
        &[("Accept", "application/vnd.github+json")],
    )
    .await
}

/// The `description` field of the JSON at `url`, as one line, or `None`
/// for any failure, a non-success status (a private repository answers
/// 404) or an empty value.
async fn fetch_description(client: &reqwest::Client, url: &str, headers: &[(&str, &str)]) -> Option<String> {
    let mut request = client.get(url);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = request.send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let value: serde_json::Value = response.json().await.ok()?;
    value.get("description").and_then(|v| v.as_str()).and_then(one_line)
}

/// A hivectl profile name for a hive titled `title`: letters, digits, `-`,
/// `_` and `.`, at most 64 characters, never starting with `-` (so it cannot
/// be read as an option). `None` when nothing usable is left.
pub fn profile_name(title: &str) -> Option<String> {
    let mut name = String::new();
    for c in title.trim().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
            name.push(c.to_ascii_lowercase());
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let name: String = name.trim_matches('-').chars().take(64).collect();
    let name = name.trim_end_matches('-').to_string();
    (!name.is_empty()).then_some(name)
}

/// Parse a hive's `GET /api/contribute/check` answer.
pub fn parse_admission(data: &serde_json::Value) -> Admission {
    let text = |key: &str| {
        data.get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    Admission {
        allowed: data.get("allowed").and_then(|v| v.as_bool()).unwrap_or(false),
        reason: text("reason"),
        accepted_models: data
            .get("accepted_models")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str()).map(str::to_string).collect())
            .unwrap_or_default(),
        accepted_models_are_patterns: data
            .get("accepted_models_are_patterns")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        min_effort: text("min_reasoning_effort").or_else(|| text("min_effort")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hive::HiveError;

    #[test]
    fn http_client_rejects_http() {
        let result = HttpClient::new("http://example.com".to_string(), None);
        assert!(result.is_err());
        match result {
            Err(HiveError::HttpFailed(msg)) => assert!(msg.contains("HTTPS")),
            _ => panic!("Expected HttpFailed"),
        }
    }

    #[test]
    fn http_client_accepts_https() {
        let result = HttpClient::new("https://example.com".to_string(), None);
        assert!(result.is_ok());
    }

    #[test]
    fn http_base_follows_hivectl() {
        assert_eq!(http_base("wss://bees.example/contribute").unwrap(), "https://bees.example");
        assert_eq!(http_base("https://bees.example/").unwrap(), "https://bees.example");
        assert_eq!(http_base("https://hub.example/x/contribute/").unwrap(), "https://hub.example/x");
        assert!(http_base("http://bees.example").is_err());
        assert!(http_base("ws://bees.example/contribute").is_err());
        assert!(http_base("https://").is_err());
    }

    #[test]
    fn hub_registry_entries_become_listings() {
        let registry = serde_json::json!({"hives": [
            {"id": "r1", "project_name": "Forager", "org": "hivecommons", "hub_url": "https://forager.example",
             "description": "Desktop app", "open_work": {"count": 14, "as_of": "2026-12-16T19:40:00Z"}},
            {"id": "r2", "project_name": "My Big Project", "org": "acme", "hub_url": "wss://big.example/contribute"},
            {"id": "r3", "project_name": "dup", "hub_url": "https://forager.example"},
            {"id": "r4", "project_name": "no-hub"},
            {"id": "r5", "project_name": "--hub", "hub_url": "https://flag.example"},
            {"id": "r6", "project_name": "insecure", "hub_url": "http://insecure.example"}
        ]});
        let hives = parse_hub_listing(&registry).unwrap();
        let names: Vec<&str> = hives.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, vec!["forager", "my-big-project", "hub"]);
        assert_eq!(hives[0].open_work, Some(14));
        assert_eq!(hives[0].org.as_deref(), Some("hivecommons"));
        assert_eq!(hives[0].description.as_deref(), Some("Desktop app"));
        assert_eq!(hives[1].open_work, None);
        assert_eq!(hives[1].hub_url.as_deref(), Some("wss://big.example/contribute"));
        assert!(parse_hub_listing(&serde_json::json!({})).is_err());
    }

    #[test]
    fn only_plain_repository_names_reach_the_github_api() {
        assert!(is_repository_name("hivecommons/forager"));
        assert!(is_repository_name("open-horizon/open-horizon.github.io"));
        assert!(!is_repository_name("hivecommons"));
        assert!(!is_repository_name("a/b/c"));
        assert!(!is_repository_name("../x"));
        assert!(!is_repository_name("a/b?c"));
        assert!(!is_repository_name("/b"));
    }

    #[test]
    fn listings_with_a_description_are_not_looked_up() {
        // Nothing to look up, so no request is made.
        let mut listings = vec![HiveListing {
            name: "bees".into(),
            description: Some("Bees".into()),
            ..HiveListing::default()
        }];
        fill_descriptions(listings.iter_mut());
        assert_eq!(listings[0].description.as_deref(), Some("Bees"));
    }

    #[test]
    fn profile_names_are_safe_for_hivectl() {
        assert_eq!(profile_name("Forager").as_deref(), Some("forager"));
        assert_eq!(profile_name("-rf").as_deref(), Some("rf"));
        assert_eq!(profile_name("a b/c").as_deref(), Some("a-b-c"));
        assert_eq!(profile_name("---"), None);
        assert_eq!(profile_name(&"x".repeat(80)).unwrap().len(), 64);
    }

    #[test]
    fn admission_reads_the_hives_field_names() {
        let refused = parse_admission(&serde_json::json!({
            "allowed": false, "reason": "Reasoning effort \"low\" is below this hive's floor (high)",
            "accepted_models": ["claude-opus-*"], "accepted_models_are_patterns": true,
            "min_reasoning_effort": "high"
        }));
        assert!(!refused.allowed);
        assert!(refused.reason.unwrap().contains("floor"));
        assert!(refused.accepted_models_are_patterns);
        assert_eq!(refused.min_effort.as_deref(), Some("high"));

        let allowed_answer = include_str!("../../tests/hive_fixtures/model_check_allowed.json");
        let allowed = parse_admission(&serde_json::from_str(allowed_answer).unwrap());
        assert!(allowed.allowed);
        assert!(allowed.accepted_models.is_empty());
        assert_eq!(allowed.min_effort, None);
    }
}
