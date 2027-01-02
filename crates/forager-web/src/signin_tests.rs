use super::*;
use std::time::Duration;

#[tokio::test]
async fn github_cancellation_releases_the_shared_sign_in_lock() {
    let sign_in = SignInState::default();
    let (started, waiting) = oneshot::channel();
    let first = sign_in.github_sign_in(
        1,
        async {
            started.send(()).unwrap();
            std::future::pending().await
        },
        async |_| panic!("a cancelled sign-in must never save credentials"),
    );
    let cancel = async {
        waiting.await.unwrap();
        assert!(sign_in.active.try_lock().is_err());
        sign_in.cancel_github(Some(1));
    };

    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(1), async {
        tokio::join!(first, cancel)
    })
    .await
    .expect("GitHub sign-in should stop polling after cancellation");
    assert!(!result.unwrap());
    assert!(sign_in.active.try_lock().is_ok());
    assert!(
        sign_in
            .github_sign_in(
                2,
                async { Ok(Some("fixture".into())) },
                async |token| {
                    assert_eq!(token, "fixture");
                    Ok(())
                }
            )
            .await
            .unwrap()
    );
}

/// A page that is closed or reloaded never answers the prompt for Claude
/// Code's code, and a browser does not tell the server that it is gone.
/// After [`CODE_WAIT`] the sign-in is taken back instead, and a new one
/// can begin.
#[tokio::test]
async fn a_prompt_that_no_page_answers_ends_by_itself() {
    let sign_in = SignInState::default();
    let waiting = async {
        let _active = sign_in.active.try_lock().unwrap();
        let (send, receive) = oneshot::channel();
        *sign_in.claude_prompt.lock().unwrap() = Some((7, send));
        answer_of(receive, Duration::from_millis(10)).await
    };
    let code = tokio::time::timeout(Duration::from_secs(1), waiting)
        .await
        .expect("the wait for the code ends without an answer");
    assert_eq!(code, None);
    assert!(sign_in.active.try_lock().is_ok(), "a new sign-in can begin");
}

#[tokio::test]
async fn the_page_answer_to_the_prompt_is_the_code() {
    let (send, receive) = oneshot::channel();
    send.send(Some("the code".into())).unwrap();
    assert_eq!(
        answer_of(receive, Duration::from_secs(1)).await,
        Some("the code".into())
    );
    // A prompt closed without a code, as the page's dialog was cancelled.
    let (send, receive) = oneshot::channel();
    send.send(None).unwrap();
    assert_eq!(answer_of(receive, Duration::from_secs(1)).await, None);
}

#[test]
fn the_events_the_page_hears() {
    assert_eq!(
        serde_json::to_value(SignInEvent::GithubStarted { attempt_id: 7 }).unwrap(),
        serde_json::json!({ "event": "github_started", "attempt_id": 7 })
    );
    assert_eq!(
        serde_json::to_value(SignInEvent::GithubSaving).unwrap(),
        serde_json::json!({ "event": "github_saving" })
    );
    assert_eq!(
        serde_json::to_value(SignInEvent::DeviceCode {
            code: "ABCD-1234".into()
        })
        .unwrap(),
        serde_json::json!({ "event": "device_code", "code": "ABCD-1234" })
    );
    assert_eq!(
        serde_json::to_value(SignInEvent::DeviceOpened { opened: false }).unwrap(),
        serde_json::json!({ "event": "device_opened", "opened": false })
    );
    assert_eq!(
        serde_json::to_value(SignInEvent::NeedCode {
            prompt_id: 4,
            url: "https://claude.ai/oauth/authorize?state=fixture".into()
        })
        .unwrap(),
        serde_json::json!({
            "event": "need_code",
            "prompt_id": 4,
            "url": "https://claude.ai/oauth/authorize?state=fixture"
        })
    );
}

/// The device code is shown the moment it is had, whatever the opener then
/// does, and the page hears which way it went when the answer comes. The
/// sign-in itself goes on either way: only GitHub's own device page is asked
/// for, never a page the code came from.
#[test]
fn the_device_code_is_shown_before_the_opener_says_whether_a_browser_opened() {
    let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
    let progress: Progress = {
        let heard = Arc::clone(&heard);
        Arc::new(move |event| heard.lock().unwrap().push(event))
    };
    let (opening, answer) = launch::Opening::later();
    let pages = std::sync::Mutex::new(Vec::new());
    // The sign-in is not failed by a browser that did not open.
    assert!(
        show_device_code(
            &progress,
            |url| {
                pages.lock().unwrap().push(url.to_string());
                opening
            },
            "ABCD-1234"
        )
        .is_ok()
    );
    // The code was shown without waiting for the opener to end.
    assert_eq!(
        serde_json::to_value(heard.lock().unwrap().as_slice()).unwrap(),
        serde_json::json!([{ "event": "device_code", "code": "ABCD-1234" }])
    );
    assert_eq!(
        pages.lock().unwrap().clone(),
        vec![github::VERIFICATION_URL.to_string()]
    );
    // The opener's answer follows when it comes.
    answer.send(false).unwrap();
    let followed = |heard: &Arc<std::sync::Mutex<Vec<SignInEvent>>>| {
        serde_json::to_value(heard.lock().unwrap().as_slice()).unwrap()
            == serde_json::json!([
                { "event": "device_code", "code": "ABCD-1234" },
                { "event": "device_opened", "opened": false }
            ])
    };
    wait_for(|| followed(&heard));
}

/// An opener whose answer is already known when the code arrives is heard
/// right after it.
#[test]
fn an_opener_that_answered_at_once_is_heard_right_after_the_code() {
    for opened in [true, false] {
        let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
        let progress: Progress = {
            let heard = Arc::clone(&heard);
            Arc::new(move |event| heard.lock().unwrap().push(event))
        };
        assert!(
            show_device_code(&progress, |_| launch::Opening::known(opened), "ABCD-1234").is_ok()
        );
        let followed = |heard: &Arc<std::sync::Mutex<Vec<SignInEvent>>>| {
            serde_json::to_value(heard.lock().unwrap().as_slice()).unwrap()
                == serde_json::json!([
                    { "event": "device_code", "code": "ABCD-1234" },
                    { "event": "device_opened", "opened": opened }
                ])
        };
        wait_for(|| followed(&heard));
    }
}

/// Wait until `what` says so, or fail it after five seconds.
fn wait_for(what: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !what() {
        assert!(
            std::time::Instant::now() < deadline,
            "the opener's answer never reached the page"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
