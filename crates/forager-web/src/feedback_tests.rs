use super::*;

/// The one `Kept` is shared by every test in this file, so this is one test
/// that walks the page's writes through it.
#[test]
fn what_the_page_wrote_is_kept_and_forgotten() {
    keep_feedback(None);
    let before = kept_feedback();
    assert_eq!(before.page, None);
    assert_eq!(before.outcome, None);

    keep_feedback(Some(serde_json::json!({ "title": "A problem." })));
    let before = kept_feedback();
    assert_eq!(before.page, Some(serde_json::json!({ "title": "A problem." })));

    keep_feedback(None);
    assert_eq!(kept_feedback().page, None);
}

/// What a page that opens again goes on from is shaped as the window's
/// `Before`: the page reads `page` and `outcome` by those names.
#[test]
fn what_a_page_opens_again_from_is_serialized_as_in_the_window() {
    let before = Before {
        page: Some(serde_json::json!({ "title": "A problem." })),
        outcome: None,
    };
    assert_eq!(
        serde_json::to_value(before).unwrap(),
        serde_json::json!({ "page": { "title": "A problem." }, "outcome": null })
    );
}
