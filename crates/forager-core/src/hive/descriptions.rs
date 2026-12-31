//! Filling in hive descriptions: the owner's own, then the repository's
//! from GitHub without sign-in, read once and kept on disk so loading the
//! hive list does not exhaust GitHub's unauthenticated call limit. The hive
//! list does not wait for them: it has the kept ones, and the others follow.

use crate::hive::HiveListing;
use crate::hive::http::{http_base, one_line};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The GitHub API Forager reads repository descriptions from.
const GITHUB_API: &str = "https://api.github.com";

/// How long one description lookup may take before it counts as none.
const DESCRIPTION_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a looked-up description is used without asking again, in
/// seconds: 30 days. Long, because a repository's description rarely
/// changes, and each load of the hive list would otherwise ask GitHub
/// about every hive again (issue #93).
const DESCRIPTION_LIFETIME: u64 = 30 * 24 * 60 * 60;

/// The calls GitHub allows one address without sign-in in an hour.
const GITHUB_UNAUTHENTICATED_LIMIT: u64 = 60;

/// Calls kept back from that limit for Forager's other unauthenticated
/// GitHub reads, such as the release check, so one hive list load never
/// takes the whole hour's budget.
const GITHUB_RESERVE: u64 = 10;

/// The length of GitHub's rate-limit window, in seconds.
const GITHUB_WINDOW: u64 = 60 * 60;

/// Fill in the kept description of each listing that has none. Nobody is
/// asked, so a list of hives is there at once.
pub fn fill_descriptions<'a>(listings: impl IntoIterator<Item = &'a mut HiveListing>) {
    fill_kept(DescriptionStore::open(cache_path()), listings);
}

/// [`fill_descriptions`] from `store`.
fn fill_kept<'a>(store: DescriptionStore, listings: impl IntoIterator<Item = &'a mut HiveListing>) {
    let now = unix_now();
    for listing in listings {
        if let (None, Some(repository)) = (&listing.description, &listing.repository) {
            listing.description = store.cached(repository, now).flatten();
        }
    }
}

/// Look up a description for each listing that has none of its own, in this
/// order:
///
/// 1. the description the hive's owner set, from the hive's own
///    `GET /api/contribute/status`;
/// 2. the primary repository's GitHub description, from
///    `GET https://api.github.com/repos/<owner>/<repo>` without sign-in —
///    read once, then kept on disk for a long time, and not asked for at
///    all once GitHub's unauthenticated limit is reached.
///
/// `found` gets the listing's place in `listings` and the description, each as
/// soon as it is there, so a hive that does not answer holds up no other. A
/// failed, refused or empty answer counts as no description, and `found` is
/// not called; the window then shows the project name and repository. The
/// lookups run at the same time, each with a short timeout.
pub fn look_up_descriptions(
    listings: &[HiveListing],
    found: impl FnMut(usize, String) + Send + 'static,
) {
    let store = DescriptionStore::open(cache_path());
    look_up_from(store, GITHUB_API, listings, found);
}

/// Where the description cache lives.
fn cache_path() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("forager")
        .join("descriptions.json")
}

/// Look up descriptions as [`look_up_descriptions`] does, reading and writing
/// `store` and reading GitHub at `github_api`.
fn look_up_from(
    mut store: DescriptionStore,
    github_api: &str,
    listings: &[HiveListing],
    mut found: impl FnMut(usize, String) + Send + 'static,
) {
    let now = unix_now();
    let mut lookups: Vec<Lookup> = Vec::new();
    for (index, listing) in listings.iter().enumerate() {
        let repository = listing.repository.clone().filter(|r| is_repository_name(r));
        let cached = repository
            .as_deref()
            .and_then(|repository| store.cached(repository, now));
        // The hub gave it, unless it is the one `fill_descriptions` filled in.
        if listing.description.is_some() && cached.as_ref() != Some(&listing.description) {
            continue;
        }
        lookups.push(Lookup {
            index,
            base: listing.hub_url.as_deref().and_then(|h| http_base(h).ok()),
            cached,
            repository,
        });
    }
    if lookups.is_empty() {
        return;
    }

    let budget = store.github_limit(now);
    let github_api = github_api.to_string();
    let looked_up = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        let client = reqwest::Client::builder()
            .timeout(DESCRIPTION_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("forager")
            .build()
            .ok()?;
        let budget = Arc::new(Mutex::new(Budget::new(budget)));
        let budget_for_tasks = budget.clone();
        let answers = runtime.block_on(async move {
            let mut tasks = tokio::task::JoinSet::new();
            for lookup in lookups {
                let client = client.clone();
                let github_api = github_api.clone();
                let budget = budget_for_tasks.clone();
                tasks.spawn(async move { describe(&client, &github_api, &lookup, &budget).await });
            }
            let mut answers = Vec::new();
            while let Some(result) = tasks.join_next().await {
                if let Ok(mut answer) = result {
                    if let Some(description) = answer.description.take() {
                        found(answer.index, description);
                    }
                    answers.push(answer);
                }
            }
            answers
        });
        let budget = budget.lock().unwrap().limit;
        Some((answers, budget))
    })
    .join()
    .ok()
    .flatten();

    if let Some((answers, budget)) = looked_up {
        store.note_github(budget);
        for answer in answers {
            if let Some((repository, Answer::Served(description))) = answer.github {
                store.remember(&repository, description, now);
            }
        }
    }
    store.persist();
}

/// One listing whose description is looked up.
struct Lookup {
    /// The listing's place in the list.
    index: usize,
    /// The hive's own contributor hub, to ask the owner first.
    base: Option<String>,
    /// The primary repository, `owner/name`, for GitHub.
    repository: Option<String>,
    /// The repository's cached description, when the cache still answers
    /// for it. `None` means no answer; `Some(None)` means the cached
    /// answer is that there is none.
    cached: Option<Option<String>>,
}

/// What one lookup found.
struct Found {
    /// Which listing the answer is for.
    index: usize,
    /// The description to show, when one was found.
    description: Option<String>,
    /// The repository and its GitHub answer, when GitHub was asked: worth
    /// keeping, so the next load does not have to ask again.
    github: Option<(String, Answer)>,
}

/// A GitHub answer about a repository's description.
enum Answer {
    /// GitHub answered: the description it gave, if any.
    Served(Option<String>),
    /// The request failed; nothing was learned.
    Unavailable,
}

/// One hive's description: the owner's, then the repository's, read from
/// the cache before GitHub is asked.
async fn describe(
    client: &reqwest::Client,
    github_api: &str,
    lookup: &Lookup,
    budget: &Mutex<Budget>,
) -> Found {
    let mut found = Found {
        index: lookup.index,
        description: None,
        github: None,
    };
    if let Some(base) = &lookup.base {
        let owner = fetch_description(client, &format!("{base}/api/contribute/status")).await;
        if let Some(owner) = owner {
            found.description = Some(owner);
            return found;
        }
    }
    let Some(repository) = &lookup.repository else {
        return found;
    };
    if let Some(cached) = &lookup.cached {
        found.description = cached.clone();
        return found;
    }
    // Stop calling GitHub once the limit is reached, keeping a reserve
    // for Forager's other unauthenticated GitHub reads.
    if !budget.lock().unwrap().take() {
        return found;
    }
    let answer =
        github_description(client, &format!("{github_api}/repos/{repository}"), budget).await;
    if let Answer::Served(description) = &answer {
        found.description = description.clone();
    }
    found.github = Some((repository.clone(), answer));
    found
}

/// The `description` field of the JSON at `url`, as one line, or `None`
/// for any failure, a non-success status or an empty value.
async fn fetch_description(client: &reqwest::Client, url: &str) -> Option<String> {
    let response = client.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let value: serde_json::Value = response.json().await.ok()?;
    value
        .get("description")
        .and_then(|v| v.as_str())
        .and_then(one_line)
}

/// The repository's description from GitHub, and what the answer said
/// about the unauthenticated call limit.
async fn github_description(client: &reqwest::Client, url: &str, budget: &Mutex<Budget>) -> Answer {
    let response = match client
        .get(url)
        .header("accept", "application/vnd.github+json")
        .send()
        .await
    {
        Ok(response) => response,
        Err(_) => {
            budget.lock().unwrap().settle(None);
            return Answer::Unavailable;
        }
    };
    let status = response.status();
    {
        let mut budget = budget.lock().unwrap();
        budget.settle(GithubLimit::from_headers(response.headers()));
        if let Some(until) = rate_limited_until(status, response.headers(), unix_now()) {
            budget.exhaust(until);
        }
    }
    match status.as_u16() {
        200..=299 => {}
        // A missing or private repository (404), or one that is gone (410)
        // or blocked (451): GitHub's answer is that there is nothing to
        // show, and that answer is worth keeping.
        404 | 410 | 451 => return Answer::Served(None),
        // A refusal, a rate limit or a server error says nothing about the
        // repository: not kept, so the next load asks again.
        _ => return Answer::Unavailable,
    }
    match response.json::<serde_json::Value>().await {
        Ok(value) => Answer::Served(
            value
                .get("description")
                .and_then(|v| v.as_str())
                .and_then(one_line),
        ),
        Err(_) => Answer::Unavailable,
    }
}

/// When a rate-limited GitHub answer says calls may be made again, in
/// seconds since the Unix epoch, or `None` when the answer was not
/// rate-limited. GitHub answers 429, or 403 with `retry-after` or no calls
/// left, when a limit is hit.
fn rate_limited_until(
    status: reqwest::StatusCode,
    headers: &reqwest::header::HeaderMap,
    now: u64,
) -> Option<u64> {
    let number = |name: &str| headers.get(name)?.to_str().ok()?.trim().parse::<u64>().ok();
    let retry_after = number("retry-after");
    let spent = number("x-ratelimit-remaining") == Some(0);
    let limited = status == reqwest::StatusCode::TOO_MANY_REQUESTS
        || (status == reqwest::StatusCode::FORBIDDEN && (retry_after.is_some() || spent));
    if !limited {
        return None;
    }
    Some(match (retry_after, number("x-ratelimit-reset")) {
        (Some(after), _) => now + after,
        (None, Some(reset)) if spent => reset,
        _ => now + GITHUB_WINDOW,
    })
}

/// The GitHub call budget shared by the lookups of one load.
///
/// The lookups run at the same time and their answers arrive in any order,
/// so a report from GitHub's headers is merged rather than taken as is: an
/// answer to an earlier request may report more calls left than a later
/// one, and none of them counts the requests still in flight.
struct Budget {
    limit: GithubLimit,
    /// Whether `limit` comes from GitHub's headers in this load, rather
    /// than from the cache file or the documented limit.
    reported: bool,
    /// Calls taken from the budget whose answer has not arrived yet.
    in_flight: u64,
}

impl Budget {
    fn new(limit: GithubLimit) -> Self {
        Budget {
            limit,
            reported: false,
            in_flight: 0,
        }
    }

    /// Take one call from the budget, keeping a reserve for Forager's
    /// other unauthenticated GitHub reads. `false` when none is left.
    fn take(&mut self) -> bool {
        if self.limit.calls_left <= GITHUB_RESERVE {
            return false;
        }
        self.limit.calls_left -= 1;
        self.in_flight += 1;
        true
    }

    /// One call's answer arrived, with what GitHub reported of the limit.
    fn settle(&mut self, reported: Option<GithubLimit>) {
        self.in_flight = self.in_flight.saturating_sub(1);
        let Some(reported) = reported else {
            return;
        };
        // GitHub had not yet counted the calls still in flight.
        let reported = GithubLimit {
            calls_left: reported.calls_left.saturating_sub(self.in_flight),
            resets_at: reported.resets_at,
        };
        if !self.reported || reported.resets_at > self.limit.resets_at {
            // The first report, or one from a newer window.
            self.limit = reported;
            self.reported = true;
        } else if reported.resets_at == self.limit.resets_at {
            // The same window: the fewest calls left is the latest count.
            self.limit.calls_left = self.limit.calls_left.min(reported.calls_left);
        }
        // A report from an older window is out of date.
    }

    /// GitHub refused a call for its rate limit: no calls until `until`.
    fn exhaust(&mut self, until: u64) {
        self.reported = true;
        self.limit.calls_left = 0;
        self.limit.resets_at = self.limit.resets_at.max(until);
    }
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

/// A description Forager looked up, and when.
#[derive(serde::Serialize, serde::Deserialize)]
struct CachedDescription {
    description: Option<String>,
    /// When the answer was read, in seconds since the Unix epoch.
    fetched_at: u64,
}

/// What Forager knows of GitHub's limit on unauthenticated calls.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct GithubLimit {
    /// Calls left in the window.
    calls_left: u64,
    /// When the window opens again, in seconds since the Unix epoch.
    resets_at: u64,
}

impl GithubLimit {
    /// The limit a GitHub answer reports in its rate-limit headers.
    fn from_headers(headers: &reqwest::header::HeaderMap) -> Option<Self> {
        let number = |name: &str| headers.get(name)?.to_str().ok()?.trim().parse::<u64>().ok();
        Some(GithubLimit {
            calls_left: number("x-ratelimit-remaining")?,
            resets_at: number("x-ratelimit-reset")?,
        })
    }
}

/// The cache file: descriptions read before, and the GitHub call budget.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct CacheFile {
    #[serde(default)]
    descriptions: HashMap<String, CachedDescription>,
    #[serde(default)]
    github: Option<GithubLimit>,
}

/// Descriptions Forager has looked up, kept on disk so the next load of
/// the hive list reads them instead of asking again.
struct DescriptionStore {
    path: PathBuf,
    file: CacheFile,
    /// Whether the file on disk is behind and must be written back.
    dirty: bool,
}

impl DescriptionStore {
    /// Open the store at `path`. A missing or unreadable file starts
    /// empty: the cache only saves work, so losing it costs nothing.
    fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let file = std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| serde_json::from_str(&content).ok())
            .unwrap_or_default();
        DescriptionStore {
            path,
            file,
            dirty: false,
        }
    }

    /// The cached answer for `repository`, when it is still fresh enough
    /// to use without asking again.
    fn cached(&self, repository: &str, now: u64) -> Option<Option<String>> {
        let entry = self.file.descriptions.get(repository)?;
        (now.saturating_sub(entry.fetched_at) < DESCRIPTION_LIFETIME)
            .then(|| entry.description.clone())
    }

    /// Keep `repository`'s `description` as read at `now`.
    fn remember(&mut self, repository: &str, description: Option<String>, now: u64) {
        self.file.descriptions.insert(
            repository.to_string(),
            CachedDescription {
                description,
                fetched_at: now,
            },
        );
        self.dirty = true;
    }

    /// The GitHub call budget at `now`, with a new window opened when the
    /// old one has passed.
    fn github_limit(&mut self, now: u64) -> GithubLimit {
        if let Some(limit) = self.file.github
            && now < limit.resets_at
        {
            return limit;
        }
        let limit = GithubLimit {
            calls_left: GITHUB_UNAUTHENTICATED_LIMIT,
            resets_at: now + GITHUB_WINDOW,
        };
        self.file.github = Some(limit);
        self.dirty = true;
        limit
    }

    /// Keep what the last answers said about the GitHub call budget.
    fn note_github(&mut self, limit: GithubLimit) {
        self.file.github = Some(limit);
        self.dirty = true;
    }

    /// Write the store back to disk when it changed. The file is replaced
    /// in one step, so a kill part of the way leaves the old file whole
    /// and the GitHub call budget it records is not forgotten.
    fn persist(&self) {
        if !self.dirty {
            return;
        }
        let Some(parent) = self.path.parent() else {
            return;
        };
        if let Ok(content) = serde_json::to_string_pretty(&self.file) {
            if std::fs::create_dir_all(parent).is_ok() {
                let _ = crate::settings::write_atomically(&self.path, &content);
            }
        }
    }
}

/// Seconds since the Unix epoch.
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// One load of the hive list, waiting for every description.
    fn fill_from<'a>(
        store: DescriptionStore,
        github_api: &str,
        listings: impl IntoIterator<Item = &'a mut HiveListing>,
    ) {
        let mut listings: Vec<&mut HiveListing> = listings.into_iter().collect();
        let asked: Vec<HiveListing> = listings.iter().map(|l| (**l).clone()).collect();
        let (tell, told) = std::sync::mpsc::channel();
        look_up_from(store, github_api, &asked, move |index, description| {
            let _ = tell.send((index, description));
        });
        for (index, description) in told {
            listings[index].description = Some(description);
        }
    }

    /// A listing with no description, joined under `name`, working on
    /// `repository`.
    fn hive(name: &str, repository: &str) -> HiveListing {
        HiveListing {
            name: name.into(),
            repository: Some(repository.into()),
            ..HiveListing::default()
        }
    }

    /// A stand-in GitHub at a local address: it answers every repository
    /// lookup with `description`, counts the lookups it serves, and stops
    /// when a connection arrives with no request on it.
    fn counting_github(description: &str, headers: &[(&str, &str)]) -> (String, Arc<AtomicUsize>) {
        answering_github("200 OK", description, headers)
    }

    /// A stand-in GitHub as [`counting_github`], answering with `status`.
    fn answering_github(
        status: &str,
        description: &str,
        headers: &[(&str, &str)],
    ) -> (String, Arc<AtomicUsize>) {
        let status = status.to_string();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let served = Arc::new(AtomicUsize::new(0));
        let count = served.clone();
        let description = description.to_string();
        let headers: Vec<(String, String)> = headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => raw.extend_from_slice(&buf[..n]),
                    }
                }
                if raw.is_empty() {
                    break; // the shutdown connection: serving is over
                }
                count.fetch_add(1, Ordering::SeqCst);
                let body = format!("{{\"description\":\"{description}\"}}");
                let mut reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n",
                    body.len()
                );
                for (name, value) in &headers {
                    reply.push_str(&format!("{name}: {value}\r\n"));
                }
                reply.push_str("\r\n");
                reply.push_str(&body);
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (url, served)
    }

    /// End the counting server: one connection with no request on it.
    fn stop_counting(url: &str) {
        if let Ok(stream) = TcpStream::connect(url.trim_start_matches("http://")) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    #[test]
    fn a_second_load_reads_the_cache_instead_of_github() {
        let (github, served) = counting_github("Looked up once", &[]);
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("descriptions.json");

        let mut first = vec![
            hive("bees", "hivecommons/bees"),
            hive("wasps", "hivecommons/wasps"),
            hive("hornets", "hivecommons/hornets"),
        ];
        fill_from(DescriptionStore::open(&path), &github, first.iter_mut());
        assert_eq!(
            served.load(Ordering::SeqCst),
            3,
            "the first load looks up each repository"
        );
        assert!(
            first
                .iter()
                .all(|l| l.description.as_deref() == Some("Looked up once"))
        );

        let mut second = vec![
            hive("bees", "hivecommons/bees"),
            hive("wasps", "hivecommons/wasps"),
            hive("hornets", "hivecommons/hornets"),
        ];
        fill_from(DescriptionStore::open(&path), &github, second.iter_mut());
        assert_eq!(
            served.load(Ordering::SeqCst),
            3,
            "the second load reads the cache, not GitHub"
        );
        assert!(
            second
                .iter()
                .all(|l| l.description.as_deref() == Some("Looked up once"))
        );

        stop_counting(&github);
    }

    #[test]
    fn a_write_that_cannot_finish_leaves_the_old_cache_whole() {
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("descriptions.json");
        std::fs::write(&path, "old").unwrap();
        // A directory where the temporary file belongs stops the write
        // before the cache file is touched.
        std::fs::create_dir(crate::settings::with_suffix(&path, ".tmp")).unwrap();

        let mut store = DescriptionStore::open(&path);
        store.remember("hivecommons/bees", None, unix_now());
        store.persist();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
    }

    #[test]
    fn github_is_not_called_once_the_limit_is_reached() {
        // The cache says the window has no calls left for a long while.
        let (github, served) = counting_github("Never asked", &[]);
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("descriptions.json");
        std::fs::write(
            &path,
            serde_json::json!({
                "descriptions": {},
                "github": {"calls_left": 0, "resets_at": unix_now() + GITHUB_WINDOW}
            })
            .to_string(),
        )
        .unwrap();

        let mut listings = vec![hive("bees", "hivecommons/bees")];
        fill_from(DescriptionStore::open(&path), &github, listings.iter_mut());
        assert_eq!(
            served.load(Ordering::SeqCst),
            0,
            "the limit stops the lookups"
        );
        assert_eq!(listings[0].description, None);

        stop_counting(&github);
    }

    #[test]
    fn a_spent_limit_reported_by_github_stops_the_next_load() {
        // The stand-in GitHub answers with the limit spent.
        let (github, served) = counting_github(
            "Spent",
            &[
                ("x-ratelimit-remaining", "0"),
                ("x-ratelimit-reset", "4102444800"),
            ],
        );
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("descriptions.json");

        let mut first = vec![hive("bees", "hivecommons/bees")];
        fill_from(DescriptionStore::open(&path), &github, first.iter_mut());
        assert_eq!(served.load(Ordering::SeqCst), 1);
        assert_eq!(first[0].description.as_deref(), Some("Spent"));

        let mut second = vec![hive("bees", "hivecommons/bees")];
        fill_from(DescriptionStore::open(&path), &github, second.iter_mut());
        assert_eq!(
            served.load(Ordering::SeqCst),
            1,
            "the spent limit stops the next load from calling GitHub"
        );
        // The description read before still shows.
        assert_eq!(second[0].description.as_deref(), Some("Spent"));

        stop_counting(&github);
    }

    #[test]
    fn a_reserve_is_kept_back_for_other_github_reads() {
        let (github, served) = counting_github("Served", &[]);
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("descriptions.json");

        let mut listings: Vec<HiveListing> = (0..GITHUB_UNAUTHENTICATED_LIMIT)
            .map(|n| hive(&format!("hive-{n}"), &format!("hivecommons/hive-{n}")))
            .collect();
        fill_from(DescriptionStore::open(&path), &github, listings.iter_mut());

        assert_eq!(
            served.load(Ordering::SeqCst) as u64,
            GITHUB_UNAUTHENTICATED_LIMIT - GITHUB_RESERVE,
            "a hive list load leaves calls in the hour's budget"
        );

        stop_counting(&github);
    }

    #[test]
    fn a_stale_cached_description_is_looked_up_again() {
        let (github, served) = counting_github("Fresh", &[]);
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("descriptions.json");
        let stale = unix_now().saturating_sub(DESCRIPTION_LIFETIME + 60);
        std::fs::write(
            &path,
            serde_json::json!({
                "descriptions": {
                    "hivecommons/bees": {"description": "Old", "fetched_at": stale}
                }
            })
            .to_string(),
        )
        .unwrap();

        let mut listings = vec![hive("bees", "hivecommons/bees")];
        fill_from(DescriptionStore::open(&path), &github, listings.iter_mut());
        assert_eq!(
            served.load(Ordering::SeqCst),
            1,
            "a stale answer is asked for again"
        );
        assert_eq!(listings[0].description.as_deref(), Some("Fresh"));

        stop_counting(&github);
    }

    #[test]
    fn a_refused_or_failed_lookup_is_not_kept() {
        for status in [
            "403 Forbidden",
            "500 Internal Server Error",
            "502 Bad Gateway",
        ] {
            let (github, served) = answering_github(status, "Refused", &[]);
            let cache = tempfile::tempdir().unwrap();
            let path = cache.path().join("descriptions.json");

            for load in 1..=2 {
                let mut listings = vec![hive("bees", "hivecommons/bees")];
                fill_from(DescriptionStore::open(&path), &github, listings.iter_mut());
                assert_eq!(listings[0].description, None);
                assert_eq!(
                    served.load(Ordering::SeqCst),
                    load,
                    "{status} is not kept, so each load asks again"
                );
            }

            stop_counting(&github);
        }
    }

    #[test]
    fn a_missing_repository_is_kept_as_having_no_description() {
        let (github, served) = answering_github("404 Not Found", "Missing", &[]);
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("descriptions.json");

        for _ in 0..2 {
            let mut listings = vec![hive("bees", "hivecommons/bees")];
            fill_from(DescriptionStore::open(&path), &github, listings.iter_mut());
            assert_eq!(listings[0].description, None);
        }
        assert_eq!(served.load(Ordering::SeqCst), 1, "the 404 is kept");

        stop_counting(&github);
    }

    #[test]
    fn a_rate_limited_answer_stops_the_lookups_without_being_kept() {
        let (github, served) = answering_github("429 Too Many Requests", "Limited", &[]);
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("descriptions.json");

        let mut first = vec![hive("bees", "hivecommons/bees")];
        fill_from(DescriptionStore::open(&path), &github, first.iter_mut());
        assert_eq!(served.load(Ordering::SeqCst), 1);
        assert_eq!(first[0].description, None);

        let store = DescriptionStore::open(&path);
        assert_eq!(store.cached("hivecommons/bees", unix_now()), None);
        let limit = store.file.github.expect("the limit is kept");
        assert_eq!(limit.calls_left, 0, "the rate limit spends the budget");
        assert!(limit.resets_at > unix_now());

        let mut second = vec![hive("bees", "hivecommons/bees")];
        fill_from(DescriptionStore::open(&path), &github, second.iter_mut());
        assert_eq!(
            served.load(Ordering::SeqCst),
            1,
            "no lookups until it resets"
        );

        stop_counting(&github);
    }

    #[test]
    fn reports_arriving_out_of_order_do_not_raise_the_budget() {
        let window = 4_102_444_800;
        let mut budget = Budget::new(GithubLimit {
            calls_left: 60,
            resets_at: window,
        });
        for _ in 0..3 {
            assert!(budget.take());
        }
        // The answer to the last request arrives first...
        budget.settle(Some(GithubLimit {
            calls_left: 40,
            resets_at: window,
        }));
        // ...then the answers to earlier ones, reporting more calls left.
        budget.settle(Some(GithubLimit {
            calls_left: 42,
            resets_at: window,
        }));
        budget.settle(Some(GithubLimit {
            calls_left: 41,
            resets_at: window,
        }));
        assert_eq!(
            budget.limit.calls_left, 38,
            "two calls were still in flight"
        );

        // A report from an older window is out of date.
        budget.settle(Some(GithubLimit {
            calls_left: 59,
            resets_at: window - GITHUB_WINDOW,
        }));
        assert_eq!(budget.limit.calls_left, 38);

        // A newer window opens the budget again.
        budget.settle(Some(GithubLimit {
            calls_left: 59,
            resets_at: window + GITHUB_WINDOW,
        }));
        assert_eq!(budget.limit.calls_left, 59);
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

    /// A hive at a local address that takes connections and never answers,
    /// and that address.
    fn silent_hive() -> (TcpListener, HiveListing) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut listing = hive("silent", "hivecommons/silent");
        listing.hub_url = Some(format!(
            "wss://{}/contribute",
            listener.local_addr().unwrap()
        ));
        (listener, listing)
    }

    #[test]
    fn a_list_has_the_kept_descriptions_without_asking_a_hive() {
        let (listener, silent) = silent_hive();
        let cache = tempfile::tempdir().unwrap();
        let mut store = DescriptionStore::open(cache.path().join("descriptions.json"));
        store.remember("hivecommons/silent", Some("Kept".into()), unix_now());

        let mut listings = vec![silent, hive("new", "not a repository")];
        fill_kept(store, listings.iter_mut());

        assert_eq!(listings[0].description.as_deref(), Some("Kept"));
        assert_eq!(listings[1].description, None);
        listener.set_nonblocking(true).unwrap();
        assert!(
            listener.accept().is_err(),
            "the list waited for a hive that does not answer"
        );
    }

    #[test]
    fn a_hive_that_does_not_answer_holds_up_no_other_description() {
        let (github, _) = counting_github("Looked up", &[]);
        let (listener, mut silent) = silent_hive();
        let cache = tempfile::tempdir().unwrap();
        let mut store = DescriptionStore::open(cache.path().join("descriptions.json"));
        store.remember("hivecommons/silent", Some("Kept".into()), unix_now());
        // As the list shows it: the hive is still asked for its owner's own.
        silent.description = Some("Kept".into());

        // Holds the hive's connection until Forager gives up on it. Says
        // whether something was asked on it.
        let address = listener.local_addr().unwrap();
        let given_up = Arc::new(AtomicUsize::new(0));
        let gone = given_up.clone();
        let silence = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut asked = false;
            while matches!(stream.read(&mut [0u8; 4096]), Ok(n) if n > 0) {
                asked = true;
            }
            gone.store(1, Ordering::SeqCst);
            asked
        });

        let (tell, told) = std::sync::mpsc::channel();
        look_up_from(
            store,
            &github,
            &[silent, hive("bees", "hivecommons/bees")],
            move |index, description| {
                let _ = tell.send((index, description, given_up.load(Ordering::SeqCst)));
            },
        );
        // Ends the wait for a hive that was not asked.
        drop(TcpStream::connect(address));
        assert!(silence.join().unwrap(), "the hive was not asked");
        stop_counting(&github);

        let bees = told.iter().find(|(index, ..)| *index == 1).unwrap();
        assert_eq!(bees.1, "Looked up");
        assert_eq!(
            bees.2, 0,
            "the description waited until the silent hive was given up on"
        );
    }
}
