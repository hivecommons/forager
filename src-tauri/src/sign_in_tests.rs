//! Tests for a sign-in whose page is gone.

use super::*;
use std::time::Duration;

/// The window was closed while Claude Code's sign-in waited for the code. With
/// a tray icon the app goes on, and so would the wait, without a dialog.
#[tokio::test]
async fn a_page_that_is_left_ends_the_wait_for_the_claude_code() {
    let sign_in = SignInState::default();
    // As `sign_in_claude_code` waits.
    let waiting = async {
        let _active = sign_in.active.try_lock().unwrap();
        let (send, receive) = oneshot::channel();
        *sign_in.claude_prompt.lock().unwrap() = Some((7, send));
        receive.await.ok().flatten()
    };
    let leave = async {
        tokio::task::yield_now().await;
        assert!(sign_in.active.try_lock().is_err());
        sign_in.page_left();
    };

    let (code, ()) = tokio::time::timeout(Duration::from_secs(2), async { tokio::join!(waiting, leave) })
        .await
        .expect("the sign-in still waits for a dialog that is gone");
    assert_eq!(code, None);
    assert!(sign_in.active.try_lock().is_ok(), "a new sign-in can begin");
}
