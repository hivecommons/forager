//! First-run prerequisite and sign-in checks: `forager-core`'s, which the
//! pages of this server read through its commands, so the first-run page
//! shows the same checks in a browser tab. What is this crate's own is
//! only what wraps the checks: the commands of `crate::commands` and the
//! sign-in orchestration of `crate::signin`.

pub use forager_core::setup::*;
