//! Which skin Forager wears now: the chosen one, or that of the hive it works
//! for, which is asked for and kept while Forager runs.

use super::{MOST_BYTES, NORMAL, OF_THE_HIVE, Skin};
use crate::hive::address::HiveAddress;
use crate::state::ForagerState;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a hive has to answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(10);
/// How long a page waits for a hive that has not been asked before. It is
/// drawn in Forager's own look after that, and the next one has the skin.
const PAGE_WAITS: Duration = Duration::from_millis(1500);
/// How long a hive's answer, or its silence, is kept before it is asked again.
const KEPT: Duration = Duration::from_secs(300);
/// The skins of the hives asked so far, by address.
#[derive(Clone, Default)]
pub struct Wearing(Arc<Mutex<HashMap<String, Asked>>>);

#[derive(Clone)]
struct Asked {
    at: Instant,
    /// The stylesheet for the hive's skin, empty for none.
    stylesheet: String,
}

impl Wearing {
    /// The stylesheet to put over Forager's own look, empty for that look.
    pub async fn stylesheet(&self, state: Option<&ForagerState>) -> String {
        let Some(state) = state else {
            return String::new();
        };
        match state.skin.as_deref() {
            None | Some(OF_THE_HIVE) => {}
            Some(NORMAL) => return String::new(),
            Some(name) => {
                return Skin::built_in(name).map(|skin| skin.stylesheet()).unwrap_or_default();
            }
        }
        // A hive whose unencrypted address was not accepted is not asked.
        let hive = state.hive.as_ref().filter(|_| !state.http_unaccepted);
        let Some(address) = hive.and_then(|hive| HiveAddress::parse(&hive.hub_url).ok()) else {
            return String::new();
        };
        self.of_the_hive(address.base()).await
    }

    async fn of_the_hive(&self, base: String) -> String {
        let kept = self.0.lock().unwrap().get(&base).cloned();
        if let Some(kept) = &kept
            && kept.at.elapsed() < KEPT
        {
            return kept.stylesheet.clone();
        }
        // Said now, so that the pages opened meanwhile do not ask too.
        let before = kept.map(|kept| kept.stylesheet);
        self.keep(&base, before.clone().unwrap_or_default());
        let this = self.clone();
        let asking = tokio::spawn(async move {
            // A hive that does not answer keeps the skin it had.
            let answer = ask(&base).await;
            if let Some(stylesheet) = &answer {
                this.keep(&base, stylesheet.clone());
            }
            answer
        });
        match before {
            Some(before) => before,
            None => match tokio::time::timeout(PAGE_WAITS, asking).await {
                Ok(Ok(Some(stylesheet))) => stylesheet,
                _ => String::new(),
            },
        }
    }

    fn keep(&self, base: &str, stylesheet: String) {
        let asked = Asked { at: Instant::now(), stylesheet };
        self.0.lock().unwrap().insert(base.to_string(), asked);
    }
}

/// The stylesheet for the skin of the hive at `base`, empty when it has none
/// that can be used, or None when it did not answer. It is asked for what it
/// shows everybody: without a login and without anything about the contributor.
async fn ask(base: &str) -> Option<String> {
    let client = reqwest::Client::builder()
        .timeout(ANSWER_LIMIT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("forager")
        .build()
        .ok()?;
    let mut response = client.get(format!("{base}/api/theme.css")).send().await.ok()?;
    if !response.status().is_success() {
        // An older hive without skins, or one that refuses.
        return response.status().is_client_error().then(String::new);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        body.extend_from_slice(&chunk);
        if body.len() > MOST_BYTES {
            return Some(String::new());
        }
    }
    let text = String::from_utf8_lossy(&body);
    Some(of_answer(&text))
}

fn of_answer(text: &str) -> String {
    // What a hive sends when nobody chose a skin for it. Forager has that look
    // already, and in the light scheme a better one than the hive derives.
    let none = Skin::read(include_str!("themes/hive-dark.css"));
    let skin = Skin::read(text).filter(|skin| none.as_ref() != Some(skin));
    skin.map(|skin| skin.stylesheet()).unwrap_or_default()
}

#[cfg(test)]
#[path = "wearing_tests.rs"]
mod tests;
