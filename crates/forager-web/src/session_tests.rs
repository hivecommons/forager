use super::*;
use crate::test_env::EnvVar;
use forager_core::protocol::{Command, CommandExt, Event, EventExt};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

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
/// relays `rows`.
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
    assert_eq!(tabs.watch_for("Bees").id, bees.id);
    let open = tabs
        .authorized(&bees.id, &bees.token)
        .expect("the cookie matches the path");
    assert!(Arc::ptr_eq(&open, &bees));
    assert!(tabs.authorized(&docs.id, &bees.token).is_none());
    assert!(tabs.authorized(&bees.id, &docs.token).is_none());
    assert!(tabs.authorized("old-id", &bees.token).is_none());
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
        id: String::new(),
        token: String::new(),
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
    let watched = in_control().await;
    assert_eq!(watched.held(true).await, (true, None));
    let started = Instant::now();
    tokio::join!(Watched::end_when_forgotten(Arc::downgrade(&watched), after), async {
        tokio::time::sleep(after / 3).await;
        if let Held::Yes(_, last) = &mut *watched.control.lock().await {
            *last = Instant::now();
        }
    });
    assert!(
        started.elapsed() >= after + after / 3,
        "{:?}",
        started.elapsed()
    );
    assert_eq!(watched.held(true).await, (false, Some(End::Forgotten)));
    // It is said until the tab takes control again.
    assert_eq!(watched.held(true).await, (false, Some(End::Forgotten)));
}

#[tokio::test]
async fn control_ends_with_the_relay_and_with_the_tab() {
    let watched = in_control().await;
    assert_eq!(watched.held(false).await, (false, Some(End::Lost)));

    let watched = in_control().await;
    // Let the ender reach its sleep, then drop the tab: an ender that held the
    // tab through its sleep would keep it alive for the whole delay.
    let probe = Arc::downgrade(&watched);
    let ender = tokio::spawn(Watched::end_when_forgotten(probe.clone(), FORGOTTEN));
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(watched);
    assert!(probe.upgrade().is_none(), "the ender kept the watched session alive");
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

/// A stand-in for Docker that runs the bees and docs containers' commands
/// locally. Each use is a line in `docker-ran`.
const DOCKER: &str = r#"echo ran >> "$FOLDER/docker-ran"
[ "$1 $2" = "exec -i" ] || exit 125
case "$3" in
  hive-contributor-bees) ;;
  hive-contributor-docs) export SESSION_RELAY=docs ;;
  *) exit 125 ;;
esac
[ -f "$FOLDER/down" ] && exit 1
if [ -f "$FOLDER/tool" ]; then export AGENT_BACKEND="$(cat "$FOLDER/tool")"; fi
shift 3
exec "$@""#;

/// A stand-in for tmux in that container. It shows the file `screen`, and has
/// no session without it. In control mode it keeps what it is asked in
/// `asked`, until the file `detach` is there.
const TMUX: &str = r#"suffix=${SESSION_RELAY:+-$SESSION_RELAY}
[ -f "$FOLDER/screen$suffix" ] || exit 1
if [ "$1" != -C ]; then exec cat "$FOLDER/screen$suffix"; fi
echo '%session-changed $0 contributor'
while read -r line; do
  [ -f "$FOLDER/detach" ] && exit 0
  printf '%s\n' "$line" >> "$FOLDER/asked$suffix"
  echo '%end 1 1 1'
done"#;

/// Make `script` the program `name` in `folder`.
fn program(folder: &Path, name: &str, script: &str) {
    let file = folder.join(name);
    let folder = folder.display();
    let text = format!("#!/bin/sh\n[ \"$1\" = --probe ] && exit 0\nFOLDER='{folder}'\n{script}\n");
    fs::write(&file, text).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    // A forking test thread can make exec fail briefly with "text file busy".
    for _ in 0..500 {
        if std::process::Command::new(&file)
            .arg("--probe")
            .status()
            .is_ok()
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{name} cannot be run");
}

/// A background service that says its state to everyone who asks, as the
/// quit tests of `commands_tests.rs` script one, and a container runtime that
/// has the relay "bees". Dropping it puts the environment back.
struct Scene {
    folder: tempfile::TempDir,
    state: Arc<Mutex<ForagerState>>,
    service: tokio::task::JoinHandle<()>,
    _environment: [EnvVar; 2],
    // Dropped last: the environment is put back within the turn.
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl Scene {
    fn with(first: ForagerState) -> Scene {
        // A test that failed in its turn put the environment back too, so it
        // is no reason for the next one to fail.
        let turn = crate::watch::TEST_TURN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let folder = tempfile::tempdir().unwrap();
        program(folder.path(), "docker", DOCKER);
        program(folder.path(), "tmux", TMUX);
        let dir = folder.path().join("forager");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("token"), "a scripted service's token").unwrap();
        let listener = tokio::net::UnixListener::bind(dir.join("socket")).unwrap();
        let state = Arc::new(Mutex::new(first));
        let says = state.clone();
        let service = tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let (rd, mut wr) = stream.into_split();
                let hello = BufReader::new(rd)
                    .lines()
                    .next_line()
                    .await
                    .unwrap()
                    .unwrap();
                assert!(
                    matches!(Command::from_line(&hello), Ok(Command::Hello { .. })),
                    "the client said {hello:?} before Hello"
                );
                let reply = Event::Reply(says.lock().unwrap().clone());
                wr.write_all(reply.to_line().unwrap().as_bytes())
                    .await
                    .unwrap();
            }
        });
        let path = std::env::var("PATH").unwrap();
        let path = format!("{}:{path}", folder.path().display());
        let environment = [
            EnvVar::set("XDG_RUNTIME_DIR", folder.path()),
            EnvVar::set("PATH", path),
        ];
        Scene {
            folder,
            state,
            service,
            _environment: environment,
            _turn: turn,
        }
    }

    /// With the hive's own relay "Bees" at work in Docker.
    fn at_work() -> Scene {
        Scene::with(state(relay("working", "docker"), vec![]))
    }

    /// The service says from now on that the hive's own relay is `own`.
    fn own_relay_is(&self, own: serde_json::Value) {
        *self.state.lock().unwrap() = state(own, vec![]);
    }

    fn put(&self, file: &str, text: &str) {
        fs::write(self.folder.path().join(file), text).unwrap();
    }

    fn take_away(&self, file: &str) {
        fs::remove_file(self.folder.path().join(file)).unwrap();
    }

    /// The lines of `file`, which one of the stand-ins keeps.
    fn lines(&self, file: &str) -> Vec<String> {
        let text = fs::read_to_string(self.folder.path().join(file)).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.service.abort();
    }
}

/// A screen of 20 by 2 cells, as tmux gives it.
const SCREEN: &str = "20 2 5 1 1\nworking on it\n$\n";

async fn call(name: &str, tab: &Arc<Watched>) -> Result<Value, String> {
    run(name, json!({}), tab).await
}

async fn type_in(keys: &str, tab: &Arc<Watched>) -> Result<Value, String> {
    run("session_keys", json!({ "keys": keys }), tab).await
}

/// What a tab without control is shown in the state `seen`, with no snapshot.
fn nothing_but(seen: &str, isolation: Option<&str>) -> Value {
    json!({
        "relay": "Bees", "isolation": isolation, "state": seen,
        "snapshot": null, "control": false, "ended": null
    })
}

#[tokio::test]
async fn a_tab_opens_only_for_a_relay_that_runs() {
    let scene = Scene::with(state(
        relay("working", "docker"),
        vec![
            row("docs", relay("ready", "docker")),
            row("old", relay("stopped", "docker")),
        ],
    ));
    let app = App::new(
        47001,
        47002,
        crate::secret::random_hex(),
        std::path::PathBuf::from("dist"),
    );

    // The hive's own relay when none is named, or the one that is.
    for name in [None, Some("bees"), Some("docs")] {
        let tab = open(name.map(str::to_string), &app).await.unwrap();
        assert_eq!(tab["action"], "open", "{name:?}");
        assert_eq!(tab["name"], "session", "{name:?}");
        let url = tab["url"].as_str().unwrap();
        // On the origin of the session tabs, never on the pages'.
        assert!(
            url.starts_with("http://127.0.0.2:47002/open?ticket="),
            "{url}"
        );
    }

    for (name, why) in [
        ("old", "old is not running."),
        ("wasps", "wasps is not running."),
    ] {
        let error = open(Some(name.into()), &app).await.unwrap_err();
        assert_eq!(error, why);
    }
    for name in ["", "-it", "a;b", "../x"] {
        let error = open(Some(name.into()), &app).await.unwrap_err();
        let not_a_name = validate_hive_name(name).unwrap_err().to_string();
        assert_eq!(error, not_a_name, "{name:?}");
    }

    scene.own_relay_is(Value::Null);
    let error = open(None, &app).await.unwrap_err();
    assert_eq!(error, "Bees is not running.");
    scene.state.lock().unwrap().hive = None;
    let error = open(None, &app).await.unwrap_err();
    assert_eq!(error, "No hive is chosen.");
}

#[tokio::test]
async fn two_tabs_in_one_cookie_jar_keep_their_own_session_after_reload() {
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    let scene = Scene::with(state(
        relay("working", "docker"),
        vec![row("docs", relay("working", "docker"))],
    ));
    scene.put("screen", SCREEN);
    scene.put(
        "screen-docs",
        &SCREEN.replace("working on it", "writing docs"),
    );
    let ui = tempfile::tempdir().unwrap();
    fs::write(ui.path().join("session.html"), "Session").unwrap();
    let app = App::new(
        47001,
        47002,
        crate::secret::random_hex(),
        ui.path().to_path_buf(),
    );
    let router = crate::server::router(app.clone());
    let send = async |method: &str, path: &str, cookie: &str, args: Value| {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("host", "127.0.0.2:47002")
                    .header(
                        "sec-fetch-site",
                        if path.contains("/open?") {
                            "cross-site"
                        } else {
                            "same-origin"
                        },
                    )
                    .header(header::COOKIE, cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(crate::guard::REQUEST_HEADER, "1")
                    .body(Body::from(args.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let (parts, body) = response.into_parts();
        let body = to_bytes(body, 1 << 20).await.unwrap();
        (parts, String::from_utf8(body.to_vec()).unwrap())
    };

    // Both tabs use the same cookie jar. A later Set-Cookie with the same
    // name and path replaces an earlier one, as in a browser.
    let mut cookies = HashMap::new();
    let mut pages = Vec::new();
    for relay in ["Bees", "docs"] {
        let address = app.session_tab_address(relay);
        let (parts, body) = send("GET", &address, "", Value::Null).await;
        assert_eq!(parts.status, StatusCode::OK);
        let set = parts.headers[header::SET_COOKIE].to_str().unwrap();
        let (cookie, _) = set.split_once(';').unwrap();
        let (_, path) = set.rsplit_once("; Path=").unwrap();
        cookies.insert(path.to_string(), cookie.to_string());
        let (_, target) = body.split_once("content=\"0;url=").unwrap();
        pages.push(target.split_once('"').unwrap().0.to_string());
    }
    assert_ne!(pages[0], pages[1]);
    let cookie_for = |path: &str| {
        cookies
            .iter()
            .find(|(scope, _)| path.starts_with(scope.as_str()))
            .unwrap()
            .1
            .as_str()
    };
    let command = async |page: &str, name: &str, args: Value| {
        let (scope, _) = page.rsplit_once('/').unwrap();
        let path = format!("{scope}/api/invoke/{name}");
        let (parts, body) = send("POST", &path, cookie_for(&path), args).await;
        assert_eq!(parts.status, StatusCode::OK, "{body}");
        serde_json::from_str::<Value>(&body).unwrap()
    };

    for ((page, relay), line) in pages
        .iter()
        .zip(["Bees", "docs"])
        .zip(["working on it", "writing docs"])
    {
        for _ in 0..2 {
            let (parts, _) = send("GET", page, cookie_for(page), Value::Null).await;
            assert_eq!(parts.status, StatusCode::OK);
            let view = command(page, "session_view", json!({})).await;
            assert_eq!(view["relay"], relay);
            assert_eq!(view["snapshot"]["lines"][0], line);
        }
        command(page, "take_control", json!({})).await;
        let keys = if relay == "Bees" { "b" } else { "d" };
        command(page, "session_keys", json!({ "keys": keys })).await;
    }
    assert_eq!(scene.lines("asked"), ["send-keys -t contributor: -H 62"]);
    assert_eq!(scene.lines("asked-docs"), ["send-keys -t contributor: -H 64"]);
    command(&pages[0], "let_go", json!({})).await;
    assert_eq!(
        command(&pages[0], "session_view", json!({})).await["control"],
        false
    );
    assert_eq!(
        command(&pages[1], "session_view", json!({})).await["control"],
        true
    );
    command(&pages[1], "let_go", json!({})).await;

    // A cookie sent to the wrong path cannot authorize that relay.
    let (parts, _) = send("GET", &pages[1], cookie_for(&pages[0]), Value::Null).await;
    assert_eq!(parts.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_tab_shows_its_session_live_until_the_relay_stops() {
    let scene = Scene::at_work();
    scene.put("screen", SCREEN);
    let tab = Tabs::default().watch_for("Bees");
    let live = |line: &str| {
        json!({
            "relay": "Bees", "isolation": "docker", "state": "live",
            "snapshot": { "columns": 20, "rows": 2, "cursor": [5, 1], "lines": [line, "$"] },
            "control": false, "ended": null
        })
    };
    assert_eq!(
        call("session_view", &tab).await.unwrap(),
        live("working on it")
    );
    // The screen is read anew each time, by the one command.
    scene.put("screen", &SCREEN.replace("working on it", "done"));
    assert_eq!(call("session_view", &tab).await.unwrap(), live("done"));
    assert_eq!(scene.lines("docker-ran").len(), 1);

    // The container may outlast its relay a little: what it shows is not
    // the session of a relay that runs.
    for stopped in [relay("stopped", "docker"), Value::Null] {
        scene.own_relay_is(stopped);
        let shown = call("session_view", &tab).await.unwrap();
        assert_eq!(shown, nothing_but("stopped", None));
        assert!(
            tab.watch.lock().await.is_none(),
            "the session is still read"
        );
    }
}

#[tokio::test]
async fn a_session_that_gives_no_answer_is_asked_again() {
    let scene = Scene::at_work();
    scene.put("screen", SCREEN);
    scene.put("down", "");
    let tab = Tabs::default().watch_for("Bees");
    for _ in 0..2 {
        let shown = call("session_view", &tab).await.unwrap();
        assert_eq!(shown, nothing_but("no_answer", Some("docker")));
        assert!(
            tab.warned.load(Ordering::Relaxed),
            "the log does not say why"
        );
    }
    // Each time with a new command: the last one is of no more use.
    assert_eq!(scene.lines("docker-ran").len(), 2);

    scene.take_away("down");
    let shown = call("session_view", &tab).await.unwrap();
    assert_eq!(shown["state"], "live", "{shown}");
    assert!(
        !tab.warned.load(Ordering::Relaxed),
        "the next failure is not said"
    );
}

#[tokio::test]
async fn a_session_forager_cannot_show_is_told_from_one_that_is_silent() {
    let scene = Scene::at_work();
    let tab = Tabs::default().watch_for("Bees");
    // A tool that Hive runs without a screen, asked again by one command.
    scene.put("tool", "cline");
    for _ in 0..2 {
        let shown = call("session_view", &tab).await.unwrap();
        assert_eq!(shown, nothing_but("no_screen", Some("docker")));
    }
    assert_eq!(scene.lines("docker-ran").len(), 1);

    // A krun microVM lets nobody in, so nothing is run for it.
    scene.own_relay_is(relay("working", "krun"));
    let shown = call("session_view", &tab).await.unwrap();
    assert_eq!(shown, nothing_but("closed", Some("krun")));
    assert_eq!(scene.lines("docker-ran").len(), 1);
}

#[tokio::test]
async fn control_that_cannot_be_taken_is_refused_and_not_held() {
    let scene = Scene::at_work();
    let tab = Tabs::default().watch_for("Bees");
    for (own, why) in [
        (Value::Null, "Bees is not running."),
        (relay("stopped", "docker"), "Bees is not running."),
        (
            relay("working", "krun"),
            "Forager cannot open this session.",
        ),
        // There is no screen, so tmux has no session to attach to.
        (relay("working", "docker"), "The session did not answer."),
    ] {
        scene.own_relay_is(own);
        assert_eq!(call("take_control", &tab).await.unwrap_err(), why);
        let error = type_in("x", &tab).await.unwrap_err();
        assert_eq!(error, "This tab is not in control.", "after {why:?}");
    }
    // Only the last one got as far as the container.
    assert_eq!(scene.lines("docker-ran").len(), 1);
}

#[tokio::test]
async fn keys_reach_the_session_only_while_the_tab_has_control() {
    let scene = Scene::at_work();
    scene.put("screen", SCREEN);
    let tab = Tabs::default().watch_for("Bees");
    let refused = "This tab is not in control.";
    assert_eq!(type_in("a", &tab).await.unwrap_err(), refused);

    assert_eq!(call("take_control", &tab).await.unwrap(), Value::Null);
    // Taken once: asking again attaches nobody else.
    assert_eq!(call("take_control", &tab).await.unwrap(), Value::Null);
    assert_eq!(scene.lines("docker-ran").len(), 1);
    assert_eq!(type_in("b", &tab).await.unwrap(), Value::Null);
    let shown = call("session_view", &tab).await.unwrap();
    assert_eq!(
        (&shown["control"], &shown["ended"]),
        (&json!(true), &Value::Null)
    );

    // Given up by the person.
    call("let_go", &tab).await.unwrap();
    assert_eq!(type_in("c", &tab).await.unwrap_err(), refused);
    let shown = call("session_view", &tab).await.unwrap();
    assert_eq!(
        (&shown["control"], &shown["ended"]),
        (&json!(false), &Value::Null)
    );

    // Ended by the session, which the first key finds out.
    call("take_control", &tab).await.unwrap();
    scene.put("detach", "");
    let error = type_in("d", &tab).await.unwrap_err();
    assert_eq!(error, "The session did not take the keys.");
    assert_eq!(type_in("e", &tab).await.unwrap_err(), refused);
    let shown = call("session_view", &tab).await.unwrap();
    assert_eq!(
        (&shown["control"], &shown["ended"]),
        (&json!(false), &json!("lost"))
    );

    // Ended with the relay, which the tab's next look finds out.
    scene.take_away("detach");
    call("take_control", &tab).await.unwrap();
    scene.own_relay_is(Value::Null);
    let shown = call("session_view", &tab).await.unwrap();
    assert_eq!(
        (&shown["control"], &shown["ended"]),
        (&json!(false), &json!("lost"))
    );
    assert_eq!(type_in("f", &tab).await.unwrap_err(), refused);

    // Of all those keys the session was given one: "b".
    assert_eq!(scene.lines("asked"), ["send-keys -t contributor: -H 62"]);
}
