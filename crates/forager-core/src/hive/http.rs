//! HTTP client for hub and hive API calls — a hub over HTTPS only, a hive's
//! own address also without encryption and never with a login, and redirects
//! are not followed.

use crate::hive::address::HiveAddress;
use crate::hive::{Admission, HiveError, HiveListing, HiveRef};
use std::time::Duration;

/// The transport every [`HttpClient`] uses: a 30 second timeout, and
/// redirects are never followed, so [`HttpClient::check_redirect`] sees them.
pub(super) fn build_client() -> Result<reqwest::Client, HiveError> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none()) // Never follow redirects
        .build()
        .map_err(|e| HiveError::HttpFailed(e.to_string()))
}

/// HTTP client for hub/hive API.
#[derive(Clone)]
pub struct HttpClient {
    client: reqwest::Client,
    hub_url: String,
    auth_token: Option<String>,
}

impl HttpClient {
    /// Create a new HTTP client for a hub.
    pub fn new(hub_url: String, auth_token: Option<String>) -> Result<Self, HiveError> {
        let client = build_client()?;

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

    /// A client for a hive's own address, which may be without encryption. It
    /// carries no login: only what the hive tells everybody is asked for.
    fn for_hive(address: &HiveAddress) -> Result<Self, HiveError> {
        Ok(Self {
            client: build_client()?,
            hub_url: address.base(),
            auth_token: None,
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
            return Err(refused("hub", response).await);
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
            return Err(refused("hive", response).await);
        }

        let data: serde_json::Value = response
            .json()
            .await
            .map_err(|e| HiveError::JsonParseFailed(e.to_string()))?;

        Ok(parse_admission(&data))
    }

    /// [`HttpClient::check_model`] for every one of `models`, asked at the
    /// same time, in the order of `models`: whether the hive accepts it, or
    /// `None` when it gave no usable answer within `limit`. A hive that
    /// refuses the request itself (HTTP 429, for example) is not asked again.
    pub async fn check_models(
        &self,
        tool: &str,
        models: &[String],
        effort: &str,
        limit: Duration,
    ) -> Vec<Option<bool>> {
        let mut questions = tokio::task::JoinSet::new();
        for (index, model) in models.iter().cloned().enumerate() {
            let (client, tool, effort) = (self.clone(), tool.to_string(), effort.to_string());
            questions.spawn(async move {
                let answer = tokio::time::timeout(limit, client.check_model(&tool, &model, &effort)).await;
                (index, answer)
            });
        }
        let mut accepted = vec![None; models.len()];
        while let Some(question) = questions.join_next().await {
            if let Ok((index, Ok(Ok(admission)))) = question {
                accepted[index] = Some(admission.allowed);
            }
        }
        accepted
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
            return Err(refused("hive", response).await);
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

    /// What the hive says about itself in its public
    /// `GET /api/contribute/status`. Fails when what answers is not a hive.
    /// Needs no login.
    pub async fn hive_status(&self) -> Result<HiveStatus, HiveError> {
        let not_a_hive = || HiveError::Address("What answers at that address is not a hive.".into());
        // The request is made here rather than through `get_json`, which was
        // written for a hub: a connection failure is told apart from an HTTP
        // refusal where the request fails, not by reading the rendered
        // message back, and a refusal is worded for a hive from the start.
        let response = match self
            .request(reqwest::Method::GET, "/api/contribute/status")
            .send()
            .await
        {
            Ok(response) => response,
            Err(_) => {
                return Err(HiveError::Address(
                    "Forager could not connect to that address. Check that it is right, that the hive is running and, for https://, that its certificate is valid.".into(),
                ));
            }
        };
        if self.check_redirect(&response).is_err() {
            return Err(HiveError::Address(
                "That address sends Forager on to another one, which it does not follow. Ask the hive's owner for the address to use.".into(),
            ));
        }
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(not_a_hive());
        }
        if !response.status().is_success() {
            return Err(refused("hive", response).await);
        }
        let data: serde_json::Value = response.json().await.map_err(|_| not_a_hive())?;
        if !data.get("api_version").is_some_and(|version| version.is_string()) {
            return Err(not_a_hive());
        }
        Ok(HiveStatus {
            open_work: data
                .get("actionable_items")
                .and_then(|count| count.as_u64())
                .and_then(|count| u32::try_from(count).ok()),
            description: data.get("description").and_then(|text| text.as_str()).and_then(one_line),
        })
    }

    /// Join a hive (requires auth token).
    pub async fn join(&self, hive: &str) -> Result<HiveRef, HiveError> {
        if self.auth_token.is_none() {
            return Err(HiveError::HttpFailed(
                "authentication required to join hive".to_string(),
            ));
        }

        // `request` attaches the bearer token; adding it again here would
        // send a second Authorization header.
        let response = self
            .request(reqwest::Method::POST, &format!("/api/hives/{}/join", hive))
            .send()
            .await
            .map_err(|e| HiveError::HttpFailed(e.to_string()))?;

        self.check_redirect(&response)?;

        if !response.status().is_success() {
            return Err(refused("hub", response).await);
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

/// What a hive says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiveStatus {
    /// The tasks a contributor can be offered, when the hive says.
    pub open_work: Option<u32>,
    pub description: Option<String>,
}

/// The error for an answer that is no success. Pages show its words, so the
/// body is not passed on as it is: a proxy in front of a hive that is down
/// answers with a web page.
async fn refused(who: &str, response: reqwest::Response) -> HiveError {
    let status = response.status();
    let said = error_message(&response.text().await.unwrap_or_default())
        .map(|message| format!(": {message}"))
        .unwrap_or_default();
    HiveError::HttpFailed(if status.is_server_error() {
        let code = status.as_u16();
        format!("the {who} has a problem right now (HTTP {code}{said}); try again in a few minutes.")
    } else {
        format!("HTTP {status}{said}")
    })
}

/// What the body of a refusal says, as one short line: its text, or the
/// message in its JSON. `None` for a web page and for JSON without one.
fn error_message(body: &str) -> Option<String> {
    let text = match serde_json::from_str::<serde_json::Value>(body) {
        Ok(data) => ["error", "message", "reason"]
            .iter()
            .find_map(|key| data.get(key)?.as_str().map(str::to_string))?,
        Err(_) => body.to_string(),
    };
    one_line(&text).filter(|line| !line.contains('<'))
}

/// The HTTP origin of a hub or hive address, as hivectl's `HubHTTPBase`
/// derives it: `wss://` becomes `https://`, a trailing `/contribute` is
/// dropped. Only HTTPS is accepted: a hub's list is never read without
/// encryption. A hive's own address is a [`HiveAddress`].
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
    block_on(HttpClient::new(http_base(address)?, None)?, call)
}

/// [`block_on_http`] for a hive's own address, which may be without
/// encryption. No login is sent.
pub fn block_on_hive<T, F, Fut>(address: &str, call: F) -> Result<T, HiveError>
where
    T: Send + 'static,
    F: FnOnce(HttpClient) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<T, HiveError>>,
{
    block_on(HttpClient::for_hive(&HiveAddress::parse(address)?)?, call)
}

fn block_on<T, F, Fut>(client: HttpClient, call: F) -> Result<T, HiveError>
where
    T: Send + 'static,
    F: FnOnce(HttpClient) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<T, HiveError>>,
{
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
            id: text(entry, "id"),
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

// Filling in descriptions from hive owners and GitHub lives next door, in
// `crate::hive::descriptions`.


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
        note: text("note"),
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

    // The request paths below run against a plain-HTTP server on loopback.
    // `HttpClient::new` only takes HTTPS, so these tests build the client
    // from the same `build_client` transport (no redirects followed) and
    // point it at the local server directly.

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Not shaped like a credential, so the test logs pass the scan.
    const JOIN_SECRET: &str = "join-placeholder";

    /// One canned reply: status, extra header lines (each ending in CRLF)
    /// and body.
    struct Reply {
        status: u16,
        headers: &'static str,
        body: String,
    }

    fn reply(status: u16, body: &str) -> Reply {
        Reply {
            status,
            headers: "",
            body: body.to_string(),
        }
    }

    /// Answer one connection per reply, in order; return the base URL and a
    /// handle yielding the request heads that were received.
    async fn serve(replies: Vec<Reply>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for Reply {
                status,
                headers,
                body,
            } in replies
            {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = stream.read(&mut buf).await.unwrap();
                    assert!(n > 0, "client closed before sending a request");
                    raw.extend_from_slice(&buf[..n]);
                }
                let answer = format!(
                    "HTTP/1.1 {status} X\r\n{headers}content-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(answer.as_bytes()).await.unwrap();
                stream.shutdown().await.unwrap();
                requests.push(String::from_utf8_lossy(&raw).into_owned());
            }
            requests
        });
        (base, server)
    }

    fn local_client(base: &str, auth_token: Option<&str>) -> HttpClient {
        HttpClient {
            client: build_client().unwrap(),
            hub_url: format!("{base}/"),
            auth_token: auth_token.map(str::to_string),
        }
    }

    /// The request line of a received request, e.g. `GET /api/hives HTTP/1.1`.
    fn request_line(request: &str) -> &str {
        request.lines().next().unwrap_or("")
    }

    #[tokio::test]
    async fn a_redirect_is_refused_not_followed() {
        let (base, server) = serve(vec![Reply {
            status: 302,
            headers: "location: https://elsewhere.example/api/registry\r\n",
            body: String::new(),
        }])
        .await;
        let client = local_client(&base, None);
        match client.get_json("/api/registry").await {
            Err(HiveError::RedirectRefused { from, to }) => {
                assert!(from.starts_with(&base), "{from}");
                assert!(from.ends_with("/api/registry"), "{from}");
                assert_eq!(to, "https://elsewhere.example/api/registry");
            }
            other => panic!("expected RedirectRefused, got {other:?}"),
        }
        // Only the one request was made: the redirect was not followed.
        assert_eq!(server.await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_redirect_without_location_is_an_http_error() {
        let (base, server) = serve(vec![reply(301, "")]).await;
        let client = local_client(&base, None);
        match client.get_json("/api/registry").await {
            Err(HiveError::HttpFailed(msg)) => assert!(msg.contains("301"), "{msg}"),
            other => panic!("expected HttpFailed, got {other:?}"),
        }
        server.await.unwrap();
    }

    #[tokio::test]
    async fn get_json_maps_not_found_success_and_server_errors() {
        let (base, server) = serve(vec![
            reply(404, "gone"),
            reply(503, "hub is down"),
            reply(200, r#"{"ok": true}"#),
            reply(200, "not json"),
        ])
        .await;
        let client = local_client(&base, None);

        assert_eq!(client.get_json("/a").await.unwrap(), None);
        match client.get_json("/b").await {
            Err(HiveError::HttpFailed(msg)) => {
                assert!(msg.contains("503"), "{msg}");
                assert!(msg.contains("hub is down"), "{msg}");
            }
            other => panic!("expected HttpFailed, got {other:?}"),
        }
        assert_eq!(
            client.get_json("/c").await.unwrap(),
            Some(serde_json::json!({"ok": true}))
        );
        assert!(matches!(
            client.get_json("/d").await,
            Err(HiveError::JsonParseFailed(_))
        ));

        let requests = server.await.unwrap();
        let lines: Vec<&str> = requests.iter().map(|r| request_line(r)).collect();
        assert_eq!(
            lines,
            vec![
                "GET /a HTTP/1.1",
                "GET /b HTTP/1.1",
                "GET /c HTTP/1.1",
                "GET /d HTTP/1.1"
            ]
        );
        // No token configured, so none is sent.
        assert!(!requests[0].to_ascii_lowercase().contains("authorization"));
    }

    #[tokio::test]
    async fn get_json_reports_an_unreachable_hub() {
        // Bind, then drop, so nothing is listening on the port.
        let base = {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        let client = local_client(&base, None);
        assert!(matches!(
            client.get_json("/api/registry").await,
            Err(HiveError::HttpFailed(_))
        ));
    }

    #[tokio::test]
    async fn hubs_hives_reads_the_registry() {
        let registry = serde_json::json!({"hives": [
            {"projectName": "Forager", "name": "forager", "org": "hivecommons",
             "dashboardUrl": "https://forager.example", "actionableIssues": 3, "actionablePRs": 2}
        ]});
        let (base, server) = serve(vec![reply(200, &registry.to_string())]).await;
        let hives = local_client(&base, None).hubs_hives().await.unwrap();
        assert_eq!(hives.len(), 1);
        assert_eq!(hives[0].name, "forager");
        assert_eq!(
            hives[0].hub_url.as_deref(),
            Some("wss://forager.example/contribute")
        );
        assert_eq!(hives[0].open_work, Some(5));
        let requests = server.await.unwrap();
        assert_eq!(request_line(&requests[0]), "GET /api/registry HTTP/1.1");
    }

    #[tokio::test]
    async fn hubs_hives_falls_back_to_the_older_hive_list() {
        let listing = serde_json::json!({"hives": [
            {"project_name": "Old Hub Hive", "hub_url": "https://old.example"}
        ]});
        let (base, server) = serve(vec![reply(404, ""), reply(200, &listing.to_string())]).await;
        let hives = local_client(&base, None).hubs_hives().await.unwrap();
        assert_eq!(hives.len(), 1);
        assert_eq!(hives[0].name, "old-hub-hive");
        let requests = server.await.unwrap();
        let lines: Vec<&str> = requests.iter().map(|r| request_line(r)).collect();
        assert_eq!(
            lines,
            vec!["GET /api/registry HTTP/1.1", "GET /api/hives HTTP/1.1"]
        );
    }

    #[tokio::test]
    async fn hubs_hives_fails_when_neither_list_is_served() {
        let (base, server) = serve(vec![reply(404, ""), reply(404, "")]).await;
        match local_client(&base, None).hubs_hives().await {
            Err(HiveError::HttpFailed(msg)) => {
                assert!(msg.contains("/api/registry"), "{msg}");
                assert!(msg.contains("/api/hives"), "{msg}");
            }
            other => panic!("expected HttpFailed, got {other:?}"),
        }
        assert_eq!(server.await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn check_model_reads_allowed_and_denied_answers() {
        let allowed_answer = include_str!("../../tests/hive_fixtures/model_check_allowed.json");
        let denied_answer = include_str!("../../tests/hive_fixtures/model_check_denied.json");
        let flat_denial = serde_json::json!({
            "allowed": false, "reason": "Model not in accepted list",
            "accepted_models": ["claude-opus-*"], "accepted_models_are_patterns": true,
            "min_reasoning_effort": "high"
        });
        let (base, server) = serve(vec![
            reply(200, allowed_answer),
            reply(200, denied_answer),
            reply(200, &flat_denial.to_string()),
        ])
        .await;
        let client = local_client(&base, None);

        let allowed = client
            .check_model("claude", "claude-opus-5-5", "high")
            .await
            .unwrap();
        assert!(allowed.allowed);
        assert!(allowed.accepted_models.is_empty());

        // The fixture wraps its answer in an envelope; anything that does not
        // say `allowed: true` at the top level is a denial.
        let denied = client.check_model("claude", "gpt-x", "low").await.unwrap();
        assert!(!denied.allowed);

        let refused = client
            .check_model("claude", "claude-haiku", "low")
            .await
            .unwrap();
        assert!(!refused.allowed);
        assert_eq!(
            refused.reason.as_deref(),
            Some("Model not in accepted list")
        );
        assert_eq!(refused.accepted_models, vec!["claude-opus-*".to_string()]);
        assert!(refused.accepted_models_are_patterns);
        assert_eq!(refused.min_effort.as_deref(), Some("high"));

        let requests = server.await.unwrap();
        assert_eq!(
            request_line(&requests[0]),
            "GET /api/contribute/check?backend=claude&model=claude-opus-5-5&effort=high HTTP/1.1"
        );
    }

    #[tokio::test]
    async fn check_model_surfaces_errors() {
        let (base, server) = serve(vec![
            reply(500, "boom"),
            reply(200, "<html>"),
            Reply {
                status: 307,
                headers: "location: https://elsewhere.example/check\r\n",
                body: String::new(),
            },
        ])
        .await;
        let client = local_client(&base, None);
        match client.check_model("claude", "m", "low").await {
            Err(HiveError::HttpFailed(msg)) => {
                assert!(msg.contains("500") && msg.contains("boom"), "{msg}")
            }
            other => panic!("expected HttpFailed, got {other:?}"),
        }
        assert!(matches!(
            client.check_model("claude", "m", "low").await,
            Err(HiveError::JsonParseFailed(_))
        ));
        assert!(matches!(
            client.check_model("claude", "m", "low").await,
            Err(HiveError::RedirectRefused { .. })
        ));
        server.await.unwrap();
    }

    /// What a server or proxy sends with a server error.
    const ERROR_PAGE: &str =
        "<html>\r\n<head><title>500 Internal Server Error</title></head>\r\n<body>nginx</body></html>";

    #[tokio::test]
    async fn a_server_error_is_one_plain_sentence_without_the_page_sent_with_it() {
        let (base, server) = serve(vec![
            reply(500, ERROR_PAGE),
            reply(502, ERROR_PAGE),
            reply(503, ERROR_PAGE),
            reply(504, ERROR_PAGE),
        ])
        .await;
        let client = local_client(&base, Some(JOIN_SECRET));
        let said = [
            client.check_model("claude", "m", "low").await.unwrap_err(),
            client.hive_api_version().await.unwrap_err(),
            client.hubs_hives().await.unwrap_err(),
            client.join("forager").await.unwrap_err(),
        ]
        .map(|error| error.to_string());
        assert_eq!(
            said,
            [
                "the hive has a problem right now (HTTP 500); try again in a few minutes.",
                "the hive has a problem right now (HTTP 502); try again in a few minutes.",
                "the hub has a problem right now (HTTP 503); try again in a few minutes.",
                "the hub has a problem right now (HTTP 504); try again in a few minutes.",
            ]
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn the_message_in_a_refusal_is_kept_and_nothing_else_of_its_body() {
        let answers = [
            (403, "not a\nmember\n", "HTTP 403 Forbidden: not a member"),
            (
                400,
                r#"{"error":"unknown backend","code":7}"#,
                "HTTP 400 Bad Request: unknown backend",
            ),
            (429, "{}", "HTTP 429 Too Many Requests"),
            (403, ERROR_PAGE, "HTTP 403 Forbidden"),
            (
                503,
                r#"{"error":"restarting"}"#,
                "the hive has a problem right now (HTTP 503: restarting); try again in a few minutes.",
            ),
        ];
        let replies = answers.iter().map(|(status, body, _)| reply(*status, body));
        let (base, server) = serve(replies.collect()).await;
        let client = local_client(&base, None);
        for (_, _, said) in answers {
            let error = client.check_model("claude", "m", "low").await.unwrap_err();
            assert_eq!(error.to_string(), said);
        }
        server.await.unwrap();
    }

    #[tokio::test]
    async fn check_models_asks_together_and_leaves_out_what_is_not_answered() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        // Answers nothing until every question is in, so questions asked one
        // after the other would all go unanswered.
        let server = tokio::spawn(async move {
            let mut asked = Vec::new();
            while asked.len() < 4 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = stream.read(&mut buf).await.unwrap();
                    assert!(n > 0, "client closed before sending a request");
                    raw.extend_from_slice(&buf[..n]);
                }
                asked.push((String::from_utf8_lossy(&raw).into_owned(), stream));
            }
            let mut unanswered = Vec::new();
            for (request, mut stream) in asked {
                let (status, body) = match request_line(&request) {
                    line if line.contains("model=taken&") => (200, r#"{"allowed":true}"#),
                    line if line.contains("model=refused&") => (200, r#"{"allowed":false}"#),
                    line if line.contains("model=limited&") => (429, "{}"),
                    _ => {
                        unanswered.push(stream);
                        continue;
                    }
                };
                let answer = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(answer.as_bytes()).await.unwrap();
                stream.shutdown().await.unwrap();
            }
            unanswered
        });

        let models = ["silent", "refused", "taken", "limited"].map(str::to_string);
        let accepted = local_client(&base, None)
            .check_models("claude", &models, "max", Duration::from_secs(2))
            .await;
        assert_eq!(accepted, [None, Some(false), Some(true), None]);
        // The question left open was cut off by the limit, not by the server.
        assert_eq!(server.await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn hive_api_version_reads_present_absent_and_odd_fields() {
        let (base, server) = serve(vec![
            reply(200, r#"{"api_version": "2"}"#),
            reply(200, r#"{"status": "ok"}"#),
            reply(200, r#"{"api_version": 2}"#),
        ])
        .await;
        let client = local_client(&base, None);
        assert_eq!(
            client.hive_api_version().await.unwrap().as_deref(),
            Some("2")
        );
        assert_eq!(client.hive_api_version().await.unwrap(), None);
        // A non-string version is treated as absent, not as an error.
        assert_eq!(client.hive_api_version().await.unwrap(), None);
        let requests = server.await.unwrap();
        assert_eq!(
            request_line(&requests[0]),
            "GET /api/contribute/status HTTP/1.1"
        );
    }

    #[tokio::test]
    async fn hive_api_version_surfaces_errors() {
        let (base, server) = serve(vec![
            reply(502, "bad gateway"),
            reply(200, "not json"),
            Reply {
                status: 308,
                headers: "location: https://elsewhere.example/status\r\n",
                body: String::new(),
            },
        ])
        .await;
        let client = local_client(&base, None);
        match client.hive_api_version().await {
            Err(HiveError::HttpFailed(msg)) => assert!(msg.contains("502"), "{msg}"),
            other => panic!("expected HttpFailed, got {other:?}"),
        }
        assert!(matches!(
            client.hive_api_version().await,
            Err(HiveError::JsonParseFailed(_))
        ));
        assert!(matches!(
            client.hive_api_version().await,
            Err(HiveError::RedirectRefused { .. })
        ));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_hive_is_asked_about_itself_without_a_login() {
        let body = r#"{"api_version":"1.4","actionable_items":5,"description":"Bees at\n home"}"#;
        let (base, server) = serve(vec![
            reply(200, body),
            reply(200, r#"{"api_version":"1.4"}"#),
            reply(200, r#"{"status":"ok"}"#),
            reply(200, "<html></html>"),
            reply(404, ""),
            reply(503, "<html></html>"),
            reply(403, "not a\nmember\n"),
            Reply { status: 302, headers: "location: https://elsewhere.example/\r\n", body: String::new() },
        ])
        .await;
        let client = HttpClient::for_hive(&HiveAddress::parse(&base).unwrap()).unwrap();
        let known = HiveStatus { open_work: Some(5), description: Some("Bees at home".into()) };
        assert_eq!(client.hive_status().await.unwrap(), known);
        let unknown = HiveStatus { open_work: None, description: None };
        assert_eq!(client.hive_status().await.unwrap(), unknown);
        for said in [
            "What answers at that address is not a hive.",
            "What answers at that address is not a hive.",
            "What answers at that address is not a hive.",
            "the hive has a problem right now (HTTP 503); try again in a few minutes.",
            "HTTP 403 Forbidden: not a member",
            "That address sends Forager on to another one, which it does not follow. Ask the hive's owner for the address to use.",
        ] {
            assert_eq!(client.hive_status().await.unwrap_err().to_string(), said);
        }
        for request in server.await.unwrap() {
            assert_eq!(request_line(&request), "GET /api/contribute/status HTTP/1.1");
            assert!(!request.to_lowercase().contains("authorization"));
        }
        let gone = client.hive_status().await.unwrap_err().to_string();
        assert!(gone.starts_with("Forager could not connect to that address."), "{gone}");
    }

    #[tokio::test]
    async fn a_hive_without_encryption_is_asked_about_a_model() {
        let (base, server) = serve(vec![reply(200, r#"{"allowed":true}"#)]).await;
        let address = base.replacen("http", "ws", 1) + "/contribute";
        let asked = tokio::task::spawn_blocking(move || {
            block_on_hive(&address, |client| async move { client.check_model("claude", "m", "low").await })
        });
        assert!(asked.await.unwrap().unwrap().allowed);
        assert!(request_line(&server.await.unwrap()[0]).starts_with("GET /api/contribute/check?"));
        // A hub's list is still read with encryption only.
        assert!(block_on_http(&base, |client| async move { client.hubs_hives().await }).is_err());
    }

    #[tokio::test]
    async fn join_returns_a_hive_ref_and_sends_the_token() {
        let (base, server) = serve(vec![
            reply(200, r#"{"description": "Desktop app", "open_work": 7}"#),
            reply(200, r#"{}"#),
        ])
        .await;
        let client = local_client(&base, Some(JOIN_SECRET));

        let joined = client.join("forager").await.unwrap();
        assert_eq!(joined.hub_url, format!("{base}/"));
        assert_eq!(joined.hive_name, "forager");
        assert_eq!(joined.description.as_deref(), Some("Desktop app"));
        assert_eq!(joined.open_work_count, 7);

        let bare = client.join("other").await.unwrap();
        assert_eq!(bare.description, None);
        assert_eq!(bare.open_work_count, 0);

        let requests = server.await.unwrap();
        assert_eq!(
            request_line(&requests[0]),
            "POST /api/hives/forager/join HTTP/1.1"
        );
        // Check the header without printing the request: it carries the token.
        let expected = format!("authorization: bearer {JOIN_SECRET}\r\n");
        let head = requests[0].to_ascii_lowercase();
        assert!(
            head.contains(&expected),
            "the join request did not carry the bearer token"
        );
        assert_eq!(
            head.matches("authorization:").count(),
            1,
            "one authorization header"
        );
    }

    #[tokio::test]
    async fn join_needs_a_token_and_surfaces_failures() {
        // Without a token nothing is sent at all.
        let unauthenticated = local_client("http://127.0.0.1:9", None);
        match unauthenticated.join("forager").await {
            Err(HiveError::HttpFailed(msg)) => {
                assert!(msg.contains("authentication required"), "{msg}")
            }
            other => panic!("expected HttpFailed, got {other:?}"),
        }

        let (base, server) = serve(vec![
            reply(403, "not a member"),
            reply(200, "not json"),
            Reply {
                status: 302,
                headers: "location: https://elsewhere.example/login\r\n",
                body: String::new(),
            },
        ])
        .await;
        let client = local_client(&base, Some(JOIN_SECRET));
        match client.join("forager").await {
            Err(HiveError::HttpFailed(msg)) => {
                assert!(msg.contains("403") && msg.contains("not a member"), "{msg}")
            }
            Err(_) => panic!("expected HttpFailed"),
            Ok(_) => panic!("expected a failure"),
        }
        assert!(matches!(
            client.join("forager").await,
            Err(HiveError::JsonParseFailed(_))
        ));
        assert!(matches!(
            client.join("forager").await,
            Err(HiveError::RedirectRefused { .. })
        ));
        server.await.unwrap();
    }
}
