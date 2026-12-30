//! What Forager asks a hive for about finished tasks, and what it makes of
//! the answer. The hive and GitHub are servers on this computer.

use super::*;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Answer one request with `head`, the status line and any headers, and
/// `body`. Gives the address and the request that came in.
async fn serve(head: &str, body: String) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let length = body.len();
    let answer =
        format!("HTTP/1.1 {head}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}");
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(stream.read_u8().await.unwrap());
        }
        // A client that has read enough hangs up.
        let _ = stream.write_all(answer.as_bytes()).await;
        String::from_utf8(request).unwrap()
    });
    (base, server)
}

/// The tasks of `octocat` in a hive's answer with `runs`.
async fn tasks_of(runs: Value) -> Vec<FinishedTask> {
    let (base, _) = serve("200 OK", json!({ "runs": runs }).to_string()).await;
    ask(&base, "octocat", 7).await.unwrap().0
}

/// The one task in a hive's answer with the record `run` of `octocat`.
async fn task_of(mut run: Value) -> FinishedTask {
    run["username"] = json!("octocat");
    let mut tasks = tasks_of(json!([run])).await;
    assert_eq!(tasks.len(), 1, "the tasks in the answer");
    tasks.remove(0)
}

async fn signed_in(login: &str) -> GitHubLogin {
    GitHubLogin::SignedIn(login.to_string())
}

#[tokio::test]
async fn the_hive_is_asked_for_the_work_of_the_contributor_who_is_signed_in() {
    let config = tempfile::tempdir().unwrap();
    std::fs::create_dir(config.path().join("gh")).unwrap();
    let hosts = "github.com: {user: octocat, oauth_token: fixture-token}";
    std::fs::write(config.path().join("gh/hosts.yml"), hosts).unwrap();
    let scopes = "200 OK\r\nx-oauth-scopes: repo, read:org";
    let (github, _) = serve(scopes, r#"{"login":"octocat"}"#.into()).await;
    let user = format!("{github}/user");
    let gh = tokio::process::Command::new("false");
    let login = auth::github_login_with(Some(config.path()), gh, &user);

    let runs = json!({ "runs": [
        { "username": "octocat", "number": 3, "outcome": "completed" },
        { "username": "someone-else", "number": 2, "outcome": "completed" },
        { "username": "OctoCat", "number": 1, "outcome": "completed" },
        { "number": 4, "outcome": "completed" },
    ]});
    let (hive, asked) = serve("200 OK", runs.to_string()).await;
    let Activity::Tasks {
        hive: name,
        tasks,
        more,
    } = read("bees", Ok(hive), login, 7).await
    else {
        panic!("the tasks were not read");
    };

    assert_eq!(name, "bees");
    assert_eq!(
        tasks.iter().map(|t| t.number).collect::<Vec<_>>(),
        [Some(3), Some(1)]
    );
    assert!(!more);
    let request = asked.await.unwrap().to_lowercase();
    let line = request.lines().next().unwrap();
    assert_eq!(
        line,
        "get /api/contribute/runs?username=octocat&days=7&limit=500 http/1.1"
    );
    assert!(
        !request.contains("authorization"),
        "the hive was sent a credential"
    );
}

#[tokio::test]
async fn the_login_can_come_from_the_github_command_line_too() {
    let mut gh = tokio::process::Command::new("sh");
    gh.args(["-c", "echo octocat"]);
    let login = auth::github_login_with(None, gh, "http://127.0.0.1:0/user").await;
    assert!(
        login == GitHubLogin::SignedIn("octocat".into()),
        "the login gh printed"
    );

    let gh = tokio::process::Command::new("false");
    let login = auth::github_login_with(None, gh, "http://127.0.0.1:0/user").await;
    assert!(
        login == GitHubLogin::SignedOut,
        "no login without a sign-in"
    );
}

/// A hive answers a request without a login with everybody's tasks.
#[tokio::test]
async fn without_a_usable_login_the_hive_is_never_asked() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    for login in ["", " ", "octo cat", "octocat&username=", "octo\ncat"] {
        let answer = read("bees", Ok(base.clone()), signed_in(login), 7).await;
        assert_eq!(
            answer,
            Activity::NoAnswer {
                hive: "bees".into()
            },
            "{login:?}"
        );
    }
    let hive = || "bees".to_string();
    for (login, expected) in [
        (GitHubLogin::SignedOut, Activity::SignedOut { hive: hive() }),
        (
            GitHubLogin::Unverified,
            Activity::SignInUnverified { hive: hive() },
        ),
    ] {
        assert_eq!(
            read("bees", Ok(base.clone()), async { login }, 7).await,
            expected
        );
    }
    let asked = tokio::time::timeout(Duration::from_millis(100), listener.accept()).await;
    assert!(asked.is_err(), "the hive was asked without a login");
}

#[tokio::test]
async fn each_outcome_is_told_apart() {
    use TaskResult::*;
    let issue = |more: Value| {
        let mut run = json!({ "repo": "example-org/app", "number": 7, "outcome": "completed" });
        run.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        run
    };
    let fix = |more: Value| {
        let mut run = issue(json!({ "kind": "fix-pr", "fix_prs": ["example-org/app#7"] }));
        run.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        run
    };
    let pr = "https://github.com/example-org/app/pull/9";
    let verdict = |verdict: &str| issue(json!({ "verdict": verdict }));
    let failed = |more: Value| {
        let mut run = issue(more);
        run["outcome"] = json!("failed");
        run
    };
    // The record, then the result, the pull requests to link to, and why.
    for (run, result, links, why) in [
        (
            issue(json!({ "pr_url": pr, "pr_verified": true })),
            Finished,
            vec![9],
            None,
        ),
        (issue(json!({ "pr_url": pr })), Finished, vec![], None),
        (
            issue(json!({ "no_result": true, "pr_url": pr, "pr_verified": true })),
            NoResult,
            vec![],
            None,
        ),
        (
            issue(json!({ "verdict": "no_work_needed", "verdict_reason_kind": "already_done" })),
            Finished,
            vec![],
            Some("already fixed"),
        ),
        (
            issue(json!({ "verdict": "no_work_needed", "verdict_reason": "The page\nis gone." })),
            Finished,
            vec![],
            Some("The page is gone."),
        ),
        (
            verdict("no_work_needed"),
            Finished,
            vec![],
            Some("no change was needed"),
        ),
        (
            verdict("needs_decision"),
            Finished,
            vec![],
            Some("a maintainer has to decide first"),
        ),
        (
            verdict("wrong_base"),
            Finished,
            vec![],
            Some("the change belongs on another branch"),
        ),
        (
            verdict("blocked"),
            Finished,
            vec![],
            Some("it waits for something outside the repository"),
        ),
        (
            fix(json!({ "fix_push": "pushed" })),
            Finished,
            vec![7],
            None,
        ),
        (fix(json!({})), Finished, vec![7], None),
        (
            fix(json!({ "fix_push": "not_pushed" })),
            NoResult,
            vec![7],
            None,
        ),
        // A repair that the verdict ended without a change: finished, with
        // the reason, and counted — not one without a result.
        (
            fix(json!({ "fix_push": "not_pushed", "verdict": "no_work_needed" })),
            Finished,
            vec![7],
            Some("no change was needed"),
        ),
        (
            fix(json!({
                "fix_push": "not_pushed", "verdict": "no_work_needed",
                "verdict_reason": "The pull request\nis green."
            })),
            Finished,
            vec![7],
            Some("The pull request is green."),
        ),
        (
            fix(json!({
                "fix_push": "not_pushed", "verdict": "no_work_needed",
                "verdict_reason_kind": "already_done"
            })),
            Finished,
            vec![7],
            Some("already fixed"),
        ),
        // A push that was refused is a failure, not a change that was not
        // needed.
        (
            fix(json!({ "fix_push": "refused", "verdict": "no_work_needed" })),
            NoResult,
            vec![7],
            None,
        ),
        (
            fix(json!({ "outcome": "blocked", "fix_push": "refused" })),
            Failed,
            vec![7],
            Some("GitHub refused the push"),
        ),
        (
            issue(json!({ "outcome": "abandoned", "abandon_cause": "handback" })),
            HandedBack,
            vec![],
            Some("the relay asked for other work"),
        ),
        (
            issue(json!({ "outcome": "abandoned", "abandon_cause": "disconnect" })),
            HandedBack,
            vec![],
            Some("the relay lost its connection"),
        ),
        (
            issue(json!({ "outcome": "abandoned", "abandon_cause": "release" })),
            HandedBack,
            vec![],
            None,
        ),
        (
            failed(json!({ "failure_reason": "memory_limit", "reason": "exit 137" })),
            Failed,
            vec![],
            Some("the container ran out of memory"),
        ),
        (
            failed(json!({ "reason": "exit 1" })),
            Failed,
            vec![],
            Some("exit 1"),
        ),
        (failed(json!({})), Failed, vec![], None),
        (
            issue(json!({ "outcome": "invented-later" })),
            Unknown,
            vec![],
            None,
        ),
    ] {
        let task = task_of(run.clone()).await;
        assert_eq!(task.result, result, "{run}");
        let numbers: Vec<u64> = task.pull_requests.iter().map(|p| p.number).collect();
        assert_eq!(numbers, links, "{run}");
        assert_eq!(task.why.as_deref(), why, "{run}");
        assert_eq!(task.opened_pull_request, links == [9], "{run}");
    }
}

#[tokio::test]
async fn only_a_pull_request_on_github_is_linked() {
    for (address, linked) in [
        ("https://github.com/example-org/app/pull/9", true),
        ("https://github.com/example-org/app/pull/9/", true),
        ("http://github.com/example-org/app/pull/9", false),
        (
            "https://github.com.example.com/example-org/app/pull/9",
            false,
        ),
        (
            "https://github.com@example.com/example-org/app/pull/9",
            false,
        ),
        (
            "https://example.com/https://github.com/example-org/app/pull/9",
            false,
        ),
        ("https://github.com/example-org/../pull/9", false),
        ("https://github.com/example-org/app/x/pull/9", false),
        (
            "https://github.com/example-org/app/pull/9?next=https://example.com",
            false,
        ),
        ("https://github.com/example-org/app/pull/9#x", false),
        ("https://github.com/example-org/app/pull/+9", false),
        ("https://github.com/example-org/app/pull/0", false),
        ("https://github.com/example-org/app/issues/9", false),
        (
            "javascript:alert(1)//https://github.com/example-org/app/pull/9",
            false,
        ),
        ("", false),
    ] {
        let run = json!({ "outcome": "completed", "pr_verified": true, "pr_url": address });
        let task = task_of(run).await;
        let expected = PullRequest {
            repository: "example-org/app".into(),
            number: 9,
        };
        let expected = if linked { vec![expected] } else { vec![] };
        assert_eq!(task.pull_requests, expected, "{address}");
    }
}

#[tokio::test]
async fn a_strange_record_does_not_break_the_list() {
    let long = "word ".repeat(1000);
    let tasks = tasks_of(json!([
        null,
        "text",
        { "username": 5 },
        { "username": "octocat" },
        {
            "username": "octocat", "ts": 5, "repo": ["x"], "number": "7", "outcome": "failed",
            "reason": long, "duration_s": "long", "model": {}, "kind": "fix-pr",
            "fix_prs": ["example-org/app#8", "example-org/app", "../x#1", 5, "a b/c#2"],
        },
        { "username": "octocat", "repo": "../..", "number": -7, "duration_s": -1.0 },
    ]))
    .await;

    assert_eq!(tasks.len(), 3);
    assert_eq!(tasks[0].result, TaskResult::Unknown);
    let odd = &tasks[1];
    assert_eq!(
        (odd.ended_at.as_str(), odd.number, odd.seconds),
        ("", None, None)
    );
    assert_eq!((&odd.repository, &odd.model), (&None, &None));
    assert_eq!(odd.pull_requests.len(), 1);
    let why = odd.why.as_deref().unwrap();
    assert!(why.starts_with("word word") && why.len() <= 200, "{why}");
    let last = &tasks[2];
    assert_eq!(
        (&last.repository, last.number, last.seconds),
        (&None, None, None)
    );
}

#[tokio::test]
async fn an_answer_that_cannot_be_used_is_no_answer_and_the_log_does_not_get_the_login() {
    let redirect = "302 Found\r\nlocation: https://example.com/?username=octocat";
    let runs = r#"{"runs":[]}"#;
    let large = format!(r#"{{"runs":[],"more":"{}"}}"#, "x".repeat(MOST_BYTES));
    for (head, body) in [
        ("500 Internal Server Error", "octocat"),
        ("404 Not Found", runs),
        (redirect, runs),
        ("200 OK", "<html>octocat</html>"),
        ("200 OK", r#"{"username":"octocat"}"#),
        ("200 OK", large.as_str()),
    ] {
        let (base, _) = serve(head, body.into()).await;
        let error = match ask(&base, "octocat", 7).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("{head} was taken for a list of tasks"),
        };
        assert!(!error.contains("octocat"), "{error}");
    }

    // Nothing listens at this address any more.
    let closed = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let error = ask(&format!("http://{closed}"), "octocat", 7)
        .await
        .unwrap_err()
        .to_string();
    assert!(!error.contains("octocat"), "{error}");

    let none = Activity::NoAnswer {
        hive: "bees".into(),
    };
    let base = Err(HiveError::HttpFailed("no address".into()));
    assert_eq!(read("bees", base, signed_in("octocat"), 7).await, none);
}

#[tokio::test]
async fn a_full_answer_says_that_there_may_be_more() {
    let runs = vec![json!({ "username": "octocat", "outcome": "completed" }); MOST_TASKS];
    let (base, asked) = serve("200 OK", json!({ "runs": runs }).to_string()).await;
    let (tasks, more) = ask(&base, "octocat", 9999).await.unwrap();
    assert_eq!((tasks.len(), more), (MOST_TASKS, true));
    // The period has a limit.
    assert!(asked.await.unwrap().contains("&days=30&"));
}

/// The names ui/activity-model.ts reads.
#[tokio::test]
async fn the_window_gets_a_task_as_it_reads_it() {
    let task = task_of(json!({
        "ts": "2026-12-24T14:05:09Z", "repo": "example-org/app", "number": 7,
        "outcome": "completed", "pr_verified": true, "duration_s": 1381.6,
        "pr_url": "https://github.com/example-org/app/pull/9",
        "model": "claude-opus-5-5", "effort": "high", "pane_tail": ["not for the window"],
    }))
    .await;
    let answer = Activity::Tasks {
        hive: "bees".into(),
        tasks: vec![task],
        more: false,
    };
    assert_eq!(
        serde_json::to_value(answer).unwrap(),
        json!({
            "state": "tasks", "hive": "bees", "more": false,
            "tasks": [{
                "ended_at": "2026-12-24T14:05:09Z", "repository": "example-org/app", "number": 7,
                "result": "finished", "rework": false, "pushed": null,
                "opened_pull_request": true,
                "pull_requests": [{ "repository": "example-org/app", "number": 9 }],
                "why": null, "seconds": 1381, "model": "claude-opus-5-5", "effort": "high",
            }],
        })
    );
    let none = serde_json::to_value(Activity::NoHive).unwrap();
    assert_eq!(none, json!({ "state": "no_hive" }));
}

/// `default` is hive's word for an effort that the relay does not know, as for
/// Pi. "claude-sonnet-5.6, default" would tell a contributor nothing.
#[tokio::test]
async fn an_effort_that_is_not_known_is_left_out() {
    for (effort, shown) in [("default", None), ("low", Some("low"))] {
        let task = task_of(json!({
            "ts": "2026-12-24T14:05:09Z", "repo": "example-org/app", "number": 7,
            "outcome": "completed", "model": "anthropic/claude-sonnet-5.6", "effort": effort,
        }))
        .await;
        assert_eq!(task.effort.as_deref(), shown);
    }
}

/// Before the contributor accepts a connection without encryption, their
/// GitHub name is not looked up or sent.
#[tokio::test]
async fn an_http_hive_is_not_asked_before_that_is_accepted() {
    let hive = HiveRef {
        hive_name: "home".into(),
        hub_url: "http://127.0.0.1:9/contribute".into(),
        description: None,
        open_work_count: 0,
    };
    let answer = activity(Some(&hive), true, 7).await;
    assert_eq!(answer, Activity::HttpNotAccepted { hive: "home".into() });
}
