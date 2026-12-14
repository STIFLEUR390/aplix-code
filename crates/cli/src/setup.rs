use std::path::{Path, PathBuf};

/// Session file for `--resume`-style commands, without opening an engine.
pub fn session_path(workspace: &Path, id: &str) -> PathBuf {
    aplix_store::sessions_root()
        .join(aplix_store::project_hash(workspace))
        .join(format!("{id}.jsonl"))
}
