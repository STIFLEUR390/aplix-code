//! Paths under XDG directories; `APLIX_*_DIR` overrides keep tests off the
//! real user directories.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).map(PathBuf::from)
}

pub fn config_dir() -> PathBuf {
    env_path("APLIX_CONFIG_DIR")
        .or_else(|| dirs::config_dir().map(|d| d.join("aplix-code")))
        .unwrap_or_else(|| PathBuf::from(".aplix-config"))
}

pub fn data_dir() -> PathBuf {
    env_path("APLIX_DATA_DIR")
        .or_else(|| dirs::data_dir().map(|d| d.join("aplix-code")))
        .unwrap_or_else(|| PathBuf::from(".aplix-data"))
}

pub fn cache_dir() -> PathBuf {
    env_path("APLIX_CACHE_DIR")
        .or_else(|| dirs::cache_dir().map(|d| d.join("aplix-code")))
        .unwrap_or_else(|| PathBuf::from(".aplix-cache"))
}

pub fn sessions_root() -> PathBuf {
    data_dir().join("sessions")
}

pub fn out_dir() -> PathBuf {
    cache_dir().join("out")
}

/// A project is identified by its canonical path, never by its location in a
/// list: moving a checkout must not inherit another project's sessions.
pub fn project_hash(workspace: &Path) -> String {
    let canonical = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let digest = Sha256::digest(canonical.to_string_lossy().as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}
