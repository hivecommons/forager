use super::*;
use crate::service::state_machine::ServiceStateMachine;
use crate::state::HiveRef;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};

const NORD: &str = include_str!("themes/nord.css");

/// A hive on this computer that answers every request with `status` and
/// `body`, and how often it was asked. Each request has to be for the skin.
fn hive(status: &'static str, body: String) -> (ForagerState, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("ws://{}/contribute", listener.local_addr().unwrap());
    let times = Arc::new(AtomicUsize::new(0));
    let count = times.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = [0; 2048];
            let read = stream.read(&mut request).unwrap();
            let request = String::from_utf8_lossy(&request[..read]).to_lowercase();
            assert!(request.starts_with("get /api/theme.css http"), "{request}");
            assert!(!request.contains("authorization") && !request.contains("cookie"));
            count.fetch_add(1, Ordering::SeqCst);
            let head = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\n", body.len());
            let _ = stream.write_all(format!("{head}connection: close\r\n\r\n{body}").as_bytes());
        }
    });
    (working_for(&address), times)
}

fn working_for(address: &str) -> ForagerState {
    let mut state = ServiceStateMachine::initial_state();
    state.hive = Some(HiveRef {
        hub_url: address.to_string(),
        hive_name: "bees".to_string(),
        description: None,
        open_work_count: 0,
    });
    state
}

#[tokio::test]
async fn the_hives_skin_is_worn_and_asked_for_once() {
    let (state, times) = hive("200 OK", NORD.to_string());
    let wearing = Wearing::default();
    let nord = Skin::built_in("nord").unwrap().stylesheet();
    assert_eq!(wearing.stylesheet(Some(&state)).await, nord);
    assert_eq!(wearing.stylesheet(Some(&state)).await, nord);
    assert_eq!(times.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_chosen_skin_is_worn_for_every_hive_and_asks_none() {
    let (mut state, times) = hive("200 OK", NORD.to_string());
    let wearing = Wearing::default();
    state.skin = Some("terminal".into());
    let terminal = Skin::built_in("terminal").unwrap().stylesheet();
    assert_eq!(wearing.stylesheet(Some(&state)).await, terminal);
    for own in [NORMAL, "a skin of a later version"] {
        state.skin = Some(own.into());
        assert_eq!(wearing.stylesheet(Some(&state)).await, "", "{own}");
    }
    assert_eq!(times.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_hive_without_a_usable_skin_changes_nothing() {
    let normal = include_str!("themes/hive-dark.css").to_string();
    let long = format!("{NORD}{}", " ".repeat(MOST_BYTES));
    for (status, body) in [
        ("200 OK", normal),
        ("200 OK", "<html>not a skin</html>".to_string()),
        ("200 OK", long),
        ("404 Not Found", NORD.to_string()),
        ("500 Internal Server Error", NORD.to_string()),
        ("302 Found\r\nlocation: /elsewhere", NORD.to_string()),
    ] {
        let (state, _) = hive(status, body);
        assert_eq!(Wearing::default().stylesheet(Some(&state)).await, "", "{status}");
    }
}

#[tokio::test]
async fn without_a_hive_or_with_one_that_was_not_accepted_none_is_asked() {
    let wearing = Wearing::default();
    assert_eq!(wearing.stylesheet(None).await, "");
    assert_eq!(wearing.stylesheet(Some(&ServiceStateMachine::initial_state())).await, "");
    let (mut state, times) = hive("200 OK", NORD.to_string());
    state.http_unaccepted = true;
    assert_eq!(wearing.stylesheet(Some(&state)).await, "");
    assert_eq!(times.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_page_does_not_wait_long_for_a_silent_hive() {
    // It takes the connection and says nothing.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let state = working_for(&format!("ws://{}/contribute", listener.local_addr().unwrap()));
    let wearing = Wearing::default();
    let start = Instant::now();
    assert_eq!(wearing.stylesheet(Some(&state)).await, "");
    assert_eq!(wearing.stylesheet(Some(&state)).await, "");
    assert!(start.elapsed() < PAGE_WAITS * 2);
}

#[tokio::test]
async fn a_hive_that_stops_answering_keeps_its_skin() {
    let (state, times) = hive("500 Internal Server Error", String::new());
    let wearing = Wearing::default();
    let base = HiveAddress::parse(&state.hive.as_ref().unwrap().hub_url).unwrap().base();
    let long_ago = Instant::now().checked_sub(KEPT).unwrap();
    let kept = Asked { at: long_ago, stylesheet: "kept".into() };
    wearing.0.lock().unwrap().insert(base, kept);
    assert_eq!(wearing.stylesheet(Some(&state)).await, "kept");
    while times.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(wearing.stylesheet(Some(&state)).await, "kept");
}
