//! Nothing here reaches GitHub: every request goes to a server on this
//! computer or to a script in place of `gh`.

use super::*;
use crate::feedback::{report, tests::draft};
use crate::hive::hivectl::auth::credential_in;
use std::sync::{Arc, Mutex};
use tokio::io::AsyncReadExt;

enum Reply {
    Answer(u16, &'static str, Value),
    /// Take the request and close the connection.
    Close,
    /// Take the request and say nothing.
    Hang,
}

type Requests = Arc<Mutex<Vec<String>>>;

/// A server in GitHub's place that gives `replies` in turn, and the requests
/// it had.
async fn server(replies: Vec<Reply>, credential: Option<Credential>) -> (GitHub, Requests) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = format!("http://{}", listener.local_addr().unwrap());
    let requests = Requests::default();
    let seen = requests.clone();
    tokio::spawn(async move {
        for reply in replies {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0; 65_536];
            loop {
                let read = stream.read(&mut buffer).await.unwrap_or(0);
                bytes.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&bytes).to_lowercase();
                let length = text
                    .split("content-length: ")
                    .nth(1)
                    .and_then(|rest| rest.lines().next()?.parse().ok());
                let body = text.find("\r\n\r\n").map(|end| text.len() - end - 4);
                if read == 0 || body.is_some_and(|body| body >= length.unwrap_or(0)) {
                    break;
                }
            }
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&bytes).into_owned());
            match reply {
                Reply::Close => {}
                Reply::Hang => {
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        drop(stream);
                    });
                }
                Reply::Answer(status, headers, body) => {
                    let body = body.to_string();
                    let head = format!("HTTP/1.1 {status} X\r\nconnection: close\r\n{headers}");
                    let answer = format!("{head}content-length: {}\r\n\r\n{body}", body.len());
                    let _ = stream.write_all(answer.as_bytes()).await;
                }
            }
        }
    });
    let limits = (Duration::from_millis(400), Duration::ZERO);
    (
        GitHub {
            api,
            credential,
            limit: limits.0,
            patience: limits.1,
            ..GitHub::public()
        },
        requests,
    )
}

fn token() -> Option<Credential> {
    Some(Credential::Token(concat!("made-up", "-sign-in").into()))
}

fn message(kind: Kind) -> Message {
    let text = report(&draft(kind), None);
    Message {
        kind,
        title: "The relay stopped".into(),
        text,
        account: "octo-maria".into(),
    }
}

fn issue(labels: Value) -> Value {
    json!({ "number": 41, "labels": labels, "title": "The relay stopped" })
}

/// What became of a report GitHub answers with `reply`, and how many requests
/// there were.
async fn after(reply: Reply) -> (Outcome, usize) {
    let (github, requests) = server(vec![reply], token()).await;
    let outcome = Outbox::default()
        .send(&github, message(Kind::Problem))
        .await;
    let count = requests.lock().unwrap().len();
    (outcome, count)
}

fn posts(requests: &Requests) -> usize {
    requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| request.starts_with("POST "))
        .count()
}

#[tokio::test]
async fn only_a_design_asks_for_the_label_and_in_the_same_request() {
    for (kind, labels) in [
        (Kind::Problem, None),
        (Kind::Idea, None),
        (Kind::Design, Some(json!(["hold"]))),
    ] {
        let (github, requests) =
            server(vec![Reply::Answer(201, "", issue(json!([])))], token()).await;
        let message = message(kind);
        Outbox::default().send(&github, message.clone()).await;
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1, "{kind:?}");
        let (head, body) = requests[0].split_once("\r\n\r\n").unwrap();
        assert!(
            head.starts_with("POST /repos/hivecommons/forager/issues HTTP/1.1"),
            "{kind:?}"
        );
        let signed_in = concat!("authorization: Bearer made-up", "-sign-in");
        assert!(
            head.lines()
                .any(|line| line.eq_ignore_ascii_case(signed_in)),
            "no sign-in"
        );
        let mut expected = json!({ "title": message.title, "body": message.text });
        if let Some(labels) = labels {
            expected["labels"] = labels;
        }
        assert_eq!(
            serde_json::from_str::<Value>(body).unwrap(),
            expected,
            "{kind:?}"
        );
    }
}

#[tokio::test]
async fn a_design_is_sent_with_and_without_the_label_in_the_answer() {
    for (labels, held) in [(json!([{ "name": "hold" }]), true), (json!([]), false)] {
        let (github, requests) = server(vec![Reply::Answer(201, "", issue(labels))], token()).await;
        let outcome = Outbox::default().send(&github, message(Kind::Design)).await;
        assert_eq!(outcome, Outcome::Sent { number: 41, held });
        assert_eq!(requests.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn a_refused_label_is_a_failure_and_nothing_is_sent_without_it() {
    let refusal = json!({ "message": "Validation Failed", "errors": [{ "resource": "Label" }] });
    let replies = vec![
        Reply::Answer(422, "", refusal),
        Reply::Answer(201, "", issue(json!([]))),
    ];
    let (github, requests) = server(replies, token()).await;
    let outcome = Outbox::default().send(&github, message(Kind::Design)).await;
    let why = "GitHub refused this report. Change it, or finish in the browser.".into();
    assert_eq!(outcome, Outcome::NotSent { why });
    assert_eq!(requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_refusal_says_why_and_is_not_repeated() {
    for (status, headers, why) in [
        (
            401,
            "",
            "GitHub no longer accepts Forager's sign-in. Sign in again.",
        ),
        (403, "", "GitHub does not let this account report here."),
        (
            404,
            "",
            "GitHub did not find Forager's issue list with this sign-in.",
        ),
        (
            307,
            "location: http://127.0.0.1:9/\r\n",
            "GitHub did not find Forager's issue list with this sign-in.",
        ),
        (410, "", "Forager's issue list is closed."),
        (
            422,
            "",
            "GitHub refused this report. Change it, or finish in the browser.",
        ),
        (418, "", "GitHub refused this report (HTTP 418)."),
        (
            403,
            "retry-after: 90\r\n",
            "GitHub takes no more from this account now. Try again in 2 min.",
        ),
        (
            403,
            "x-ratelimit-remaining: 0\r\n",
            "GitHub takes no more from this account now. Try again later.",
        ),
        (
            429,
            "",
            "GitHub takes no more from this account now. Try again later.",
        ),
    ] {
        let (outcome, requests) = after(Reply::Answer(status, headers, json!({}))).await;
        assert_eq!(
            outcome,
            Outcome::NotSent { why: why.into() },
            "HTTP {status} {headers}"
        );
        assert_eq!(requests, 1, "HTTP {status}");
    }
    let limited = json!({ "message": "You have exceeded a secondary rate limit." });
    let (outcome, _) = after(Reply::Answer(403, "", limited)).await;
    let why = "GitHub takes no more from this account now. Try again later.".into();
    assert_eq!(outcome, Outcome::NotSent { why });
}

#[tokio::test]
async fn without_a_connection_nothing_was_sent() {
    let github = GitHub {
        api: "http://127.0.0.1:1".into(),
        credential: token(),
        ..GitHub::public()
    };
    let outcome = Outbox::default()
        .send(&github, message(Kind::Problem))
        .await;
    assert_eq!(
        outcome,
        Outcome::NotSent {
            why: "GitHub could not be reached.".into()
        }
    );
}

#[tokio::test]
async fn a_report_without_an_answer_is_looked_for() {
    let there = message(Kind::Problem);
    let mut found = issue(json!([]));
    found["body"] = json!(there.text.replace('\n', "\r\n"));
    let another = json!({ "number": 40, "title": there.title, "body": "Something else" });
    for reply in [
        Reply::Close,
        Reply::Hang,
        Reply::Answer(502, "", json!({})),
        Reply::Answer(201, "", json!(null)),
    ] {
        let list = Reply::Answer(200, "", json!([another, found]));
        let (github, requests) = server(vec![reply, list], token()).await;
        let outcome = Outbox::default().send(&github, there.clone()).await;
        assert_eq!(
            outcome,
            Outcome::Sent {
                number: 41,
                held: false
            }
        );
        let requests = requests.lock().unwrap();
        let path =
            "GET /repos/hivecommons/forager/issues?creator=octo-maria&state=all&sort=created";
        assert!(
            requests[1].starts_with(path),
            "{:?}",
            requests[1].lines().next()
        );
    }
}

#[tokio::test]
async fn an_uncertain_report_is_looked_for_again_before_the_next_is_sent() {
    let there = message(Kind::Problem);
    let mut found = issue(json!([]));
    found["body"] = json!(there.text);
    let replies = vec![
        Reply::Close,
        Reply::Answer(500, "", json!({})),
        // The second press: the issues cannot be read, so nothing is sent.
        Reply::Answer(500, "", json!({})),
        // "Look again" finds nothing.
        Reply::Answer(200, "", json!([])),
        // The third press finds it after all.
        Reply::Answer(200, "", json!([found])),
    ];
    let (github, requests) = server(replies, token()).await;
    let outbox = Outbox::default();
    assert_eq!(
        outbox.send(&github, there.clone()).await,
        Outcome::Uncertain { looked: false }
    );
    outbox.forget();
    let changed = Message {
        title: "Another title".into(),
        ..there.clone()
    };
    assert_eq!(
        outbox.send(&github, changed).await,
        Outcome::Uncertain { looked: false }
    );
    assert_eq!(
        outbox.look_again(&github).await,
        Outcome::Uncertain { looked: true }
    );
    assert_eq!(
        outbox.send(&github, there).await,
        Outcome::Sent {
            number: 41,
            held: false
        }
    );
    assert_eq!(posts(&requests), 1);
}

#[tokio::test]
async fn an_uncertain_report_that_is_not_there_can_be_sent_again() {
    let replies = vec![
        Reply::Close,
        Reply::Answer(200, "", json!([])),
        Reply::Answer(200, "", json!([])),
        Reply::Answer(201, "", issue(json!([]))),
    ];
    let (github, requests) = server(replies, token()).await;
    let outbox = Outbox::default();
    assert_eq!(
        outbox.send(&github, message(Kind::Idea)).await,
        Outcome::Uncertain { looked: true }
    );
    assert_eq!(
        outbox.send(&github, message(Kind::Idea)).await,
        Outcome::Sent {
            number: 41,
            held: false
        }
    );
    assert_eq!(posts(&requests), 2);
}

#[tokio::test]
async fn one_report_is_sent_once() {
    let (github, requests) = server(vec![Reply::Answer(201, "", issue(json!([])))], token()).await;
    let outbox = Outbox::default();
    let (first, second) = tokio::join!(
        outbox.send(&github, message(Kind::Problem)),
        outbox.send(&github, message(Kind::Problem)),
    );
    assert_eq!(
        first,
        Outcome::Sent {
            number: 41,
            held: false
        }
    );
    assert_eq!(second, Outcome::Sending);
    assert_eq!(outbox.last(), Some(first.clone()));
    assert_eq!(outbox.send(&github, message(Kind::Problem)).await, first);
    assert_eq!(requests.lock().unwrap().len(), 1);
    outbox.forget();
    assert_eq!(outbox.last(), None);
}

#[tokio::test]
async fn a_report_too_long_for_github_or_without_a_title_is_not_sent() {
    let (github, requests) = server(vec![], token()).await;
    let long = Message {
        text: "é".repeat(65_537),
        ..message(Kind::Problem)
    };
    let untitled = Message {
        title: " ".into(),
        ..message(Kind::Problem)
    };
    for (message, why) in [
        (
            long,
            "The report is longer than the 65536 characters GitHub takes.",
        ),
        (untitled, "The report has no title."),
    ] {
        let outcome = Outbox::default().send(&github, message).await;
        assert_eq!(outcome, Outcome::NotSent { why: why.into() });
    }
    assert!(requests.lock().unwrap().is_empty());
}

/// `gh` as a script that writes its arguments and its input to `dir`.
fn gh(dir: &std::path::Path, script: &str) -> GitHub {
    let script = format!(
        "echo \"$@\" >> {0}/args; cat > {0}/input; {script}",
        dir.display()
    );
    let gh = move || {
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", &script, "gh"]);
        sh
    };
    GitHub {
        api: "http://127.0.0.1:1".into(),
        credential: Some(Credential::Gh),
        gh: Box::new(gh),
        patience: Duration::ZERO,
        limit: Duration::from_secs(5),
    }
}

#[tokio::test]
async fn gh_gets_the_report_on_its_standard_input() {
    let dir = tempfile::tempdir().unwrap();
    let answer =
        r#"printf 'HTTP/2.0 201 Created\r\nX-A: b\r\n\r\n{"number":7,"labels":[{"name":"hold"}]}'"#;
    let sent = Outbox::default()
        .send(&gh(dir.path(), answer), message(Kind::Design))
        .await;
    assert_eq!(
        sent,
        Outcome::Sent {
            number: 7,
            held: true
        }
    );
    let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
    assert_eq!(
        args.trim(),
        "api --hostname github.com --include --method POST repos/hivecommons/forager/issues --input -"
    );
    let input: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("input")).unwrap()).unwrap();
    assert_eq!(input["labels"], json!(["hold"]));
    assert_eq!(input["body"], json!(message(Kind::Design).text));
}

#[tokio::test]
async fn gh_failures_are_told_apart() {
    let dir = tempfile::tempdir().unwrap();
    let limited = r"printf 'HTTP/2.0 403 Forbidden\r\nRetry-After: 60\r\n\r\n{}'; exit 1";
    for (script, outcome) in [
        (
            "exit 4",
            Outcome::NotSent {
                why: "GitHub could not be reached.".into(),
            },
        ),
        ("exit 1", Outcome::Uncertain { looked: false }),
        (
            limited,
            Outcome::NotSent {
                why: "GitHub takes no more from this account now. Try again in 1 min.".into(),
            },
        ),
    ] {
        let sent = Outbox::default()
            .send(&gh(dir.path(), script), message(Kind::Problem))
            .await;
        assert_eq!(sent, outcome, "{script}");
    }
}

#[tokio::test]
async fn open_issues_are_read_without_a_sign_in_and_without_pull_requests() {
    let list = json!([
        { "number": 3, "title": "The relay stops" },
        { "number": 4, "title": "fix: relay", "pull_request": {} },
    ]);
    let (github, requests) = server(vec![Reply::Answer(200, "", list)], None).await;
    let open = github.open_issues().await.unwrap();
    assert_eq!(
        open.iter().map(|issue| issue.number).collect::<Vec<_>>(),
        [3]
    );
    let request = requests.lock().unwrap()[0].to_lowercase();
    assert!(request
        .starts_with("get /repos/hivecommons/forager/issues?state=open&per_page=100&page=1 "));
    assert!(!request.contains("authorization"));

    let (github, _) = server(vec![Reply::Answer(403, "", json!({}))], None).await;
    assert_eq!(github.open_issues().await, None);
}

#[test]
fn the_browser_gets_the_report_or_asks_for_it() {
    let (page, whole) = new_issue_page("A & B", "one\ntwo #3");
    assert!(whole);
    assert_eq!(
        page,
        "https://github.com/hivecommons/forager/issues/new?title=A+%26+B&body=one%0Atwo+%233"
    );
    let long = report(&draft(Kind::Design), None) + &"x".repeat(10_000);
    let (page, whole) = new_issue_page("A", &long);
    assert!(!whole);
    assert!(page.len() < 1_000, "{} bytes", page.len());
    assert!(
        page.contains("Design+request.+Needs+an+approved+mock-up+before+any+code."),
        "{page}"
    );
    assert!(page.contains("Paste+the+report+here"), "{page}");
}

#[tokio::test]
async fn the_sign_in_is_hivectls_and_otherwise_ghs() {
    let dir = tempfile::tempdir().unwrap();
    let kind = |credential: Option<Credential>| match credential {
        Some(Credential::Token(_)) => "token",
        Some(Credential::Gh) => "gh",
        None => "none",
    };
    let (credential, login) = credential_in(Some(dir.path())).await;
    assert_eq!((kind(credential), login), ("gh", None));

    let hosts = dir.path().join("gh/hosts.yml");
    std::fs::create_dir_all(hosts.parent().unwrap()).unwrap();
    let stored = "github.com:\n  user: octo-maria\n  oauth_token: made-up\n";
    std::fs::write(&hosts, stored).unwrap();
    let (credential, login) = credential_in(Some(dir.path())).await;
    assert_eq!(
        (kind(credential), login.as_deref()),
        ("token", Some("octo-maria"))
    );

    // A stored sign-in that cannot be used is not passed over for another.
    std::fs::write(&hosts, "github.com:\n  user: octo-maria\n").unwrap();
    let (credential, _) = credential_in(Some(dir.path())).await;
    assert_eq!(kind(credential), "none");
}
