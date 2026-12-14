use aplix_proto::{Effect, ToolSpec};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::{Tool, ToolContext, ToolError, ToolOutput, arg_str};

pub struct WriteTool;

#[async_trait]
impl Tool for WriteTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "write".into(),
            description: "Crée ou remplace un fichier du dépôt. Les dossiers parents sont créés."
                .into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "chemin relatif au dépôt"},
                    "content": {"type": "string"}
                },
                "required": ["path", "content"]
            }),
            effect: Effect::Write,
        }
    }

    async fn run(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let path = arg_str(&args, "path")?;
        let content = arg_str(&args, "content")?;
        let resolved = ctx.resolve_write(path)?;
        if let Some(queue) = &ctx.review {
            let before = std::fs::read_to_string(&resolved).ok();
            let change = queue.propose(path, before, content.to_string())?;
            return Ok(ToolOutput::text(format!(
                "proposed change #{} for {path} (not written, waiting for review)",
                change.id
            )));
        }
        if let Some(parent) = resolved.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&resolved, content)?;
        // TOCTOU: a symlink may have replaced a parent between resolve and write.
        let written = resolved.canonicalize()?;
        ctx.jail()?.verify(&written, path)?;
        Ok(ToolOutput::text(format!(
            "wrote {} bytes to {}",
            content.len(),
            ctx.relative(&written)
        )))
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
    async fn creates_nested_files() {
        let temp = tempfile::tempdir().expect("tempdir");
        WriteTool
            .run(
                &ctx(temp.path()),
                json!({"path": "src/deep/a.rs", "content": "fn main() {}"}),
            )
            .await
            .expect("write");
        assert_eq!(
            std::fs::read_to_string(temp.path().join("src/deep/a.rs")).expect("read"),
            "fn main() {}"
        );
    }

    #[tokio::test]
    async fn refuses_to_write_into_git() {
        let temp = tempfile::tempdir().expect("tempdir");
        let error = WriteTool
            .run(
                &ctx(temp.path()),
                json!({"path": ".git/config", "content": "x"}),
            )
            .await
            .expect_err("must fail");
        assert!(matches!(error, ToolError::Jail(_)));
    }
}
