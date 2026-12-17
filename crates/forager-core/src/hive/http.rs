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

    /// List hives on the hub.
    pub async fn hubs_hives(&self) -> Result<Vec<HiveListing>, HiveError> {
        let response = self
            .request(reqwest::Method::GET, "/api/hives")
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

        let value: serde_json::Value = response
            .json()
            .await
            .map_err(|e| HiveError::JsonParseFailed(e.to_string()))?;

        let hives = value
            .get("hives")
            .and_then(|v| v.as_array())
            .ok_or_else(|| HiveError::JsonParseFailed("no hives array".to_string()))?;

        let mut listings = Vec::new();
        for hive in hives {
            let name = hive
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or_else(|| HiveError::JsonParseFailed("hive missing name".to_string()))?
                .to_string();

            let description = hive.get("description").and_then(|v| v.as_str()).map(|s| s.to_string());

            let open_work = hive
                .get("open_work")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;

            let hub_url = hive.get("hub_url").and_then(|v| v.as_str()).map(|s| s.to_string());

            listings.push(HiveListing {
                name,
                description,
                open_work,
                hub_url,
            });
        }

        Ok(listings)
    }

    /// Check model admission for a hive.
    pub async fn check_model(
        &self,
        hive: &str,
        tool: &str,
        model: &str,
        effort: &str,
    ) -> Result<Admission, HiveError> {
        let response = self
            .request(reqwest::Method::GET, &format!("/api/hives/{}/contribute/check", hive))
            .query(&[
                ("tool", tool),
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

        let allowed = data.get("allowed").and_then(|v| v.as_bool()).unwrap_or(false);
        let reason = data.get("reason").and_then(|v| v.as_str()).map(|s| s.to_string());
        let accepted_models = data
            .get("accepted_models")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default();
        let min_effort = data.get("min_effort").and_then(|v| v.as_str()).map(|s| s.to_string());

        Ok(Admission {
            allowed,
            reason,
            accepted_models,
            min_effort,
        })
    }

    /// Get contribute status for a hive.
    pub async fn contribute_status(&self, hive: &str) -> Result<serde_json::Value, HiveError> {
        let response = self
            .request(reqwest::Method::GET, &format!("/api/hives/{}/contribute/status", hive))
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

        response
            .json()
            .await
            .map_err(|e| HiveError::JsonParseFailed(e.to_string()))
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
}
