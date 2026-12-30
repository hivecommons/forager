//! First-run prerequisite and sign-in checks: `forager-core`'s, which the
//! window answers its pages from too, so the first-run page reads the same
//! in a browser tab as it did in the window. What is the browser version's
//! own is only what wraps the checks: the commands of `crate::commands`
//! and the sign-in orchestration of `crate::signin`.

pub use forager_core::setup::*;
