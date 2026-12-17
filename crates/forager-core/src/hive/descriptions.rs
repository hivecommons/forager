//! Filling in hive descriptions: the owner's own, then the repository's
//! from GitHub without sign-in.

use crate::hive::HiveListing;
use crate::hive::http::{http_base, one_line};
use std::time::Duration;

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
    let mut wanted: Vec<&'a mut HiveListing> = listings
        .into_iter()
        .filter(|l| l.description.is_none())
        .collect();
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
                    (
                        index,
                        describe(&client, base.as_deref(), repository.as_deref()).await,
                    )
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
async fn fetch_description(
    client: &reqwest::Client,
    url: &str,
    headers: &[(&str, &str)],
) -> Option<String> {
    let mut request = client.get(url);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = request.send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let value: serde_json::Value = response.json().await.ok()?;
    value
        .get("description")
        .and_then(|v| v.as_str())
        .and_then(one_line)
}

/// Whether `name` is a GitHub `owner/repo` that is safe to put in an API path.
pub fn is_repository_name(name: &str) -> bool {
    let mut parts = name.split('/');
    let part_ok = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
    };
    part_ok(parts.next()) && part_ok(parts.next()) && parts.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
