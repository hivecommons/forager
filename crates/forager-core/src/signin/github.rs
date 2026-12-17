//! GitHub device authorization. Only the user code is exposed to the window.

use reqwest::{redirect::Policy, Client};
use serde::{de::DeserializeOwned, Deserialize};
use std::time::Duration;
use tokio::time::{sleep, timeout_at, Instant};

const DEVICE_CODE_ENDPOINT: &str = "https://github.com/login/device/code";
const ACCESS_TOKEN_ENDPOINT: &str = "https://github.com/login/oauth/access_token";
pub const VERIFICATION_URL: &str = "https://github.com/login/device";
const SCOPES: &str = "repo read:org workflow";
const GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const RESPONSE_ERROR: &str = "GitHub did not return a valid sign-in response.";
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
    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "Could not initialize GitHub sign-in.")?;

    let started = Instant::now();
    let authorization: DeviceAuthorization = post(
        &client,
        DEVICE_CODE_ENDPOINT,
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
        poll_token(&client, client_id, authorization),
    )
    .await
    .map_err(|_| EXPIRED)?
}

async fn poll_token(
    client: &Client,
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
        let reply: TokenResponse = post(client, ACCESS_TOKEN_ENDPOINT, &params).await?;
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
        .map_err(|_| "Could not reach GitHub for sign-in.")?;
    // OAuth polling errors can carry a non-success status with a JSON body.
    if response.status().is_redirection() || response.status().is_server_error() {
        return Err(RESPONSE_ERROR);
    }
    response.json().await.map_err(|_| RESPONSE_ERROR)
}
