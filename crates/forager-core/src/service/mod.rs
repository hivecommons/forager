//! What the background service does with the relay: start and supervise it
//! within the quota reserve, and say when a newer Forager is out.

pub mod pause;
pub mod policy;
pub mod quit;
pub mod relay;
pub mod update_check;
