//! Git worktrees: the isolation unit for parallel agents on the same repository.

use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, thiserror::Error)]
pub enum WorktreeError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("git failed: {0}")]
    Git(String),
    #[error("invalid session id: {0}")]
    InvalidId(String),
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: String,
}

/// `git worktree add <root>/<session-id> -b aplix/<session-id>`.
pub fn create(repo: &Path, session_id: &str, root: &Path) -> Result<Worktree, WorktreeError> {
    if session_id.is_empty()
        || !session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(WorktreeError::InvalidId(session_id.to_string()));
    }
    let path = root.join(session_id);
    let branch = format!("aplix/{session_id}");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let output = Command::new("git")
        .current_dir(repo)
        .args(["worktree", "add", "-b", &branch, &path.to_string_lossy()])
        .output()?;
    if !output.status.success() {
        return Err(WorktreeError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(Worktree { path, branch })
}

/// Removes the worktree and its branch. `force` discards uncommitted files.
pub fn remove(repo: &Path, path: &Path, branch: &str, force: bool) -> Result<(), WorktreeError> {
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    let path_arg = path.to_string_lossy().to_string();
    args.push(&path_arg);
    let output = Command::new("git").current_dir(repo).args(&args).output()?;
    if !output.status.success() {
        return Err(WorktreeError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    // The branch outlives the worktree; drop it in both cases (the work is in
    // the branch, and the caller asked to remove it).
    if let Some(name) = branch.strip_prefix("aplix/") {
        let _ = name;
    }
    let _ = Command::new("git")
        .current_dir(repo)
        .args(["branch", "-D", branch])
        .output()?;
    Ok(())
}

/// Parses a `Worktree` from RPC params (`path` + `branch`).
pub fn from_fields(path: &str, branch: &str) -> Worktree {
    Worktree {
        path: PathBuf::from(path),
        branch: branch.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("tempdir");
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .current_dir(temp.path())
                .args(args)
                .output()
                .expect("git");
            assert!(status.status.success(), "git {args:?}: {status:?}");
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "test"]);
        std::fs::write(temp.path().join("a.txt"), "a").expect("write");
        git(&["add", "-A"]);
        git(&["commit", "-qm", "init"]);
        temp
    }

    #[test]
    fn creates_and_removes_a_worktree_on_its_own_branch() {
        let temp = repo();
        let root = tempfile::tempdir().expect("worktrees");
        let worktree = create(temp.path(), "session-1", root.path()).expect("create");
        assert!(worktree.path.join("a.txt").is_file());
        assert_eq!(worktree.branch, "aplix/session-1");

        let branches = Command::new("git")
            .current_dir(temp.path())
            .args(["branch", "--list", "aplix/session-1"])
            .output()
            .expect("git");
        assert!(String::from_utf8_lossy(&branches.stdout).contains("aplix/session-1"));

        remove(temp.path(), &worktree.path, &worktree.branch, true).expect("remove");
        assert!(!worktree.path.exists());
        let branches = Command::new("git")
            .current_dir(temp.path())
            .args(["branch", "--list", "aplix/session-1"])
            .output()
            .expect("git");
        assert!(!String::from_utf8_lossy(&branches.stdout).contains("aplix/session-1"));
    }

    #[test]
    fn rejects_path_like_session_ids() {
        let temp = repo();
        let root = tempfile::tempdir().expect("worktrees");
        assert!(matches!(
            create(temp.path(), "../escape", root.path()),
            Err(WorktreeError::InvalidId(_))
        ));
    }
}
