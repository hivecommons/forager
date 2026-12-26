//! Tests of the fixes made after the issue's patches were applied: a report
//! that is not the uncertain one is sent, not answered with the issue found
//! for the uncertain one. They are not in `tests.rs` because issue #498's
//! step 4 holds that file as the commit that proves it. Nothing here reaches
//! GitHub: every request goes to a server on this computer.

use super::*;
use crate::feedback::{report, tests::draft};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncReadExt;

/// The first line of each request a server had.
type Requests = Arc<Mutex<Vec<String>>>;

/// A server in GitHub's place that answers with `replies` in turn: a status
/// and a body, or no status to close the connection without an answer.
async fn server(replies: Vec<Option<(u16, Value)>>) -> (GitHub, Requests) {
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
                    .and_then(|rest| rest.lines().next()?.trim().parse().ok());
                let body = text.find("\r\n\r\n").map(|end| text.len() - end - 4);
                if read == 0 || body.is_some_and(|body| body >= length.unwrap_or(0)) {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&bytes).into_owned();
            seen.lock()
                .unwrap()
                .push(text.lines().next().unwrap_or("").to_string());
            if let Some((status, body)) = reply {
                let body = body.to_string();
                let answer = format!(
                    "HTTP/1.1 {status} X\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
            }
        }
    });
    let github = GitHub {
        api,
        credential: Some(Credential::Token(concat!("made-up", "-sign-in").into())),
        limit: Duration::from_millis(400),
        patience: Duration::ZERO,
        ..GitHub::public()
    };
    (github, requests)
}

fn message() -> Message {
    Message {
        kind: Kind::Problem,
        title: "The relay stopped".into(),
        text: report(&draft(Kind::Problem), None),
        account: "octo-maria".into(),
    }
}

#[tokio::test]
async fn another_report_is_sent_when_the_uncertain_one_is_found() {
    let earlier = message();
    let found = json!({
        "number": 41,
        "labels": [],
        "title": earlier.title,
        "body": earlier.text,
    });
    let replies = vec![
        // The first report gets no answer, and the issues cannot be read.
        None,
        Some((500, json!({}))),
        // The second press, with another text: the first report is there.
        Some((200, json!([found]))),
        Some((201, json!({ "number": 42, "labels": [] }))),
    ];
    let (github, requests) = server(replies).await;
    let outbox = Outbox::default();
    assert_eq!(
        outbox.send(&github, earlier.clone()).await,
        Outcome::Uncertain { looked: false }
    );
    outbox.forget();
    let changed = Message {
        text: format!("{}\n\nAnd one more thing.", earlier.text),
        ..earlier
    };
    assert_eq!(
        outbox.send(&github, changed).await,
        Outcome::Sent {
            number: 42,
            held: false
        }
    );
    let requests = requests.lock().unwrap();
    let posts = requests
        .iter()
        .filter(|request| request.starts_with("POST "))
        .count();
    assert_eq!(posts, 2, "{requests:?}");
}
