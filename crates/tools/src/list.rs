use aplix_proto::{Effect, ToolSpec};
use async_trait::async_trait;
use ignore::WalkBuilder;
use serde_json::{Value, json};

use crate::{Tool, ToolContext, ToolError, ToolOutput, arg_usize};

const DEFAULT_DEPTH: usize = 2;
const MAX_ENTRIES: usize = 500;

pub struct ListTool;

#[async_trait]
impl Tool for ListTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "list".into(),
            description: "Liste l'arborescence d'un dossier du dépôt (respecte .gitignore).".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "défaut '.'"},
                    "depth": {"type": "integer", "minimum": 1, "maximum": 10}
                }
            }),
            effect: Effect::Read,
        }
    }

    async fn run(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let path = args.get("path").and_then(Value::as_str).unwrap_or(".");
        let depth = arg_usize(&args, "depth")
            .unwrap_or(DEFAULT_DEPTH)
            .clamp(1, 10);
        let resolved = ctx.resolve_read(path)?;
        if !resolved.is_dir() {
            return Err(ToolError::Invalid(format!("`{path}` is not a directory")));
        }

        let mut entries = Vec::new();
        let walker = WalkBuilder::new(&resolved)
            .max_depth(Some(depth))
            .hidden(false)
            .git_ignore(true)
            .build();
        for result in walker {
            let Ok(entry) = result else { continue };
            if entry.path() == resolved {
                continue;
            }
            if entry.path().components().any(|c| c.as_os_str() == ".git") {
                continue;
            }
            let mut name = ctx.relative(entry.path());
            if entry.file_type().is_some_and(|t| t.is_dir()) {
                name.push('/');
            }
            entries.push(name);
            if entries.len() >= MAX_ENTRIES {
                entries.push("[truncated]".into());
                break;
            }
        }
        entries.sort();
        if entries.is_empty() {
            return Ok(ToolOutput::text("(empty directory)"));
        }
        Ok(ToolOutput::text(entries.join("\n")))
    }
}
