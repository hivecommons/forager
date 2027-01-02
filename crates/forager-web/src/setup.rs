//! First-run prerequisite and sign-in checks: `forager-core`'s, which owns
//! the checks, their sentences and their help. What is this crate's own is
//! only what wraps the checks: the commands of `crate::commands` and the
//! sign-in orchestration of `crate::signin`.

pub use forager_core::setup::*;
