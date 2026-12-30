//! First-run prerequisite and sign-in checks: `forager-core`'s, which the
//! browser version answers its pages from too, so the first-run page reads
//! the same in the window as it does in a browser tab. What is the window's
//! own is only what wraps the checks: the Tauri commands of
//! `crate::commands` and the sign-in orchestration around them.

pub use forager_core::setup::*;
