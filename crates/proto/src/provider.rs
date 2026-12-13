use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::ir::{Request, StopReason, Usage};

/// One thing a provider produces while a turn is being generated.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProviderEvent {
    Text {
        text: String,
    },
    Reasoning {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
    },
    ToolCall {
        id: String,
        name: String,
        args: serde_json::Value,
    },
    Usage(Usage),
    Done {
        stop: StopReason,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("missing or invalid API key")]
    Unauthorized,
    #[error("rate limited")]
    RateLimited,
    #[error("provider returned HTTP {code}: {body}")]
    Status { code: u16, body: String },
    #[error("transport error: {0}")]
    Transport(String),
    #[error("invalid provider response: {0}")]
    Invalid(String),
    #[error("cancelled")]
    Cancelled,
}

/// A provider pushes events into `tx`; it returns once the turn is finished.
///
/// Push instead of `Stream` keeps the trait object-safe without pulling in a
/// stream combinator crate.
#[async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;

    async fn stream(
        &self,
        req: Request,
        tx: mpsc::Sender<ProviderEvent>,
        cancel: CancellationToken,
    ) -> Result<(), ProviderError>;
}

pub type SharedProvider = Arc<dyn Provider>;
