use std::process::Stdio;
use std::time::Duration;

use aplix_proto::{Effect, ToolSpec};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::{Tool, ToolContext, ToolError, ToolOutput, arg_str, arg_usize};

const DEFAULT_TIMEOUT_SECS: u64 = 120;

const READ_ONLY: &[&str] = &[
    "ls", "cat", "pwd", "echo", "head", "tail", "wc", "find", "tree", "rg", "grep", "stat", "file",
    "which", "du", "df", "sort", "uniq", "cut", "tr",
];
const READ_ONLY_GIT: &[&str] = &[
    "status",
    "diff",
    "log",
    "show",
    "rev-parse",
    "ls-files",
    "blame",
];
const READ_ONLY_CARGO: &[&str] = &["test", "check", "build", "clippy", "metadata", "tree"];

pub struct BashTool;

#[async_trait]
impl Tool for BashTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "bash".into(),
            description: "Exécute une commande shell dans la racine du dépôt. Toute commande non reconnue comme lecture seule demande une permission.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string"},
                    "timeout_secs": {"type": "integer", "minimum": 1, "maximum": 3600}
                },
                "required": ["command"]
            }),
            effect: classify(""),
        }
    }

    async fn run(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let command = arg_str(&args, "command")?.to_string();
        if command.trim().is_empty() {
            return Err(ToolError::Invalid("empty command".into()));
        }
        let timeout = Duration::from_secs(
            arg_usize(&args, "timeout_secs")
                .map(|s| s.clamp(1, 3600) as u64)
                .unwrap_or(DEFAULT_TIMEOUT_SECS),
        );

        let mut child = Command::new("sh");
        child
            .arg("-c")
            .arg(&command)
            .current_dir(&ctx.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let output = tokio::select! {
            _ = ctx.cancel.cancelled() => return Err(ToolError::Failed("cancelled".into())),
            result = tokio::time::timeout(timeout, child.output()) => {
                match result {
                    Err(_) => return Err(ToolError::Failed(format!(
                        "command timed out after {}s: {command}",
                        timeout.as_secs()
                    ))),
                    Ok(Err(error)) => return Err(ToolError::Io(error)),
                    Ok(Ok(output)) => output,
                }
            }
        };

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let code = output.status.code().unwrap_or(-1);
        let mut text = format!("exit code: {code}\n");
        if !stdout.trim().is_empty() {
            text.push_str("\n--- stdout ---\n");
            text.push_str(&stdout);
        }
        if !stderr.trim().is_empty() {
            text.push_str("\n--- stderr ---\n");
            text.push_str(&stderr);
        }
        if stdout.trim().is_empty() && stderr.trim().is_empty() {
            text.push_str("(no output)\n");
        }
        Ok(ToolOutput {
            text,
            full: None,
            exit_code: Some(code),
            truncated: false,
        })
    }
}

/// Shell command classification. A known limitation, stated in docs/08: this is
/// a top-level filter, not a sandbox.
pub fn classify(command: &str) -> Effect {
    let normalized = normalize(command);
    if normalized.is_empty() || has_redirect(&normalized) {
        return Effect::Destructive;
    }
    let mut effect = Effect::Read;
    for segment in split_segments(&normalized) {
        if !is_read_only(&segment) {
            effect = Effect::Destructive;
            break;
        }
    }
    effect
}

/// Commands that always ask, even in `yolo` and even after "always allow".
pub fn needs_confirm(command: &str) -> bool {
    let normalized = normalize(command).to_lowercase();
    const CONFIRM: &[&str] = &[
        "sudo",
        "su ",
        "rm -rf",
        "git push --force",
        "git push -f",
        "git reset --hard",
        "mkfs",
        "dd if=",
        "chmod -r",
        "chown -r",
        "shutdown",
        "reboot",
    ];
    CONFIRM.iter().any(|needle| normalized.contains(needle))
}

pub fn normalize(command: &str) -> String {
    command.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn has_redirect(command: &str) -> bool {
    command.contains('>')
        || command.contains('`')
        || command.contains("$(")
        || command.split_whitespace().any(|word| word == "tee")
}

fn split_segments(command: &str) -> Vec<String> {
    command
        .split("&&")
        .flat_map(|part| part.split("||"))
        .flat_map(|part| part.split('|'))
        .flat_map(|part| part.split(';'))
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

fn is_read_only(segment: &str) -> bool {
    let mut words = segment.split_whitespace();
    let Some(program) = words.next() else {
        return false;
    };
    let program = program.rsplit('/').next().unwrap_or(program);
    let second = words.next();
    match program {
        "git" => second.is_some_and(|sub| READ_ONLY_GIT.contains(&sub)),
        "cargo" => second.is_some_and(|sub| READ_ONLY_CARGO.contains(&sub)),
        // `find -delete` and `find -exec` write or execute.
        "find" => !segment.contains("-delete") && !segment.contains("-exec"),
        _ => READ_ONLY.contains(&program),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_util::sync::CancellationToken;

    fn ctx(root: &std::path::Path) -> ToolContext {
        ToolContext {
            root: root.to_path_buf(),
            out_dir: root.join("out"),
            cancel: CancellationToken::new(),
            review: None,
        }
    }

    #[test]
    fn classifies_common_commands() {
        assert_eq!(classify("ls -la"), Effect::Read);
        assert_eq!(classify("git status"), Effect::Read);
        assert_eq!(classify("cargo test --all"), Effect::Read);
        assert_eq!(classify("ls > out.txt"), Effect::Destructive);
        assert_eq!(classify("cat a | tee b"), Effect::Destructive);
        assert_eq!(classify("git status && rm -rf x"), Effect::Destructive);
        assert_eq!(classify("find . -delete"), Effect::Destructive);
        assert!(needs_confirm("sudo rm -rf /"));
        assert!(!needs_confirm("cargo test"));
    }

    #[tokio::test]
    async fn runs_a_command_in_the_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        let output = BashTool
            .run(&ctx(temp.path()), json!({"command": "pwd"}))
            .await
            .expect("bash");
        assert_eq!(output.exit_code, Some(0));
        assert!(
            output.text.contains(
                &temp
                    .path()
                    .canonicalize()
                    .expect("canonical")
                    .display()
                    .to_string()
            )
        );
    }

    #[tokio::test]
    async fn reports_a_non_zero_exit_code() {
        let temp = tempfile::tempdir().expect("tempdir");
        let output = BashTool
            .run(&ctx(temp.path()), json!({"command": "exit 3"}))
            .await
            .expect("bash");
        assert_eq!(output.exit_code, Some(3));
    }
}
