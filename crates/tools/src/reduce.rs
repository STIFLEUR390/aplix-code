//! One generic reducer in phase 1: head + tail, full output kept on disk.
//!
//! The six specialised reducers (build/test/errors/grep/diff/tree) are a phase 2
//! feature; the contract here is already the one they will honour.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// ~4 000 tokens at 4 characters per token.
const LIMIT_CHARS: usize = 16_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reduced {
    pub text: String,
    pub full: Option<PathBuf>,
    pub truncated: bool,
}

pub fn reduce(text: String, out_dir: &Path) -> Reduced {
    if text.len() <= LIMIT_CHARS {
        return Reduced {
            text,
            full: None,
            truncated: false,
        };
    }
    let digest = Sha256::digest(text.as_bytes());
    let name = format!(
        "{}.txt",
        digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    let stored = out_dir.join(name);
    let mut full = None;
    if std::fs::create_dir_all(out_dir).is_ok() && std::fs::write(&stored, &text).is_ok() {
        full = Some(stored);
    }

    let head = LIMIT_CHARS * 6 / 10;
    let tail = LIMIT_CHARS - head;
    let mut reduced = String::with_capacity(LIMIT_CHARS + 128);
    reduced.push_str(&slice(&text, 0, head));
    reduced.push_str("\n…[truncated]…\n");
    reduced.push_str(&slice(&text, text.len() - tail, text.len()));
    if let Some(path) = &full {
        reduced.push_str(&format!("\n[full output: {}]", path.display()));
    }
    Reduced {
        text: reduced,
        full,
        truncated: true,
    }
}

fn slice(text: &str, start: usize, end: usize) -> String {
    let start = floor_boundary(text, start);
    let end = floor_boundary(text, end);
    text[start..end].to_string()
}

fn floor_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_small_outputs_untouched() {
        let reduced = reduce("court".into(), Path::new("/nonexistent"));
        assert_eq!(reduced.text, "court");
        assert!(!reduced.truncated);
        assert!(reduced.full.is_none());
    }

    #[test]
    fn truncates_but_keeps_both_ends_and_the_full_file() {
        let temp = tempfile::tempdir().expect("tempdir");
        let text = format!("DEBUT{}FIN", "x".repeat(LIMIT_CHARS));
        let reduced = reduce(text, temp.path());
        assert!(reduced.truncated);
        assert!(reduced.text.starts_with("DEBUT"));
        assert!(reduced.text.trim_end().ends_with(']') || reduced.text.contains("[full output: "));
        assert!(reduced.text.contains("FIN"));
        let full = reduced.full.expect("full path");
        assert!(full.is_file());
        assert!(std::fs::read_to_string(full).expect("read").contains("FIN"));
    }

    #[test]
    fn is_deterministic_on_unicode_boundaries() {
        let temp = tempfile::tempdir().expect("tempdir");
        let text = "é".repeat(LIMIT_CHARS);
        let first = reduce(text.clone(), temp.path());
        let second = reduce(text, temp.path());
        assert_eq!(first.text, second.text);
    }
}
