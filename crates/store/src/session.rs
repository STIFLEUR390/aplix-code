use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use aplix_proto::{Block, Role, Turn};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("session io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("session json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("session not found: {0}")]
    NotFound(String),
}

/// One appended line. `seq` is strictly increasing and never rewritten.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionEvent {
    pub seq: u64,
    pub ts: i64,
    pub kind: String,
    pub body: Value,
}

#[derive(Debug)]
pub struct SessionStore {
    path: PathBuf,
    seq: u64,
}

impl SessionStore {
    pub fn create(workspace: &Path) -> Result<Self, StoreError> {
        Self::create_in(&paths::sessions_root(), workspace)
    }

    pub fn create_in(root: &Path, workspace: &Path) -> Result<Self, StoreError> {
        let dir = root.join(paths::project_hash(workspace));
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}.jsonl", new_id()));
        fs::write(&path, "")?;
        Ok(Self { path, seq: 0 })
    }

    pub fn open(path: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let path = path.into();
        if !path.is_file() {
            return Err(StoreError::NotFound(path.display().to_string()));
        }
        let seq = last_seq(&path)?;
        Ok(Self { path, seq })
    }

    /// Resume by session id inside the project of `workspace`.
    pub fn open_in(root: &Path, workspace: &Path, id: &str) -> Result<Self, StoreError> {
        let path = root
            .join(paths::project_hash(workspace))
            .join(format!("{id}.jsonl"));
        Self::open(path)
    }

    /// Most recent session of that project, if any.
    pub fn last(workspace: &Path) -> Result<Option<Self>, StoreError> {
        Self::last_in(&paths::sessions_root(), workspace)
    }

    pub fn last_in(root: &Path, workspace: &Path) -> Result<Option<Self>, StoreError> {
        let dir = root.join(paths::project_hash(workspace));
        let mut files = match fs::read_dir(&dir) {
            Ok(entries) => entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
                .collect::<Vec<_>>(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        files.sort();
        match files.pop() {
            Some(path) => Self::open(path).map(Some),
            None => Ok(None),
        }
    }

    /// A fork starts with a `parent` line, then replays the source history with
    /// fresh sequence numbers.
    pub fn fork(source: &SessionStore) -> Result<Self, StoreError> {
        Self::fork_in(&paths::sessions_root(), source)
    }

    pub fn fork_in(_root: &Path, source: &SessionStore) -> Result<Self, StoreError> {
        let parent = source.id().to_string();
        let dir = source
            .path()
            .parent()
            .ok_or_else(|| StoreError::NotFound(source.path().display().to_string()))?;
        let path = dir.join(format!("{}.jsonl", new_id()));
        fs::write(&path, "")?;
        let mut fork = Self { path, seq: 0 };
        fork.append("meta", serde_json::json!({"parent": parent}))?;
        for event in source.events()? {
            fork.append(&event.kind, event.body)?;
        }
        Ok(fork)
    }

    pub fn id(&self) -> &str {
        self.path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("session")
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn append(&mut self, kind: &str, body: Value) -> Result<SessionEvent, StoreError> {
        self.seq += 1;
        let event = SessionEvent {
            seq: self.seq,
            ts: now_secs(),
            kind: kind.to_string(),
            body,
        };
        let mut file = OpenOptions::new().append(true).open(&self.path)?;
        writeln!(file, "{}", serde_json::to_string(&event)?)?;
        file.flush()?;
        Ok(event)
    }

    pub fn append_turn(&mut self, turn: &Turn) -> Result<SessionEvent, StoreError> {
        let kind = match turn.role {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
            Role::System => "system",
        };
        let body = if turn.role == Role::User && turn.blocks.len() == 1 {
            match &turn.blocks[0] {
                Block::Text { text } => serde_json::json!({"text": text}),
                _ => serde_json::json!({"blocks": turn.blocks}),
            }
        } else {
            serde_json::json!({"blocks": turn.blocks})
        };
        self.append(kind, body)
    }

    pub fn events(&self) -> Result<Vec<SessionEvent>, StoreError> {
        read_events(&self.path)
    }

    /// Rebuild the full history, tool calls included, for `--continue` and
    /// `--resume`.
    pub fn replay(&self) -> Result<Vec<Turn>, StoreError> {
        let mut turns = Vec::new();
        for event in self.events()? {
            match event.kind.as_str() {
                "user" => {
                    let text = event.body["text"].as_str().unwrap_or_default().to_string();
                    turns.push(Turn::text(Role::User, text));
                }
                "assistant" | "tool" | "system" => {
                    let role = match event.kind.as_str() {
                        "assistant" => Role::Assistant,
                        "tool" => Role::Tool,
                        _ => Role::System,
                    };
                    let blocks: Vec<Block> =
                        serde_json::from_value(event.body["blocks"].clone()).unwrap_or_default();
                    if !blocks.is_empty() {
                        turns.push(Turn::new(role, blocks));
                    }
                }
                _ => {}
            }
        }
        Ok(turns)
    }
}

fn new_id() -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{millis:013}-{}-{counter}", std::process::id())
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn last_seq(path: &Path) -> Result<u64, StoreError> {
    Ok(read_events(path)?
        .last()
        .map(|event| event.seq)
        .unwrap_or(0))
}

fn read_events(path: &Path) -> Result<Vec<SessionEvent>, StoreError> {
    let text = fs::read_to_string(path)?;
    let mut events = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        // A torn last line (crash mid-write) must not kill the session.
        match serde_json::from_str::<SessionEvent>(line) {
            Ok(event) => events.push(event),
            Err(error) => tracing::warn!("skipping corrupt session line: {error}"),
        }
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    #[test]
    fn append_is_append_only_with_increasing_seq() {
        let temp = temp();
        let mut store = SessionStore::create_in(temp.path(), temp.path()).expect("create");
        store
            .append("user", json!({"text": "salut"}))
            .expect("append");
        store
            .append("assistant", json!({"blocks": []}))
            .expect("append");
        let text = fs::read_to_string(store.path()).expect("read");
        assert_eq!(text.lines().count(), 2);
        let events = store.events().expect("events");
        assert_eq!(events[0].seq, 1);
        assert_eq!(events[1].seq, 2);
    }

    #[test]
    fn reopen_continues_seq_and_replays_tool_calls() {
        let temp = temp();
        let mut store = SessionStore::create_in(temp.path(), temp.path()).expect("create");
        let path = store.path().to_path_buf();
        store
            .append_turn(&Turn::text(Role::User, "lis a"))
            .expect("user");
        store
            .append_turn(&Turn::new(
                Role::Assistant,
                vec![Block::ToolCall {
                    id: "call_1".into(),
                    name: "read".into(),
                    args: json!({"path": "a"}),
                }],
            ))
            .expect("assistant");
        store
            .append_turn(&Turn::new(
                Role::Tool,
                vec![Block::tool_result("call_1", "contenu", false)],
            ))
            .expect("tool");

        let mut reopened = SessionStore::open(&path).expect("open");
        assert_eq!(reopened.seq(), 3);
        reopened
            .append("user", json!({"text": "suite"}))
            .expect("append");

        let turns = reopened.replay().expect("replay");
        assert_eq!(turns.len(), 4);
        assert!(matches!(&turns[1].blocks[0], Block::ToolCall { id, .. } if id == "call_1"));
        assert!(
            matches!(&turns[2].blocks[0], Block::ToolResult { call_id, .. } if call_id == "call_1")
        );
    }

    #[test]
    fn fork_copies_history_and_points_to_parent() {
        let temp = temp();
        let mut source = SessionStore::create_in(temp.path(), temp.path()).expect("create");
        source
            .append_turn(&Turn::text(Role::User, "un"))
            .expect("user");
        let fork = SessionStore::fork_in(temp.path(), &source).expect("fork");
        assert_ne!(fork.id(), source.id());
        let events = fork.events().expect("events");
        assert_eq!(events[0].kind, "meta");
        assert_eq!(events[0].body["parent"], source.id());
        assert_eq!(fork.replay().expect("replay").len(), 1);
    }

    #[test]
    fn last_returns_most_recent_session() {
        let temp = temp();
        let first = SessionStore::create_in(temp.path(), temp.path()).expect("create");
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second = SessionStore::create_in(temp.path(), temp.path()).expect("create");
        let last = SessionStore::last_in(temp.path(), temp.path())
            .expect("last")
            .expect("some");
        assert_eq!(last.id(), second.id());
        assert_ne!(last.id(), first.id());
    }
}
