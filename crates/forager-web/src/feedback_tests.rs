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

/// A report can be finished without a browser Forager could open: the page
/// then gets the address of the issue page to link. With one, the address —
/// which holds the report — is not handed around at all.
#[test]
fn a_report_can_be_finished_without_a_browser() {
    let short = finish_with(|_| true, "The list is empty".into(), "It was empty.".into());
    assert_eq!(
        serde_json::to_value(short).unwrap(),
        serde_json::json!({ "opened": true, "whole": true, "address": null })
    );

    let opened = finish_with(|_| true, "t".into(), "x".repeat(10_000));
    assert_eq!(
        serde_json::to_value(opened).unwrap(),
        serde_json::json!({ "opened": true, "whole": false, "address": null })
    );

    let linked = finish_with(|_| false, "The list is empty".into(), "It was empty.".into());
    let answer = serde_json::to_value(linked).unwrap();
    assert_eq!(answer["opened"], serde_json::json!(false));
    assert_eq!(answer["whole"], serde_json::json!(true));
    let address = answer["address"].as_str().unwrap();
    assert!(
        address.starts_with("https://github.com/hivecommons/forager/issues/new?"),
        "{address}"
    );
    assert!(address.contains("The+list+is+empty"), "{address}");

    let pasted = finish_with(|_| false, "t".into(), "x".repeat(10_000));
    let answer = serde_json::to_value(pasted).unwrap();
    assert_eq!(answer["whole"], serde_json::json!(false));
    assert!(answer["address"].as_str().unwrap().contains("Paste+the+report+here"));
}
