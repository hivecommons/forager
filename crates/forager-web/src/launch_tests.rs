use super::*;
use std::os::unix::process::ExitStatusExt;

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

/// A Forager of another build, or of the same one, as [`is_other_build`]
/// reads it: without a build of its own, this one cannot tell, so every
/// Forager passes for its own.
#[test]
fn only_a_running_forager_of_another_build_is_replaced() {
    let running = |build: Option<&str>| Running {
        port: 4242,
        secret: random_hex(),
        pid: 123,
        build: build.map(str::to_string),
    };
    // A build from before the field existed wrote none: another build too.
    assert!(is_other_build(&running(None), Some("this build")));
    assert!(is_other_build(&running(Some("another build")), Some("this build")));
    assert!(!is_other_build(&running(Some("this build")), Some("this build")));
    assert!(!is_other_build(&running(None), None));
    assert!(!is_other_build(&running(Some("another build")), None));
}

/// The web server of another build, as a start ends it: the Forager that
/// answers on the port of the running file is ended by its signal, and its
/// running file no longer names it. The Forager that answers is this
/// test's own server; the process the file names stands in for its program,
/// and what is ended is that process, which the file names and nothing
/// else.
#[tokio::test]
async fn a_start_of_another_build_ends_the_web_server_that_runs() {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let ui = tempfile::tempdir().unwrap();
    let app = crate::server::App::new(port, 0, random_hex(), ui.path().to_path_buf());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(crate::serve::serve(
        crate::peer::OwnUser(listener),
        crate::server::router(app.clone()),
        async move {
            let _ = stopped.await;
        },
    ));

    // The program of the Forager that runs: it ends on SIGTERM, as every
    // build does. A thread reaps it, so its process id is gone once it is.
    let mut program = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let pid = program.id();
    let reaped = std::thread::spawn(move || program.wait().unwrap());

    let dir = tempfile::tempdir().unwrap();
    let file = running_file(dir.path());
    let running = Running {
        port,
        secret: app.secret.clone(),
        pid,
        build: Some("another build".into()),
    };
    write_running(&file, &running).unwrap();

    end_other_build(&running, &file).await.unwrap();
    // The program was ended by the signal, not by anything else.
    assert_eq!(reaped.join().unwrap().signal(), Some(libc::SIGTERM));
    assert_eq!(read_running(&file), None, "the running file still names it");
    let _ = stop.send(());
}

/// Nothing is ended when no Forager answers as the running file names it:
/// no signal leaves this process, whatever runs under the process id.
#[tokio::test]
async fn nothing_is_ended_when_no_forager_answers() {
    // A process that runs but nothing answers for: a port nothing listens
    // on, found by taking and dropping a listener.
    let port = {
        let probe = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        probe.local_addr().unwrap().port()
    };
    let mut program = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let pid = program.id();
    let dir = tempfile::tempdir().unwrap();
    let file = running_file(dir.path());
    let running = Running {
        port,
        secret: random_hex(),
        pid,
        build: Some("another build".into()),
    };
    write_running(&file, &running).unwrap();

    end_other_build(&running, &file).await.unwrap();
    assert_eq!(
        unsafe { libc::kill(pid as libc::pid_t, 0) },
        0,
        "the program was signalled"
    );
    // End the stand-in by hand, so it is reaped.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    assert_eq!(program.wait().unwrap().signal(), Some(libc::SIGTERM));
}
