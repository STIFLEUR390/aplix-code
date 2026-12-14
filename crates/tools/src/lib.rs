//! Tool registry, jail and output reduction.

pub mod bash;
pub mod edit;
pub mod jail;
pub mod list;
pub mod read;
pub mod recall;
pub mod reduce;
pub mod review;
pub mod search;
pub mod write;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aplix_proto::{Effect, ToolSpec};
use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

pub use jail::{Jail, JailError};
pub use reduce::Reduced;
pub use review::{ProposedChange, ReviewQueue};

#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Jail(#[from] JailError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    /// What the model sees (already reduced).
    pub text: String,
    /// Full output on disk when it was reduced.
    pub full: Option<PathBuf>,
    pub exit_code: Option<i32>,
    pub truncated: bool,
}

impl ToolOutput {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            full: None,
            exit_code: None,
            truncated: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ToolContext {
    pub root: PathBuf,
    pub out_dir: PathBuf,
    pub cancel: CancellationToken,
    /// When set, `write`/`edit` propose a change instead of writing it.
    pub review: Option<Arc<ReviewQueue>>,
}

impl ToolContext {
    pub fn jail(&self) -> Result<Jail, JailError> {
        Jail::new(&self.root)
    }

    pub fn resolve_read(&self, path: &str) -> Result<PathBuf, ToolError> {
        Ok(self.jail()?.resolve(path, false)?)
    }

    pub fn resolve_write(&self, path: &str) -> Result<PathBuf, ToolError> {
        Ok(self.jail()?.resolve(path, true)?)
    }

    pub fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .display()
            .to_string()
    }
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    async fn run(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError>;
}

pub struct Registry {
    tools: BTreeMap<&'static str, Box<dyn Tool>>,
    /// Off only for the phase-2 token measurement baseline.
    reduce_outputs: bool,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    pub fn new() -> Self {
        let tools: Vec<Box<dyn Tool>> = vec![
            Box::new(read::ReadTool),
            Box::new(write::WriteTool),
            Box::new(edit::EditTool),
            Box::new(bash::BashTool),
            Box::new(search::SearchTool),
            Box::new(list::ListTool),
            Box::new(recall::RecallTool),
        ];
        let mut registry = BTreeMap::new();
        for tool in tools {
            // The name comes from the spec the model sees: one source of truth.
            let name = tool.spec().name;
            let leaked: &'static str = Box::leak(name.into_boxed_str());
            registry.insert(leaked, tool);
        }
        Self {
            tools: registry,
            reduce_outputs: true,
        }
    }

    /// Baseline for measuring the reducers: same tools, raw outputs.
    pub fn without_reducers() -> Self {
        let mut registry = Self::new();
        registry.reduce_outputs = false;
        registry
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.tools.values().map(|tool| tool.spec()).collect()
    }

    pub fn has(&self, name: &str) -> bool {
        self.tools.contains_key(name)
    }

    pub fn effect(&self, name: &str) -> Option<Effect> {
        self.tools.get(name).map(|tool| tool.spec().effect)
    }

    /// Run a tool and apply the output reducer. A failed tool is an error the
    /// model reads, never a crash.
    pub async fn run(
        &self,
        name: &str,
        ctx: &ToolContext,
        args: Value,
    ) -> Result<ToolOutput, ToolError> {
        let tool = self
            .tools
            .get(name)
            .ok_or_else(|| ToolError::Invalid(format!("unknown tool `{name}`")))?;
        let command = args
            .get("command")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut output = tool.run(ctx, args).await?;
        // `recall` pages the full output: reducing it again would defeat it.
        if name == "recall" || !self.reduce_outputs {
            return Ok(output);
        }
        let reducer = reduce::Reducer::select(name, command.as_deref(), output.exit_code);
        let reduced = reduce::reduce(std::mem::take(&mut output.text), reducer, &ctx.out_dir);
        output.text = reduced.text;
        output.full = reduced.full;
        output.truncated = reduced.truncated;
        Ok(output)
    }
}

pub(crate) fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Invalid(format!("missing string argument `{key}`")))
}

pub(crate) fn arg_usize(args: &Value, key: &str) -> Option<usize> {
    args.get(key).and_then(Value::as_u64).map(|n| n as usize)
}

pub(crate) fn arg_bool(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}
