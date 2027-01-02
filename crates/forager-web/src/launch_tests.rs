use super::*;

#[test]
fn only_the_foragers_own_tab_address_is_an_answer() {
    let ticket = "f".repeat(64);
    assert!(is_own_tab_address(
        &format!("http://127.0.0.1:47837/open?ticket={ticket}"),
        47837
    ));
    // Another scheme, site, host or port is not, nor another path or query.
    assert!(!is_own_tab_address(
        &format!("https://evil.example/open?ticket={ticket}"),
        47837
    ));
    assert!(!is_own_tab_address(
        &format!("http://evil.example/open?ticket={ticket}"),
        47837
    ));
    assert!(!is_own_tab_address(
        &format!("http://localhost:47837/open?ticket={ticket}"),
        47837
    ));
    assert!(!is_own_tab_address(
        &format!("http://127.0.0.1:47838/open?ticket={ticket}"),
        47837
    ));
    assert!(!is_own_tab_address(
        &format!("http://127.0.0.1:47837/open?ticket={ticket}&next=/x"),
        47837
    ));
    assert!(!is_own_tab_address(
        "http://127.0.0.1:47837/index.html",
        47837
    ));
    // The ticket itself is only hexadecimal digits, and never empty.
    assert!(!is_own_tab_address("http://127.0.0.1:47837/open?ticket=", 47837));
    assert!(!is_own_tab_address(
        "http://127.0.0.1:47837/open?ticket=http://evil.example",
        47837
    ));
}

/// A stand-in for `xdg-open` in a folder of this test, made executable.
fn opener(dir: &std::path::Path, name: &str, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let file = dir.join(name);
    std::fs::write(&file, body).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    file
}

/// An opener that ends with a failure — as one does that finds no browser,
/// on WSL2 without a browser for instance — opened nothing, and one that
/// cannot be started did not either. Only one that ends well, or that is
/// still running, opened a page.
#[test]
fn a_browser_opener_is_believed_only_when_it_worked() {
    let dir = tempfile::tempdir().unwrap();
    let wait = Duration::from_millis(500);

    let failed = opener(dir.path(), "failed", "#!/bin/sh\nexit 3\n");
    assert!(!opened_by(failed.to_str().unwrap(), "https://example.com", wait).opened());

    let missing = dir.path().join("no-such-opener");
    assert!(!opened_by(missing.to_str().unwrap(), "https://example.com", wait).opened());

    let worked = opener(dir.path(), "worked", "#!/bin/sh\nexit 0\n");
    assert!(opened_by(worked.to_str().unwrap(), "https://example.com", wait).opened());

    // An opener that keeps running, as one does whose browser it runs
    // itself, is taken to have opened a page.
    let running = opener(dir.path(), "running", "#!/bin/sh\nsleep 30\n");
    assert!(opened_by(running.to_str().unwrap(), "https://example.com", wait).opened());
}

/// Asking for the browser waits for nothing: an opener that keeps running,
/// as one does whose browser it runs itself, never ends, and the serving of
/// the pages and the ask for a sign-in's code must not be held back for it.
/// That the answer still comes — and says a browser was opened — is what the
/// test above checks with a wait of its own.
#[test]
fn starting_an_opener_waits_for_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let running = opener(dir.path(), "running", "#!/bin/sh\nsleep 30\n");
    let before = std::time::Instant::now();
    // The wait is the one the program uses: an opener that keeps running is
    // taken to have opened a page only after it.
    let opening = opened_by(
        running.to_str().unwrap(),
        "https://example.com",
        Duration::from_secs(10),
    );
    assert!(
        before.elapsed() < Duration::from_secs(5),
        "the opener was waited for before it said anything"
    );
    drop(opening);
}

/// The opener's answer reaches the follow-up that asked to hear it, without
/// the caller waiting for it.
#[test]
fn the_openers_answer_reaches_the_follow_up() {
    let dir = tempfile::tempdir().unwrap();
    let failed = opener(dir.path(), "failed", "#!/bin/sh\nexit 3\n");
    let (came, heard) = std::sync::mpsc::channel();
    opened_by(
        failed.to_str().unwrap(),
        "https://example.com",
        Duration::from_millis(500),
    )
    .when_known(move |opened| {
        let _ = came.send(opened);
    });
    assert_eq!(
        heard.recv_timeout(Duration::from_secs(5)),
        Ok(false),
        "the opener that failed was not noticed"
    );
}
