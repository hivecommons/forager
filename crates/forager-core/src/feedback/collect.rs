//! A stand-in that builds and does nothing, to see the tests fail.

#[cfg(test)]
mod tests;

use super::facts::RelayFact;
use super::remove::Private;
use crate::state::ForagerState;

fn from_state(_state: Option<&ForagerState>) -> Private {
    Private::default()
}

fn relays(_state: &ForagerState) -> Vec<RelayFact> {
    Vec::new()
}

fn hivectl_version(_printed: Option<&str>) -> String {
    String::new()
}

fn containers(_docker: Option<&str>, _podman: Option<&str>) -> String {
    String::new()
}

fn distribution(_os_release: &str) -> String {
    String::new()
}
