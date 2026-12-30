use super::*;
use axum::routing::get;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const SHORT: Duration = Duration::from_millis(200);

/// A server on `127.0.0.1` with a short header read timeout, and the sender
/// that shuts it down.
async fn start(router: Router) -> (std::net::SocketAddr, tokio::sync::oneshot::Sender<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(serve_with(
        OwnUser(listener),
        router,
        async move {
            let _ = stopped.await;
        },
        SHORT,
    ));
    (address, stop)
}

async fn read_all(stream: &mut tokio::net::TcpStream) -> String {
    let mut answer = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut answer))
        .await
        .expect("the server kept the connection open")
        .unwrap();
    String::from_utf8_lossy(&answer).into_owned()
}

#[tokio::test]
async fn a_connection_that_never_finishes_its_headers_is_closed() {
    let (address, _stop) = start(Router::new().route("/", get(|| async { "ok" }))).await;
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: 127")
        .await
        .unwrap();
    let answer = read_all(&mut stream).await;
    assert!(!answer.contains("ok"), "{answer}");
}

#[tokio::test]
async fn an_answer_may_take_longer_than_the_headers_may() {
    let slow = || async {
        tokio::time::sleep(SHORT * 3).await;
        "late"
    };
    let (address, _stop) = start(Router::new().route("/", get(slow))).await;
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let answer = read_all(&mut stream).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.ends_with("late"), "{answer}");
}

#[tokio::test]
async fn the_server_ends_after_the_answer_it_is_giving() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let slow = || async {
        tokio::time::sleep(SHORT).await;
        "finished"
    };
    let server = tokio::spawn(serve(
        OwnUser(listener),
        Router::new().route("/", get(slow)),
        async move {
            let _ = stopped.await;
        },
    ));
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        .await
        .unwrap();
    tokio::time::sleep(SHORT / 4).await;
    stop.send(()).unwrap();
    let answer = read_all(&mut stream).await;
    assert!(answer.ends_with("finished"), "{answer}");
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("the server did not end")
        .unwrap();
    assert!(tokio::net::TcpStream::connect(address).await.is_err());
}
