//! Append-only JSONL sessions and XDG paths.

pub mod paths;
pub mod session;

pub use paths::{cache_dir, config_dir, data_dir, out_dir, project_hash, sessions_root};
pub use session::{SessionEvent, SessionStore, StoreError};
