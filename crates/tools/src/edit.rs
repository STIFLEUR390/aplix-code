use aplix_proto::{Effect, ToolSpec};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::{Tool, ToolContext, ToolError, ToolOutput, arg_bool, arg_str};

pub struct EditTool;

#[async_trait]
impl Tool for EditTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "edit".into(),
            description: "Remplace une chaîne exacte dans un fichier existant. `old` doit apparaître une seule fois, sauf `replace_all`.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "old": {"type": "string"},
                    "new": {"type": "string"},
                    "replace_all": {"type": "boolean"}
                },
                "required": ["path", "old", "new"]
            }),
            effect: Effect::Write,
        }
    }

    async fn run(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let path = arg_str(&args, "path")?;
        let old = arg_str(&args, "old")?;
        let new = arg_str(&args, "new")?;
        let replace_all = arg_bool(&args, "replace_all");
        if old.is_empty() {
            return Err(ToolError::Invalid("`old` must not be empty".into()));
        }
        let resolved = ctx.resolve_write(path)?;
        let text = std::fs::read_to_string(&resolved)?;
        let matches = text.matches(old).count();
        if matches == 0 {
            return Err(ToolError::Invalid(format!(
                "`old` not found in {path}; read the file again"
            )));
        }
        if matches > 1 && !replace_all {
            return Err(ToolError::Invalid(format!(
                "`old` appears {matches} times in {path}; add context or set replace_all"
            )));
        }
        let updated = if replace_all {
            text.replace(old, new)
        } else {
            text.replacen(old, new, 1)
        };
        if let Some(queue) = &ctx.review {
            let change = queue.propose(path, Some(text), updated)?;
            return Ok(ToolOutput::text(format!(
                "proposed change #{} for {path} (not written, waiting for review)",
                change.id
            )));
        }
        std::fs::write(&resolved, &updated)?;
        ctx.jail()?.verify(&resolved.canonicalize()?, path)?;
        Ok(ToolOutput::text(format!(
            "edited {path} ({matches} replacement{})",
            if matches > 1 { "s" } else { "" }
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
    async fn replaces_a_unique_match() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(temp.path().join("a.rs"), "let x = 1;\n").expect("write");
        EditTool
            .run(
                &ctx(temp.path()),
                json!({"path": "a.rs", "old": "x = 1", "new": "x = 2"}),
            )
            .await
            .expect("edit");
        assert_eq!(
            std::fs::read_to_string(temp.path().join("a.rs")).expect("read"),
            "let x = 2;\n"
        );
    }

    #[tokio::test]
    async fn refuses_ambiguous_matches() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(temp.path().join("a.rs"), "x\nx\n").expect("write");
        let error = EditTool
            .run(
                &ctx(temp.path()),
                json!({"path": "a.rs", "old": "x", "new": "y"}),
            )
            .await
            .expect_err("must fail");
        assert!(matches!(error, ToolError::Invalid(_)));
    }
}
