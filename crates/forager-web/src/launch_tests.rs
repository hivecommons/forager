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
    assert!(!opened_by(failed.to_str().unwrap(), "https://example.com", wait));

    let missing = dir.path().join("no-such-opener");
    assert!(!opened_by(missing.to_str().unwrap(), "https://example.com", wait));

    let worked = opener(dir.path(), "worked", "#!/bin/sh\nexit 0\n");
    assert!(opened_by(worked.to_str().unwrap(), "https://example.com", wait));

    // An opener that keeps running, as one does whose browser it runs
    // itself, is taken to have opened a page.
    let running = opener(dir.path(), "running", "#!/bin/sh\nsleep 30\n");
    let before = std::time::Instant::now();
    assert!(opened_by(running.to_str().unwrap(), "https://example.com", wait));
    assert!(before.elapsed() < Duration::from_secs(25));
}
