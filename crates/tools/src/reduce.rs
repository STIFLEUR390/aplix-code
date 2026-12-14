//! Output reducers. Six specialised reducers plus a generic head+tail, chosen
//! from the tool and the command that produced the output.
//!
//! Contract: deterministic, never hides an error, reversible (full text on
//! disk + `[full output: …]`).

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// ~4 000 tokens at 4 characters per token.
const LIMIT_CHARS: usize = 16_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reducer {
    Build,
    Test,
    Errors,
    Grep,
    Diff,
    Tree,
    Generic,
    /// The command asked for detail (`-v`, `--nocapture`): keep it all.
    Raw,
}

impl Reducer {
    /// Pick a reducer from the tool name, the shell command and the exit code.
    pub fn select(tool: &str, command: Option<&str>, exit_code: Option<i32>) -> Self {
        match tool {
            "search" => return Self::Grep,
            "list" => return Self::Tree,
            "bash" => {}
            _ => return Self::Generic,
        }
        let command = command.unwrap_or_default();
        if command
            .split_whitespace()
            .any(|word| matches!(word, "-v" | "-vv" | "--verbose" | "--nocapture"))
        {
            return Self::Raw;
        }
        let mut words = command.split_whitespace();
        let program = words.next().unwrap_or_default();
        let sub = words.next().unwrap_or_default();
        let by_command = match program {
            "cargo" => match sub {
                "test" => Some(Self::Test),
                "build" | "check" | "clippy" | "run" => Some(Self::Build),
                _ => None,
            },
            "tsc" | "make" | "ninja" => Some(Self::Build),
            "pytest" | "vitest" | "jest" | "nextest" => Some(Self::Test),
            "git" => match sub {
                "diff" | "status" | "show" | "log" => Some(Self::Diff),
                _ => None,
            },
            "rg" | "grep" => Some(Self::Grep),
            "ls" | "tree" | "find" => Some(Self::Tree),
            _ => None,
        };
        if let Some(reducer) = by_command {
            return reducer;
        }
        match exit_code {
            Some(0) | None => Self::Generic,
            Some(_) => Self::Errors,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reduced {
    pub text: String,
    pub full: Option<PathBuf>,
    pub truncated: bool,
    pub reducer: Reducer,
}

pub fn reduce(text: String, reducer: Reducer, out_dir: &Path) -> Reduced {
    if reducer == Reducer::Raw || text.len() <= LIMIT_CHARS {
        return Reduced {
            text,
            full: None,
            truncated: false,
            reducer,
        };
    }
    let reduced = apply(&text, reducer);
    // A filter that keeps nothing is a bug, not an optimisation: fall back to
    // the generic reducer rather than hide the output.
    let reduced = if reduced.trim().is_empty() {
        generic(&text)
    } else if reduced.len() > LIMIT_CHARS {
        generic(&reduced)
    } else {
        reduced
    };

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

    let mut with_footer = reduced;
    if let Some(path) = &full {
        with_footer.push_str(&format!("\n[full output: {}]", path.display()));
    }
    Reduced {
        text: with_footer,
        full,
        truncated: true,
        reducer,
    }
}

fn apply(text: &str, reducer: Reducer) -> String {
    match reducer {
        Reducer::Build => keep_matching(
            text,
            &["error", "warning", "-->", "panicked", "= note", "help:"],
        ),
        Reducer::Test => keep_matching(
            text,
            &[
                "FAILED",
                "failures:",
                "----",
                "panicked",
                "assert",
                "test result",
                "Error",
            ],
        ),
        Reducer::Errors => tail_lines(text, 80),
        Reducer::Grep => head_lines(text, 200),
        Reducer::Diff => changed_lines(text),
        Reducer::Tree => head_lines(text, 200),
        Reducer::Generic => generic(text),
        Reducer::Raw => text.to_string(),
    }
}

/// How many lines after a match are kept: enough for the code frame of a rustc
/// error (2–3 lines) and the message under a `panicked at` line.
const CONTEXT_LINES: usize = 3;

/// Keep matching lines plus the following [`CONTEXT_LINES`] ones, so a reduced
/// error keeps its code frame and its panic message instead of the header only.
fn keep_matching(text: &str, needles: &[&str]) -> String {
    let needles = needles
        .iter()
        .map(|needle| needle.to_lowercase())
        .collect::<Vec<_>>();
    let lines = text.lines().collect::<Vec<_>>();
    let mut keep = vec![false; lines.len()];
    for (index, line) in lines.iter().enumerate() {
        let lower = line.to_lowercase();
        if needles.iter().any(|needle| lower.contains(needle)) {
            for flag in keep.iter_mut().skip(index).take(CONTEXT_LINES + 1) {
                *flag = true;
            }
        }
    }
    lines
        .iter()
        .zip(&keep)
        .filter(|(_, kept)| **kept)
        .map(|(line, _)| *line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn changed_lines(text: &str) -> String {
    text.lines()
        .filter(|line| {
            line.starts_with("diff --git")
                || line.starts_with("@@")
                || line.starts_with('+')
                || line.starts_with('-')
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn head_lines(text: &str, count: usize) -> String {
    let lines = text.lines().collect::<Vec<_>>();
    if lines.len() <= count {
        return text.to_string();
    }
    let mut out = lines[..count].join("\n");
    out.push_str(&format!("\n…[{} lines omitted]…", lines.len() - count));
    out
}

fn tail_lines(text: &str, count: usize) -> String {
    let lines = text.lines().collect::<Vec<_>>();
    if lines.len() <= count {
        return text.to_string();
    }
    let mut out = format!("…[{} lines omitted]…\n", lines.len() - count);
    out.push_str(&lines[lines.len() - count..].join("\n"));
    out
}

/// Deterministic head + tail.
fn generic(text: &str) -> String {
    let head = LIMIT_CHARS * 6 / 10;
    let tail = LIMIT_CHARS - head;
    let mut out = String::with_capacity(LIMIT_CHARS + 64);
    out.push_str(&slice(text, 0, head));
    out.push_str("\n…[truncated]…\n");
    out.push_str(&slice(text, text.len().saturating_sub(tail), text.len()));
    out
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

    fn big(inner: &str) -> String {
        format!(
            "{}\n{}\n{}",
            "bruit\n".repeat(6000),
            inner,
            "bruit\n".repeat(6000)
        )
    }

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    #[test]
    fn selects_from_command_and_exit_code() {
        assert_eq!(
            Reducer::select("bash", Some("cargo test"), Some(1)),
            Reducer::Test
        );
        assert_eq!(
            Reducer::select("bash", Some("cargo build"), Some(0)),
            Reducer::Build
        );
        assert_eq!(
            Reducer::select("bash", Some("git diff"), Some(0)),
            Reducer::Diff
        );
        assert_eq!(
            Reducer::select("bash", Some("rg foo"), Some(0)),
            Reducer::Grep
        );
        assert_eq!(Reducer::select("search", None, None), Reducer::Grep);
        assert_eq!(Reducer::select("list", None, None), Reducer::Tree);
        assert_eq!(
            Reducer::select("bash", Some("./script.sh"), Some(2)),
            Reducer::Errors
        );
        assert_eq!(Reducer::select("read", None, None), Reducer::Generic);
    }

    #[test]
    fn keeps_only_errors_and_warnings_for_a_build() {
        let temp = temp();
        let text = big(
            "error[E0308]: mismatched types\nwarning: unused variable\n\n\n\n\n\nCompiling foo",
        );
        let reduced = reduce(text, Reducer::Build, temp.path());
        assert!(reduced.truncated);
        assert!(reduced.text.contains("error[E0308]"));
        assert!(reduced.text.contains("warning: unused"));
        assert!(!reduced.text.contains("Compiling foo"));
        assert!(reduced.full.is_some());
        assert!(reduced.text.contains("[full output: "));
    }

    #[test]
    fn keeps_the_code_frame_of_a_build_error() {
        let temp = temp();
        let text = big(
            "error[E0308]: mismatched types\n  --> src/lib.rs:3:5\n   |\n 3 |     x\n   |     ^ expected",
        );
        let reduced = reduce(text, Reducer::Build, temp.path());
        assert!(reduced.text.contains("3 |     x"));
        assert!(reduced.text.contains("^ expected"));
    }

    #[test]
    fn keeps_the_panic_message_and_the_assertion_values() {
        let temp = temp();
        let text = big("failures:\n\n---- t::test_race stdout ----\n\
             thread 't::test_race' panicked at src/lib.rs:3:5:\n\
             assertion `left == right` failed: la course est perdue\n  left: 1\n right: 2");
        let reduced = reduce(text, Reducer::Test, temp.path());
        assert!(reduced.text.contains("---- t::test_race stdout ----"));
        assert!(reduced.text.contains("la course est perdue"));
        assert!(reduced.text.contains("left: 1"));
        assert!(reduced.text.contains("right: 2"));
    }

    #[test]
    fn explicit_verbosity_keeps_the_raw_output() {
        assert_eq!(
            Reducer::select("bash", Some("cargo test -- --nocapture"), Some(1)),
            Reducer::Raw
        );
        assert_eq!(
            Reducer::select("bash", Some("cargo build -v"), Some(0)),
            Reducer::Raw
        );
        assert_eq!(
            Reducer::select("bash", Some("cargo build --version"), Some(0)),
            Reducer::Build
        );

        let temp = temp();
        let text = big("bruit");
        let reduced = reduce(text, Reducer::Raw, temp.path());
        assert!(!reduced.truncated);
        assert!(reduced.full.is_none());
    }

    #[test]
    fn never_hides_a_red_test() {
        let temp = temp();
        let text = big("test worker::race ... FAILED\ntest result: FAILED. 3 passed; 1 failed");
        let reduced = reduce(text, Reducer::Test, temp.path());
        assert!(reduced.text.contains("FAILED"));
        assert!(reduced.text.contains("1 failed"));
    }

    #[test]
    fn diff_keeps_changed_lines_only() {
        let temp = temp();
        let text = big("diff --git a/x b/x\n@@ -1 +1 @@\n-old\n+new\n context");
        let reduced = reduce(text, Reducer::Diff, temp.path());
        assert!(reduced.text.contains("+new"));
        assert!(reduced.text.contains("-old"));
        assert!(!reduced.text.contains("context"));
    }

    #[test]
    fn an_empty_filter_falls_back_to_head_and_tail() {
        let temp = temp();
        let text = "a\n".repeat(20000);
        let reduced = reduce(text, Reducer::Build, temp.path());
        assert!(reduced.text.contains("…[truncated]…"));
    }

    #[test]
    fn small_outputs_are_untouched() {
        let temp = temp();
        let reduced = reduce("court".into(), Reducer::Test, temp.path());
        assert_eq!(reduced.text, "court");
        assert!(!reduced.truncated);
        assert_eq!(reduced.reducer, Reducer::Test);
    }

    #[test]
    fn is_deterministic() {
        let temp = temp();
        let text = big("error: boom");
        let first = reduce(text.clone(), Reducer::Errors, temp.path());
        let second = reduce(text, Reducer::Errors, temp.path());
        assert_eq!(first.text, second.text);
    }
}
