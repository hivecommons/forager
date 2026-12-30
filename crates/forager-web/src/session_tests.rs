use super::*;

fn relay(status: &str, isolation: &str) -> serde_json::Value {
    serde_json::json!({
        "hive_name": "https://bees.example", "status": status,
        "isolation": isolation, "version": "6.0.0"
    })
}

fn row(name: &str, relay: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "name": name, "mode": "Idle", "relay": relay,
        "task": null, "reason": null, "quota": null
    })
}

/// The state of a service with the hive's own relay `own` and the named
/// relays `rows`, as the window's tests build it.
fn state(own: serde_json::Value, rows: Vec<serde_json::Value>) -> ForagerState {
    let first = forager_core::service::state_machine::ServiceStateMachine::initial_state();
    let mut state = serde_json::to_value(first).unwrap();
    state["hive"] = serde_json::json!({
        "hub_url": "https://bees.example", "hive_name": "Bees",
        "description": null, "open_work_count": 0
    });
    state["relay"] = own;
    state["relays"] = serde_json::json!(rows);
    serde_json::from_value(state).unwrap()
}

#[test]
fn a_relay_s_name_is_said_as_the_pages_do() {
    assert_eq!(not_running("bees.2"), "bees 2 is not running.");
    assert_eq!(not_running("bees"), "bees is not running.");
}

#[test]
fn only_a_running_relay_has_a_session() {
    let runs = state(
        relay("working", "podman"),
        vec![
            row("Bees", relay("working", "podman")),
            row("docs", relay("ready", "docker")),
            row("old", relay("stopped", "docker")),
        ],
    );
    let isolation = |state: &ForagerState, name: &str| {
        running(state, name).map(|relay| relay.isolation.clone())
    };
    assert_eq!(isolation(&runs, "bees").as_deref(), Some("podman"));
    assert_eq!(isolation(&runs, "docs").as_deref(), Some("docker"));
    assert_eq!(isolation(&runs, "old"), None);
    assert_eq!(isolation(&runs, "wasps"), None);
    assert_eq!(
        isolation(&state(serde_json::Value::Null, vec![]), "bees"),
        None
    );
}

#[test]
fn each_relay_has_one_watched_session_however_it_is_named() {
    let tabs = Tabs::default();
    let bees = tabs.watch_for("Bees");
    let again = tabs.watch_for("bees");
    assert!(std::ptr::eq(Arc::as_ptr(&bees), Arc::as_ptr(&again)));
    let second = tabs.watch_for("bees.2");
    assert!(!std::ptr::eq(Arc::as_ptr(&bees), Arc::as_ptr(&second)));
    // The name it was opened with is kept, for the session and the page.
    assert_eq!(second.relay, "bees.2");
}

#[test]
fn a_token_names_one_relay_s_session_and_no_other() {
    let tabs = Tabs::default();
    let bees = tabs.watch_for("Bees");
    let docs = tabs.watch_for("docs");
    let token = tabs.token_for(&bees);
    // The same tab again is known by the same token.
    assert_eq!(tabs.token_for(&bees), token);
    let open = tabs.by_token(&token).expect("the token names a session");
    assert!(std::ptr::eq(Arc::as_ptr(&open), Arc::as_ptr(&bees)));
    assert_eq!(open.relay, "Bees");
    // Another relay's session is not named by it.
    assert!(!std::ptr::eq(Arc::as_ptr(&open), Arc::as_ptr(&docs)));
    assert!(tabs.by_token("not-a-token").is_none());
    // Each relay's tab has a token of its own.
    assert_ne!(tabs.token_for(&docs), token);
}

#[tokio::test]
async fn a_command_a_session_tab_may_not_call_is_refused() {
    let tabs = Tabs::default();
    let bees = tabs.watch_for("Bees");
    let error = run("quit_forager", json!({}), &bees).await.unwrap_err();
    assert_eq!(error, "This tab may not do that.");
}

#[tokio::test]
async fn too_many_keys_at_once_are_refused() {
    let tabs = Tabs::default();
    let bees = tabs.watch_for("Bees");
    let error = run(
        "session_keys",
        json!({ "keys": "x".repeat(MOST_KEYS + 1) }),
        &bees,
    )
    .await
    .unwrap_err();
    assert_eq!(error, "That is too much text at once.");
    let error = run("session_keys", json!({}), &bees).await.unwrap_err();
    assert!(error.starts_with("The argument keys"), "{error}");
}

/// A tab with control of a session that takes every key.
async fn in_control() -> Arc<Watched> {
    let start = || {
        let mut command = std::process::Command::new("sh");
        let script = "echo '%session-changed $0 x'; while read -r _; do echo '%end 1 1 1'; done";
        command.args(["-c", script]);
        command
    };
    let line = Control::start(start, RENEW).await.expect("control");
    Arc::new(Watched {
        relay: "bees".into(),
        watch: Default::default(),
        control: tokio::sync::Mutex::new(Held::Yes(line, Instant::now())),
        seen: std::sync::Mutex::new(Instant::now()),
        minded: Default::default(),
        warned: Default::default(),
    })
}

#[tokio::test]
async fn control_nobody_uses_ends_and_a_key_makes_it_last() {
    let after = Duration::from_millis(300);
    let window = in_control().await;
    assert_eq!(window.held(true).await, (true, None));
    let started = Instant::now();
    tokio::join!(Watched::end_when_forgotten(Arc::downgrade(&window), after), async {
        tokio::time::sleep(after / 3).await;
        if let Held::Yes(_, last) = &mut *window.control.lock().await {
            *last = Instant::now();
        }
    });
    assert!(
        started.elapsed() >= after + after / 3,
        "{:?}",
        started.elapsed()
    );
    assert_eq!(window.held(true).await, (false, Some(End::Forgotten)));
    // It is said until the tab takes control again.
    assert_eq!(window.held(true).await, (false, Some(End::Forgotten)));
}

#[tokio::test]
async fn control_ends_with_the_relay_and_with_the_tab() {
    let window = in_control().await;
    assert_eq!(window.held(false).await, (false, Some(End::Lost)));

    let window = in_control().await;
    // Let the ender reach its sleep, then drop the tab: an ender that held the
    // tab through its sleep would keep it alive for the whole delay.
    let probe = Arc::downgrade(&window);
    let ender = tokio::spawn(Watched::end_when_forgotten(probe.clone(), FORGOTTEN));
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(window);
    assert!(probe.upgrade().is_none(), "the ender kept the window alive");
    ender.abort();
    // A panic inside the ender is a failure; only the abort is expected.
    if let Err(e) = ender.await {
        assert!(e.is_cancelled(), "the ender panicked: {e}");
    }
}

#[tokio::test]
async fn a_tab_that_calls_nothing_ends_its_session_s_commands() {
    let after = Duration::from_millis(300);
    let tab = in_control().await;
    let started = Instant::now();
    tokio::join!(Watched::end_when_gone(Arc::downgrade(&tab), after), async {
        tokio::time::sleep(after / 3).await;
        tab.seen();
    });
    // A command while it waited made it wait longer.
    assert!(
        started.elapsed() >= after + after / 3,
        "{:?}",
        started.elapsed()
    );
    // Control has ended, and with it the command in the container.
    assert!(matches!(*tab.control.lock().await, Held::Ended(End::Lost)));
    assert!(tab.watch.lock().await.is_none());
    assert!(!tab.minded.load(std::sync::atomic::Ordering::SeqCst));

    let tab = in_control().await;
    // As above: the tab must be destroyed while the ender sleeps.
    let probe = Arc::downgrade(&tab);
    let ender = tokio::spawn(Watched::end_when_gone(probe.clone(), GONE));
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(tab);
    assert!(probe.upgrade().is_none(), "the ender kept the tab alive");
    ender.abort();
    // A panic inside the ender is a failure; only the abort is expected.
    if let Err(e) = ender.await {
        assert!(e.is_cancelled(), "the ender panicked: {e}");
    }
}
