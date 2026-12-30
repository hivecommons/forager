use super::*;
use forager_core::protocol::{CommandExt, Event, EventExt};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// The window's commands that the browser version does not answer yet, each
/// with what is still to come for it (hivecommons/forager#798). Every entry
/// here is one a page of the window can call; take it out once the browser
/// version answers it. There are none left: every command a page of the
/// window can call is answered in the browser, on one of its two origins.
const NOT_YET: &[(&str, &str)] = &[];

/// An app to run commands against. Nothing here reads its frontend
/// directory.
fn app() -> std::sync::Arc<crate::server::App> {
    crate::server::App::new(
        47001,
        47002,
        crate::secret::random_hex(),
        std::path::PathBuf::from("dist"),
    )
}

fn repository_file(path: &str) -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The commands the window registers in `src-tauri/src/main.rs`.
fn window_commands() -> Vec<String> {
    let main = repository_file("src-tauri/src/main.rs");
    let list = main
        .split("generate_handler![")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("main.rs registers its commands with generate_handler!");
    list.split(',')
        .filter_map(|entry| entry.trim().rsplit("::").next())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// The commands the pages in `ui/` call by name.
fn page_commands() -> std::collections::BTreeSet<String> {
    let call = regex_lite(r#"invoke"#);
    let mut found = std::collections::BTreeSet::new();
    let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui");
    for entry in std::fs::read_dir(ui).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if !name.ends_with(".ts") || name.ends_with(".test.ts") || name == "tauri.ts" {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        found.extend(call(&text));
    }
    found
}

/// The names in `invoke("name"` and `invoke<T>("name"`, without a regex
/// crate: `forager-web` does not need one otherwise.
fn regex_lite(word: &'static str) -> impl Fn(&str) -> Vec<String> {
    move |text: &str| {
        let mut names = Vec::new();
        for (at, _) in text.match_indices(word) {
            let mut rest = &text[at + word.len()..];
            if let Some(generic) = rest.strip_prefix('<') {
                // Skip the type argument, which can hold `<…>` of its own.
                let mut depth = 1;
                let end = generic.char_indices().find(|&(_, c)| {
                    depth += match c {
                        '<' => 1,
                        '>' => -1,
                        _ => 0,
                    };
                    depth == 0
                });
                let Some((end, _)) = end else { continue };
                rest = &generic[end + 1..];
            }
            let Some(rest) = rest.strip_prefix('(') else {
                continue;
            };
            let Some(rest) = rest.trim_start().strip_prefix('"') else {
                continue;
            };
            let Some(end) = rest.find('"') else { continue };
            let name = &rest[..end];
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                names.push(name.to_string());
            }
        }
        names
    }
}

#[test]
fn every_command_of_the_window_is_answered_or_listed_as_not_yet() {
    let window = window_commands();
    assert!(window.len() > 50, "found only {window:?}");
    for name in &window {
        let answered = COMMANDS.contains(&name.as_str());
        let not_yet = NOT_YET.iter().any(|(n, _)| n == name);
        assert!(
            answered != not_yet,
            "{name}: the browser version must answer it or list it in NOT_YET, not both"
        );
    }
    for name in COMMANDS.iter().chain(NOT_YET.iter().map(|(n, _)| n)) {
        assert!(
            window.iter().any(|w| w == name),
            "{name} is not a command of the window"
        );
    }
}

#[test]
fn every_command_a_page_calls_exists_in_the_window_and_the_browser() {
    let pages = page_commands();
    assert!(pages.contains("get_state"), "found only {pages:?}");
    let window = window_commands();
    for name in &pages {
        assert!(
            window.contains(name),
            "a page calls {name}, which the window lacks"
        );
        assert!(
            COMMANDS.contains(&name.as_str()) || NOT_YET.iter().any(|(n, _)| n == name),
            "a page calls {name}, which the browser version neither answers nor lists"
        );
    }
}

#[tokio::test]
async fn a_command_the_browser_does_not_answer_says_so() {
    let app = app();
    let error = run("no_such_command", json!({}), &app).await.unwrap_err();
    assert!(error.contains("no_such_command"));
}

#[tokio::test]
async fn the_sign_in_commands_ask_for_their_channel() {
    let app = app();
    for command in ["sign_in_github", "sign_in_claude_code"] {
        let error = run(command, json!({}), &app).await.unwrap_err();
        assert_eq!(error, "The argument progress is missing.", "{command}");
    }
}

#[tokio::test]
async fn a_claude_code_prompt_that_was_not_asked_for_is_expired() {
    let app = app();
    let error = run("submit_claude_code", json!({ "promptId": 1, "code": "x" }), &app)
        .await
        .unwrap_err();
    assert_eq!(error, "The Claude Code prompt expired. Start sign-in again.");
}

#[tokio::test]
async fn window_commands_answer_with_what_the_tab_does() {
    let app = app();
    let answer = run(
        "open_help",
        json!({ "page": "troubleshooting", "section": "a-b" }),
        &app,
    );
    assert_eq!(
        answer.await.unwrap(),
        json!({ "action": "open", "url": "/help/troubleshooting.html#a-b", "name": "help" })
    );
    let answer = run(
        "open_on_github",
        json!({ "repository": "o/r", "number": "7" }),
        &app,
    );
    assert_eq!(
        answer.await.unwrap(),
        json!({ "action": "open", "url": "https://github.com/o/r/issues/7", "name": null })
    );
    let answer = run("close_permissions_window", json!({}), &app);
    assert_eq!(answer.await.unwrap(), json!({ "action": "close" }));
    // A page cannot have another site or file opened.
    assert!(
        run("open_help", json!({ "page": "../x" }), &app)
            .await
            .is_err()
    );
    let elsewhere = json!({ "repository": "evil.example/x", "number": "1" });
    assert!(run("open_on_github", elsewhere, &app).await.is_err());
}

#[tokio::test]
async fn a_missing_or_wrong_argument_is_named() {
    let app = app();
    let error = run("tool_models", json!({}), &app).await.unwrap_err();
    assert_eq!(error, "The argument tool is missing.");
    let error = run("tool_models", json!({ "tool": 3 }), &app)
        .await
        .unwrap_err();
    assert!(
        error.starts_with("The argument tool is not right"),
        "{error}"
    );
}

#[test]
fn the_commands_of_a_session_tab_are_answered_on_their_own_origin() {
    // They are in the list, so a page of the window that calls them is
    // answered in the browser too — on the origin of the session tabs,
    // where `crate::server` runs them through `crate::session` and nothing
    // else.
    for name in ["open_session", "session_view", "take_control", "session_keys", "let_go"] {
        assert!(
            COMMANDS.contains(&name),
            "{name} is not in the list of answered commands"
        );
    }
    assert_eq!(crate::session::OWN_COMMANDS.len(), 4);
}

#[test]
fn the_consent_page_leads_on_until_consent_is_given() {
    use forager_core::service::state_machine::ServiceStateMachine;
    let mut state = ServiceStateMachine::initial_state();
    assert_eq!(
        after_welcome(&Ok(state.clone()), None),
        "consent.html?from=welcome"
    );
    state.setup.consent = CheckResult::Ok;
    assert_eq!(after_welcome(&Ok(state), None), "choose-hive.html");
    assert_eq!(after_welcome(&Err("no answer".into()), None), "choose-hive.html");
}

#[test]
fn the_hive_a_link_named_is_still_named_after_the_statement() {
    use forager_core::service::state_machine::ServiceStateMachine;
    let hive = Some("https://hub.example/bees");
    let mut state = ServiceStateMachine::initial_state();
    assert_eq!(
        after_welcome(&Ok(state.clone()), hive),
        "consent.html?from=welcome&hive=https%3A%2F%2Fhub.example%2Fbees"
    );
    state.setup.consent = CheckResult::Ok;
    assert_eq!(
        after_welcome(&Ok(state), hive),
        "choose-hive.html?hive=https%3A%2F%2Fhub.example%2Fbees"
    );
    assert_eq!(
        after_welcome(&Err("no answer".into()), hive),
        "choose-hive.html?hive=https%3A%2F%2Fhub.example%2Fbees"
    );
}

/// A temporary `XDG_RUNTIME_DIR` for one scripted service, put back once the
/// test is done with it. Only the commands these tests run read the
/// variable, through `forager_core::service::socket::default_dir`.
struct RuntimeDir {
    was: Option<String>,
}

impl RuntimeDir {
    fn at(dir: &std::path::Path) -> Self {
        let was = std::env::var("XDG_RUNTIME_DIR").ok();
        // SAFETY: nothing that runs beside this test reads the variable.
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", dir) };
        Self { was }
    }
}

impl Drop for RuntimeDir {
    fn drop(&mut self) {
        // SAFETY: as where it was set.
        match self.was.as_deref() {
            Some(was) => unsafe { std::env::set_var("XDG_RUNTIME_DIR", was) },
            None => unsafe { std::env::remove_var("XDG_RUNTIME_DIR") },
        }
    }
}

/// Answer one call of `quit_forager` with a scripted background service, as
/// the forager-core tests talk to a real one: it listens on a Unix socket of
/// a temporary `XDG_RUNTIME_DIR`, which the command reaches through
/// `forager_core::service::socket::default_dir`, says Hello back with its
/// state and then answers the command the page's call became with `answer`.
/// Returns the page's answer, and that command.
async fn quit_answered_by(answer: Event, anyway: bool) -> (Result<Value, String>, Command) {
    let runtime = tempfile::tempdir().unwrap();
    let dir = runtime.path().join("forager");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("token"), "a scripted service's token").unwrap();
    let listener = tokio::net::UnixListener::bind(dir.join("socket")).unwrap();
    let scripted = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (rd, mut wr) = stream.into_split();
        let mut lines = BufReader::new(rd).lines();
        let hello = lines.next_line().await.unwrap().unwrap();
        assert!(
            matches!(Command::from_line(&hello), Ok(Command::Hello { .. })),
            "the client said {hello:?} before Hello"
        );
        let state = forager_core::service::state_machine::ServiceStateMachine::initial_state();
        wr.write_all(Event::Reply(state).to_line().unwrap().as_bytes())
            .await
            .unwrap();
        let command = lines.next_line().await.unwrap().unwrap();
        wr.write_all(answer.to_line().unwrap().as_bytes()).await.unwrap();
        Command::from_line(&command).unwrap()
    });
    let _runtime_dir = RuntimeDir::at(runtime.path());
    let app = app();
    let page = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        run(
            "quit_forager",
            json!({ "finishFirst": false, "anyway": anyway }),
            &app,
        ),
    )
    .await
    .expect("the scripted service did not answer the quit");
    let command = scripted.await.unwrap();
    (page, command)
}

/// The ends of the service the scripted quits bring: one reading of
/// [`crate::watch::leaving`] per end, taken where the program ends the
/// service, so the tests can see that the watcher was told to leave first.
static ENDED: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());

/// The tests' stand-in for ending a service that refused the quit: it ends
/// nothing, and records that it ran and whether Forager was already
/// quitting. The real end aims a signal at whatever answers on the service
/// socket, which here is the scripted service of this very process.
fn note_the_end() -> EndFuture {
    Box::pin(async {
        ENDED.lock().unwrap().push(crate::watch::leaving());
        Ok(())
    })
}

/// A refusal the contributor takes `anyway`: the service is ended once, and
/// only after the watcher was told to leave — a service ended by a signal
/// goes without the `Exiting` event, so the watcher would read its end as a
/// crash and start it again, contributing once more after the contributor
/// quit. The same refusal without `anyway` leaves everything running.
#[tokio::test]
async fn a_quit_taken_anyway_ends_the_service_after_the_watcher_leaves() {
    let _turn = crate::watch::TEST_TURN.lock().unwrap();
    *END_SERVICE.write().unwrap() = note_the_end;
    let refused = Event::Error {
        code: "RELAY_STOP_FAILED".into(),
        text: "The relay could not be stopped; it may still take work".into(),
    };

    crate::watch::stay();
    ENDED.lock().unwrap().clear();
    let (answer, command) = quit_answered_by(refused.clone(), true).await;
    assert_eq!(
        command,
        Command::Exit {
            finish_first: false,
            anyway: true
        },
        "the page's quit reaches the service as the Exit it takes anyway"
    );
    assert_eq!(
        answer.unwrap_err(),
        "The relay could not be stopped; it may still take work (RELAY_STOP_FAILED)"
    );
    assert_eq!(
        *ENDED.lock().unwrap(),
        vec![true],
        "the service is ended once, with the watcher already told to leave"
    );
    assert!(crate::watch::leaving());

    // The same refusal without `anyway` leaves the service running.
    crate::watch::stay();
    ENDED.lock().unwrap().clear();
    let (answer, _) = quit_answered_by(refused, false).await;
    assert_eq!(
        answer.unwrap_err(),
        "The relay could not be stopped; it may still take work (RELAY_STOP_FAILED)"
    );
    assert!(
        ENDED.lock().unwrap().is_empty(),
        "nothing ends a service the contributor did not quit anyway"
    );
    assert!(!crate::watch::leaving());

    *END_SERVICE.write().unwrap() = end_by_signal;
    crate::watch::stay();
}

/// A start under way keeps the service, even when the contributor quits
/// `anyway`: the relay it is bringing up would be left unsupervised by an
/// end mid-start.
#[tokio::test]
async fn a_quit_while_the_service_is_starting_keeps_it() {
    let _turn = crate::watch::TEST_TURN.lock().unwrap();
    *END_SERVICE.write().unwrap() = note_the_end;
    crate::watch::stay();
    ENDED.lock().unwrap().clear();
    let starting = Event::Error {
        code: "START_IN_PROGRESS".into(),
        text: "Forager is still starting up. Try again in a moment.".into(),
    };
    let (answer, _) = quit_answered_by(starting, true).await;
    assert_eq!(
        answer.unwrap_err(),
        "Forager is still starting up. Try again in a moment. (START_IN_PROGRESS)"
    );
    assert!(
        ENDED.lock().unwrap().is_empty(),
        "the service is not ended while it is still starting"
    );
    assert!(!crate::watch::leaving());
    *END_SERVICE.write().unwrap() = end_by_signal;
}

/// A service from an older Forager cannot take the quit: the page is told so
/// in words, not the raw parse error, and quitting `anyway` ends it all the
/// same, with the watcher told to leave first.
#[tokio::test]
async fn a_quit_an_older_service_cannot_take_is_said_in_words() {
    let _turn = crate::watch::TEST_TURN.lock().unwrap();
    *END_SERVICE.write().unwrap() = note_the_end;
    crate::watch::stay();
    ENDED.lock().unwrap().clear();
    let older = Event::Error {
        code: "parse_error".into(),
        text: "Failed to parse command: unknown command Exit".into(),
    };
    let (answer, _) = quit_answered_by(older, true).await;
    assert_eq!(
        answer.unwrap_err(),
        "The background service is from an older Forager and cannot quit by itself."
    );
    assert_eq!(
        *ENDED.lock().unwrap(),
        vec![true],
        "an older service is ended by the signal, with the watcher told to leave first"
    );
    *END_SERVICE.write().unwrap() = end_by_signal;
    crate::watch::stay();
}
