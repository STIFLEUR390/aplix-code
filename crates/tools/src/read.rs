use aplix_proto::{Effect, ToolSpec};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::{Tool, ToolContext, ToolError, ToolOutput, arg_str, arg_usize};

const DEFAULT_LINES: usize = 2000;

pub struct ReadTool;

#[async_trait]
impl Tool for ReadTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "read".into(),
            description:
                "Lit un fichier texte du dépôt. `offset` (1-based) et `limit` ciblent des lignes."
                    .into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "chemin relatif au dépôt"},
                    "offset": {"type": "integer", "minimum": 1},
                    "limit": {"type": "integer", "minimum": 1}
                },
                "required": ["path"]
            }),
            effect: Effect::Read,
        }
    }

    async fn run(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let path = arg_str(&args, "path")?;
        let resolved = ctx.resolve_read(path)?;
        if resolved.is_dir() {
            return Err(ToolError::Invalid(format!(
                "`{path}` is a directory, use list"
            )));
        }
        let bytes = std::fs::read(&resolved)?;
        if bytes.contains(&0) {
            return Err(ToolError::Invalid(format!("`{path}` looks binary")));
        }
        let text = String::from_utf8_lossy(&bytes);
        let offset = arg_usize(&args, "offset").unwrap_or(1).max(1);
        let limit = arg_usize(&args, "limit").unwrap_or(DEFAULT_LINES);
        let body = text
            .lines()
            .skip(offset - 1)
            .take(limit)
            .collect::<Vec<_>>()
            .join("\n");
        Ok(ToolOutput::text(body))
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
    async fn reads_a_line_range() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(temp.path().join("a.txt"), "un\ndeux\ntrois\n").expect("write");
        let output = ReadTool
            .run(
                &ctx(temp.path()),
                json!({"path": "a.txt", "offset": 2, "limit": 1}),
            )
            .await
            .expect("read");
        assert_eq!(output.text, "deux");
    }

    #[tokio::test]
    async fn rejects_parent_traversal() {
        let temp = tempfile::tempdir().expect("tempdir");
        let error = ReadTool
            .run(&ctx(temp.path()), json!({"path": "../../etc/passwd"}))
            .await
            .expect_err("must fail");
        assert!(matches!(error, ToolError::Jail(_)));
    }
}
