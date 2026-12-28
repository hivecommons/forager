//! What OpenRouter says is left of the credit limit of an API key, asked with
//! that key. hive reads no usage for OpenRouter, so this is the one bound in
//! money that Forager can see.

use crate::keys::Secret;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The AI tool whose key this is asked of.
pub const TOOL: &str = "openrouter";

const KEY_URL: &str = "https://openrouter.ai/api/v1/key";

/// Short, since a start and the saving of a key wait for the answer.
const TIMEOUT: Duration = Duration::from_secs(5);

/// The credit limit of a key.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeyCredit {
    /// What is left of the limit, in whole US cents. `None` when the key has
    /// no limit.
    pub cents_left: Option<u64>,
}

impl KeyCredit {
    pub fn is_spent(self) -> bool {
        self.cents_left == Some(0)
    }
}

/// Ask OpenRouter about `key`. `None` when it cannot be read. Blocks.
pub fn key_credit(key: &Secret) -> Option<KeyCredit> {
    let url = KEY_URL.to_string();
    let key = key.clone();
    // A thread of its own, as in `http::block_on_http`: a runtime cannot be
    // started on a thread that belongs to one.
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())
            .and_then(|runtime| runtime.block_on(ask(&url, &key)))
    })
    .join()
    .unwrap_or_else(|_| Err("the request thread failed".to_string()))
    // No message here has the key.
    .inspect_err(|e| tracing::warn!("cannot read the limit of the OpenRouter key: {e}"))
    .ok()
}

async fn ask(url: &str, key: &Secret) -> Result<KeyCredit, String> {
    let response = super::http::build_client()
        .map_err(|e| e.to_string())?
        .get(url)
        .timeout(TIMEOUT)
        .header(reqwest::header::USER_AGENT, "forager")
        .bearer_auth(key.reveal())
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let answer = response.json().await.map_err(|e| e.to_string())?;
    read(&answer).ok_or_else(|| "the answer has no limit in it".to_string())
}

/// `data.limit` is null for a key without a limit. An answer that lacks what is
/// asked for says nothing, rather than that there is no limit.
fn read(answer: &serde_json::Value) -> Option<KeyCredit> {
    let data = answer.get("data")?;
    if data.get("limit")?.is_null() {
        return Some(KeyCredit { cents_left: None });
    }
    let dollars = data.get("limit_remaining")?.as_f64()?;
    // The small addition keeps 0.29 at 29 cents.
    let cents = (dollars.max(0.0) * 100.0 + 1e-6).floor() as u64;
    Some(KeyCredit {
        cents_left: Some(cents),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn the_limit_is_read_in_cents() {
        let capped = |remaining: serde_json::Value| {
            read(&json!({"data": {"limit": 10, "limit_remaining": remaining}}))
        };
        assert_eq!(capped(json!(4.2)).unwrap().cents_left, Some(420));
        assert_eq!(capped(json!(0.29)).unwrap().cents_left, Some(29));
        assert!(capped(json!(0)).unwrap().is_spent());
        assert!(capped(json!(-1.5)).unwrap().is_spent());
        assert!(capped(json!(0.004)).unwrap().is_spent());
        assert_eq!(capped(json!(null)), None);
    }

    #[test]
    fn a_key_without_a_limit_is_told_from_an_answer_without_one() {
        let uncapped = json!({"data": {"limit": null, "limit_remaining": null}});
        assert_eq!(read(&uncapped), Some(KeyCredit { cents_left: None }));
        assert_eq!(read(&json!({"data": {}})), None);
        assert_eq!(read(&json!({"error": {"code": 401}})), None);
    }

    /// Answer one request with `head` and `body`; return what was asked.
    async fn serve_once(
        head: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/v1/key", listener.local_addr().unwrap());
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
                "HTTP/1.1 {head}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).await.unwrap();
            stream.shutdown().await.unwrap();
            String::from_utf8_lossy(&raw).into_owned()
        });
        (url, server)
    }

    #[tokio::test]
    async fn the_key_is_asked_about_with_the_key() {
        let body = r#"{"data":{"limit":5,"limit_remaining":1.5}}"#;
        let (url, server) = serve_once("200 OK", body).await;
        let credit = ask(&url, &Secret::new("made-up")).await.unwrap();
        assert_eq!(credit.cents_left, Some(150));
        let asked = server.await.unwrap();
        assert!(asked.starts_with("GET /api/v1/key "));
        assert!(asked
            .to_lowercase()
            .contains("authorization: bearer made-up\r\n"));
    }

    #[tokio::test]
    async fn a_refusal_and_a_redirect_give_no_limit() {
        for head in [
            "401 Unauthorized",
            "302 Found\r\nlocation: http://127.0.0.1:1/",
        ] {
            let (url, server) = serve_once(head, "{}").await;
            let refused = ask(&url, &Secret::new("made-up")).await.unwrap_err();
            assert_eq!(refused, format!("HTTP {}", &head[..3]));
            server.await.unwrap();
        }
    }
}
