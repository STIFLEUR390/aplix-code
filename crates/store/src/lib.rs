//! Append-only JSONL sessions and XDG paths.

pub mod paths;
pub mod session;
pub mod trust;

#[cfg(test)]
pub(crate) mod test_support;

pub use paths::{cache_dir, config_dir, data_dir, out_dir, project_hash, sessions_root};
pub use session::{SessionEvent, SessionStore, StoreError, VerifyReport};
