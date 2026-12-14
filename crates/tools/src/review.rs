//! Pending file changes. In review mode, `write` and `edit` propose a change
//! instead of touching the disk; a client accepts or rejects it.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

use crate::{Jail, ToolError};

#[derive(Debug, Clone, Serialize)]
pub struct ProposedChange {
    pub id: u64,
    /// Path relative to the workspace.
    pub path: String,
    /// Missing for a new file.
    pub before: Option<String>,
    pub after: String,
    /// `create` or `update`.
    pub kind: String,
}

#[derive(Debug)]
pub struct ReviewQueue {
    root: PathBuf,
    next: AtomicU64,
    pending: Mutex<Vec<ProposedChange>>,
}

impl ReviewQueue {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            next: AtomicU64::new(1),
            pending: Mutex::new(Vec::new()),
        }
    }

    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    /// Records the change. The path is jailed now, so acceptance cannot escape.
    pub fn propose(
        &self,
        path: &str,
        before: Option<String>,
        after: String,
    ) -> Result<ProposedChange, ToolError> {
        let jail = Jail::new(&self.root)?;
        let resolved = jail.resolve(path, true)?;
        let relative = resolved
            .strip_prefix(jail.root())
            .unwrap_or(&resolved)
            .display()
            .to_string();
        let change = ProposedChange {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            path: relative,
            kind: if before.is_some() { "update" } else { "create" }.to_string(),
            before,
            after,
        };
        self.pending
            .lock()
            .map_err(|_| ToolError::Invalid("review queue poisoned".into()))?
            .push(change.clone());
        Ok(change)
    }

    pub fn list(&self) -> Vec<ProposedChange> {
        self.pending
            .lock()
            .map(|pending| pending.clone())
            .unwrap_or_default()
    }

    pub fn accept(&self, id: u64) -> Result<ProposedChange, ToolError> {
        let change = self.take(id)?;
        let jail = Jail::new(&self.root)?;
        let resolved = jail.resolve(&change.path, true)?;
        if let Some(parent) = resolved.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&resolved, &change.after)?;
        // TOCTOU: a symlink could have appeared since the proposal.
        let written = resolved.canonicalize()?;
        jail.verify(&written, &change.path)?;
        Ok(change)
    }

    pub fn reject(&self, id: u64) -> Result<ProposedChange, ToolError> {
        self.take(id)
    }

    pub fn accept_all(&self) -> Result<usize, ToolError> {
        let ids = self
            .list()
            .into_iter()
            .map(|change| change.id)
            .collect::<Vec<_>>();
        for id in &ids {
            self.accept(*id)?;
        }
        Ok(ids.len())
    }

    pub fn reject_all(&self) -> usize {
        match self.pending.lock() {
            Ok(mut pending) => {
                let count = pending.len();
                pending.clear();
                count
            }
            Err(_) => 0,
        }
    }

    fn take(&self, id: u64) -> Result<ProposedChange, ToolError> {
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| ToolError::Invalid("review queue poisoned".into()))?;
        let index = pending
            .iter()
            .position(|change| change.id == id)
            .ok_or_else(|| ToolError::Invalid(format!("unknown change #{id}")))?;
        Ok(pending.remove(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acceptance_writes_and_rejection_leaves_no_byte() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(temp.path().join("a.txt"), "avant").expect("write");
        let queue = ReviewQueue::new(temp.path());
        let accepted = queue
            .propose("a.txt", Some("avant".into()), "après".into())
            .expect("propose");
        let rejected = queue
            .propose("b.txt", None, "nouveau".into())
            .expect("propose");
        assert_eq!(queue.list().len(), 2);
        assert_eq!(accepted.kind, "update");
        assert_eq!(rejected.kind, "create");

        queue.accept(accepted.id).expect("accept");
        assert_eq!(
            std::fs::read_to_string(temp.path().join("a.txt")).expect("read"),
            "après"
        );
        queue.reject(rejected.id).expect("reject");
        assert!(!temp.path().join("b.txt").exists());
        assert!(queue.list().is_empty());
    }

    #[test]
    fn rejects_paths_outside_the_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        let queue = ReviewQueue::new(temp.path());
        assert!(queue.propose("../escape", None, "x".into()).is_err());
        assert!(queue.propose("/etc/passwd", None, "x".into()).is_err());
    }

    #[test]
    fn accept_all_is_deterministic() {
        let temp = tempfile::tempdir().expect("tempdir");
        let queue = ReviewQueue::new(temp.path());
        queue.propose("one.txt", None, "1".into()).expect("one");
        queue.propose("two.txt", None, "2".into()).expect("two");
        assert_eq!(queue.accept_all().expect("accept all"), 2);
        assert_eq!(
            std::fs::read_to_string(temp.path().join("two.txt")).expect("read"),
            "2"
        );
    }
}
