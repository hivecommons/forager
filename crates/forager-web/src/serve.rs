//! Serving the connections of one origin.
//!
//! `axum::serve` gives its connections no timer, and hyper drops its own
//! default header read timeout without one, so a connection that never
//! finished its request headers was held for as long as Forager ran (#908).
//! Here each connection has a timer and a bound on reading the headers of a
//! request. Only the headers are bounded: an answer may take as long as it
//! needs, and the event stream of a tab (`GET /api/events`) lasts as long as
//! the tab.

use crate::peer::OwnUser;
use axum::Router;
use axum::serve::Listener;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use std::future::Future;
use std::pin::pin;
use std::time::Duration;

/// How long a connection may take to send the headers of a request, the
/// bound Hive Commons' other servers on this computer set too. A connection
/// kept open between requests is closed when no request starts in that time.
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Serve `router` on the connections `listener` hands on until `shutdown`
/// ends, then let every connection finish the answer it is giving.
pub async fn serve(listener: OwnUser, router: Router, shutdown: impl Future<Output = ()>) {
    serve_with(listener, router, shutdown, HEADER_READ_TIMEOUT).await
}

pub(crate) async fn serve_with(
    mut listener: OwnUser,
    router: Router,
    shutdown: impl Future<Output = ()>,
    header_read_timeout: Duration,
) {
    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(header_read_timeout);
    // Every connection holds a receiver of `ending`, to hear the shutdown,
    // and one of `open`, so that its end is seen: the server has ended when
    // no receiver of `open` is left.
    let (ending, ending_rx) = tokio::sync::watch::channel(());
    let (open, open_rx) = tokio::sync::watch::channel(());
    let mut shutdown = pin!(shutdown);
    loop {
        let (stream, _) = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = &mut shutdown => break,
        };
        let service = TowerToHyperService::new(router.clone());
        let builder = builder.clone();
        let mut ending = ending_rx.clone();
        let open = open_rx.clone();
        tokio::spawn(async move {
            let mut connection = pin!(builder.serve_connection(TokioIo::new(stream), service));
            let result = tokio::select! {
                result = connection.as_mut() => result,
                _ = ending.changed() => {
                    connection.as_mut().graceful_shutdown();
                    connection.await
                }
            };
            if let Err(e) = result {
                tracing::debug!("A connection ended: {e}");
            }
            drop(open);
        });
    }
    drop(listener);
    let _ = ending.send(());
    drop(open_rx);
    open.closed().await;
}

#[cfg(test)]
#[path = "serve_tests.rs"]
mod tests;
