//! A stand-in that builds and does nothing, to see the tests fail.

/// What Forager knows to be private, to be found in the log.
#[derive(Default)]
pub struct Private {
    pub homes: Vec<String>,
    /// The user's name on this computer, and the computer's.
    pub user: Vec<String>,
    pub computer: Vec<String>,
    pub logins: Vec<String>,
    /// The addresses of hives and hubs, without `https://`.
    pub addresses: Vec<String>,
    pub hives: Vec<String>,
    pub relays: Vec<String>,
    pub repositories: Vec<String>,
}
