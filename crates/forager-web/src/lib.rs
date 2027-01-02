//! Forager in the browser: a web server on this computer only, over
//! `forager-core`, that serves the pages of `ui/` and answers the commands
//! they call, as the window process does. See `docs/browser.md`.

pub mod commands;
pub mod feedback;
pub mod guard;
pub mod launch;
pub mod link;
pub mod logging;
pub mod pages;
pub mod peer;
pub mod secret;
pub mod serve;
pub mod server;
pub mod service;
pub mod session;
pub mod signals;
pub mod setup;
pub mod signin;
#[cfg(test)]
mod test_env;
pub mod watch;
