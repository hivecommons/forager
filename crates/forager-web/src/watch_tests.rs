use super::*;

/// The one start this test counts on: after `leave`, the count is not what
/// decides, so the refusal comes before anything is started.
#[tokio::test]
async fn nothing_starts_the_service_again_once_forager_is_quitting() {
    let _turn = TEST_TURN.lock().unwrap();
    stay();
    assert!(!leaving());
    leave();
    assert!(leaving());
    assert_eq!(
        restart_service().await.unwrap_err(),
        "Forager is quitting.",
        "a restart the contributor asks after quitting anyway must not bring the service back"
    );
}
