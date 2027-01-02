use super::*;
use crate::launch;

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

/// What a page that opens again goes on from is shaped as `Before` in
/// `crate::feedback`: the page reads `page` and `outcome` by those names.
#[test]
fn what_a_page_opens_again_from_is_serialized_by_name() {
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
#[tokio::test]
async fn a_report_can_be_finished_without_a_browser() {
    let short = finish_with(
        |_| launch::Opening::known(true),
        "The list is empty".into(),
        "It was empty.".into(),
    )
    .await;
    assert_eq!(
        serde_json::to_value(short).unwrap(),
        serde_json::json!({ "opened": true, "whole": true, "address": null })
    );

    let opened = finish_with(
        |_| launch::Opening::known(true),
        "t".into(),
        "x".repeat(10_000),
    )
    .await;
    assert_eq!(
        serde_json::to_value(opened).unwrap(),
        serde_json::json!({ "opened": true, "whole": false, "address": null })
    );

    let linked = finish_with(
        |_| launch::Opening::known(false),
        "The list is empty".into(),
        "It was empty.".into(),
    )
    .await;
    let answer = serde_json::to_value(linked).unwrap();
    assert_eq!(answer["opened"], serde_json::json!(false));
    assert_eq!(answer["whole"], serde_json::json!(true));
    let address = answer["address"].as_str().unwrap();
    assert!(
        address.starts_with("https://github.com/hivecommons/forager/issues/new?"),
        "{address}"
    );
    assert!(address.contains("The+list+is+empty"), "{address}");

    let pasted = finish_with(
        |_| launch::Opening::known(false),
        "t".into(),
        "x".repeat(10_000),
    )
    .await;
    let answer = serde_json::to_value(pasted).unwrap();
    assert_eq!(answer["whole"], serde_json::json!(false));
    assert!(answer["address"].as_str().unwrap().contains("Paste+the+report+here"));
}

/// The page's press waits for the opener's answer before it knows what to
/// say, and an opener that keeps the browser running itself never ends
/// before its deadline: that wait holds up no async worker, so the server
/// answers other pages while it goes on.
#[tokio::test]
async fn finishing_a_report_holds_up_no_async_worker() {
    let (opening, answer) = launch::Opening::later();
    let answer_later = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        answer.send(true).unwrap();
    });
    // What the server does while the page's press waits: another page's
    // command is answered. Were the wait for the opener on an async worker,
    // this would not be answered until the opener had said.
    let served = tokio::time::timeout(
        std::time::Duration::from_millis(150),
        tokio::time::sleep(std::time::Duration::from_millis(50)),
    );
    let (finished, served) = tokio::join!(
        finish_with(|_| opening, "t".into(), "It was empty.".into()),
        served
    );
    assert!(served.is_ok(), "another page was answered while the opener had not said");
    assert!(finished.opened);
    assert_eq!(finished.address, None);
    answer_later.join().unwrap();
}
