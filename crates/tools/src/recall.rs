use aplix_proto::{Effect, ToolSpec};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::{Tool, ToolContext, ToolError, ToolOutput, arg_str, arg_usize};

const MAX_LINES: usize = 2000;

/// Reads the full output written by a reducer. Only files under the cache
/// `out` directory are reachable: the jail does not apply, this is a fixed path.
pub struct RecallTool;

#[async_trait]
impl Tool for RecallTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "recall".into(),
            description:
                "Relit la sortie complète d'un outil réduit, via le chemin `[full output: …]`."
                    .into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "chemin absolu affiché après [full output:]"},
                    "offset": {"type": "integer", "minimum": 1},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 2000}
                },
                "required": ["path"]
            }),
            effect: Effect::Read,
        }
    }

    async fn run(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let path = arg_str(&args, "path")?;
        let out_dir = ctx.out_dir.canonicalize().map_err(|_| {
            ToolError::Invalid("no reduced output exists in this session".to_string())
        })?;
        let candidate = std::path::Path::new(path);
        let resolved = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            out_dir.join(candidate)
        };
        let resolved = resolved
            .canonicalize()
            .map_err(|_| ToolError::Invalid(format!("no such reduced output: {path}")))?;
        if !resolved.starts_with(&out_dir) {
            return Err(ToolError::Invalid(format!(
                "`{path}` is outside the reduced-output cache"
            )));
        }

        let text = std::fs::read_to_string(&resolved)?;
        let offset = arg_usize(&args, "offset").unwrap_or(1).max(1);
        let limit = arg_usize(&args, "limit")
            .unwrap_or(MAX_LINES)
            .min(MAX_LINES);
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

    fn ctx(root: &std::path::Path, out: &std::path::Path) -> ToolContext {
        ToolContext {
            root: root.to_path_buf(),
            out_dir: out.to_path_buf(),
            cancel: CancellationToken::new(),
            review: None,
        }
    }

    #[tokio::test]
    async fn reads_a_reduced_output_but_not_arbitrary_files() {
        let temp = tempfile::tempdir().expect("tempdir");
        let out = temp.path().join("out");
        std::fs::create_dir_all(&out).expect("out");
        std::fs::write(out.join("abc.txt"), "ligne 1\nligne 2\n").expect("write");
        std::fs::write(temp.path().join("secret"), "s").expect("secret");
        let ctx = ctx(temp.path(), &out);

        let output = RecallTool
            .run(
                &ctx,
                json!({"path": out.join("abc.txt").display().to_string()}),
            )
            .await
            .expect("recall");
        assert!(output.text.contains("ligne 2"));

        let error = RecallTool
            .run(
                &ctx,
                json!({"path": temp.path().join("secret").display().to_string()}),
            )
            .await
            .expect_err("outside cache");
        assert!(matches!(error, ToolError::Invalid(_)));
    }
}
