//! What the window gets beside the answer of each check.

use super::run_setup_checks_with;

/// The window shows what helps with a step below the step's own sentence.
#[tokio::test]
async fn a_failing_step_comes_with_what_helps() {
    let hivectl =
        format!("{}/tests/fixtures/hivectl-without-relay-start", env!("CARGO_MANIFEST_DIR"));
    let view = serde_json::to_value(run_setup_checks_with(Some(&hivectl)).await).unwrap();
    assert_eq!(view["help"]["hivectl"]["todo"], "update hivectl");
    assert_eq!(view["help"]["hivectl"]["link"], "hivectl_install");
}
