use std::process::Stdio;

use aplix_proto::{Effect, ToolSpec};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::{Tool, ToolContext, ToolError, ToolOutput, arg_str, arg_usize};

const DEFAULT_MAX: usize = 100;

pub struct SearchTool;

#[async_trait]
impl Tool for SearchTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "search".into(),
            description:
                "Cherche une expression avec ripgrep dans le dépôt (respecte .gitignore via rg)."
                    .into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string", "description": "dossier ou fichier relatif, défaut '.'"},
                    "max": {"type": "integer", "minimum": 1, "maximum": 2000}
                },
                "required": ["pattern"]
            }),
            effect: Effect::Read,
        }
    }

    async fn run(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let pattern = arg_str(&args, "pattern")?;
        if pattern.is_empty() {
            return Err(ToolError::Invalid("empty pattern".into()));
        }
        let path = args.get("path").and_then(Value::as_str).unwrap_or(".");
        let resolved = ctx.resolve_read(path)?;
        let max = arg_usize(&args, "max")
            .unwrap_or(DEFAULT_MAX)
            .clamp(1, 2000);

        let output = tokio::select! {
            _ = ctx.cancel.cancelled() => return Err(ToolError::Failed("cancelled".into())),
            result = Command::new("rg")
                .args([
                    "--line-number",
                    "--no-heading",
                    "--color=never",
                    "--max-count=200",
                    "--",
                    pattern,
                ])
                .arg(&resolved)
                .current_dir(&ctx.root)
                .stdin(Stdio::null())
                .kill_on_drop(true)
                .output() => result,
        };

        let output = match output {
            Ok(output) => output,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(ToolError::Failed(
                    "ripgrep (`rg`) not found on PATH; install ripgrep".into(),
                ));
            }
            Err(error) => return Err(ToolError::Io(error)),
        };

        match output.status.code() {
            Some(0) => {}
            Some(1) => return Ok(ToolOutput::text("no matches")),
            _ => {
                return Err(ToolError::Failed(format!(
                    "rg failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }

        let text = String::from_utf8_lossy(&output.stdout);
        let mut lines = text.lines().take(max).collect::<Vec<_>>();
        if text.lines().count() > lines.len() {
            lines.push("[results truncated]");
        }
        Ok(ToolOutput::text(lines.join("\n")))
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

    #[tokio::test]
    async fn finds_a_literal_in_the_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(temp.path().join("a.rs"), "fn aiguille() {}\n").expect("write");
        std::fs::write(temp.path().join("b.rs"), "fn autre() {}\n").expect("write");
        let output = SearchTool
            .run(&ctx(temp.path()), json!({"pattern": "aiguille"}))
            .await
            .expect("search");
        assert!(output.text.contains("a.rs"));
        assert!(!output.text.contains("b.rs"));
    }
}
