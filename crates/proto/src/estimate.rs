//! Measurement wrapper: replaces the provider's usage with the size of the
//! request it actually received. Same scripted actions, same steps, so the
//! difference between two configurations is exactly the reducer/cache effect.
//!
//! Only used by the phase-2 token measurement (`APLIX_ESTIMATE_TOKENS=1`).

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::ir::{Block, Request, Usage};
use crate::provider::{Provider, ProviderError, ProviderEvent, SharedProvider};

pub struct EstimatingProvider {
    inner: SharedProvider,
}

impl EstimatingProvider {
    pub fn new(inner: SharedProvider) -> Self {
        Self { inner }
    }
}

/// ~4 characters per token, applied to everything the provider receives.
pub fn estimate_tokens(req: &Request) -> u64 {
    let mut chars = 0usize;
    for block in &req.system {
        if let Block::Text { text } = block {
            chars += text.len();
        }
    }
    for turn in &req.turns {
        for block in &turn.blocks {
            match block {
                Block::Text { text } => chars += text.len(),
                Block::Reasoning { text, .. } => chars += text.len(),
                Block::ToolCall { args, name, .. } => chars += name.len() + args.to_string().len(),
                Block::ToolResult { content, .. } => chars += content.len(),
                Block::Image { data, .. } => chars += data.len(),
            }
        }
    }
    for tool in &req.tools {
        chars += tool.name.len() + tool.description.len();
        chars += serde_json::to_string(&tool.schema)
            .map(|s| s.len())
            .unwrap_or(0);
    }
    (chars / 4) as u64
}

#[async_trait]
impl Provider for EstimatingProvider {
    fn name(&self) -> &str {
        self.inner.name()
    }

    async fn stream(
        &self,
        req: Request,
        tx: mpsc::Sender<ProviderEvent>,
        cancel: CancellationToken,
    ) -> Result<(), ProviderError> {
        let input = estimate_tokens(&req);
        let (inner_tx, mut inner_rx) = mpsc::channel(64);
        let inner = self.inner.clone();
        let token = cancel.clone();
        let handle = tokio::spawn(async move { inner.stream(req, inner_tx, token).await });

        let mut usage_sent = false;
        while let Some(event) = inner_rx.recv().await {
            let event = match event {
                ProviderEvent::Usage(usage) => {
                    usage_sent = true;
                    ProviderEvent::Usage(Usage {
                        input,
                        output: usage.output,
                        cached: usage.cached,
                    })
                }
                ProviderEvent::Done { stop } => {
                    if !usage_sent {
                        usage_sent = true;
                        let _ = tx
                            .send(ProviderEvent::Usage(Usage {
                                input,
                                output: 0,
                                cached: 0,
                            }))
                            .await;
                    }
                    ProviderEvent::Done { stop }
                }
                other => other,
            };
            tx.send(event)
                .await
                .map_err(|_| ProviderError::Transport("engine dropped the event channel".into()))?;
        }
        handle.await.unwrap_or(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{ChatOptions, ModelRef, Role, Turn};

    fn request(turns: Vec<Turn>) -> Request {
        Request {
            system: vec![Block::text("system")],
            tools: vec![],
            turns,
            model: ModelRef {
                provider: "mock".into(),
                model: "mock".into(),
            },
            options: ChatOptions::default(),
        }
    }

    #[test]
    fn estimates_from_the_actual_request_size() {
        let small = request(vec![Turn::text(Role::User, "a".repeat(400))]);
        let big = request(vec![
            Turn::text(Role::User, "a".repeat(400)),
            Turn::new(
                Role::Tool,
                vec![Block::tool_result("c1", "b".repeat(4000), false)],
            ),
        ]);
        assert!(estimate_tokens(&big) >= estimate_tokens(&small) + 1000);
    }

    #[tokio::test]
    async fn replaces_usage_with_the_estimate() {
        let inner = std::sync::Arc::new(crate::mock::MockProvider::new(crate::mock::MockScript {
            steps: vec![crate::mock::MockStep {
                text: "ok".into(),
                usage: Some(Usage {
                    input: 1,
                    output: 2,
                    cached: 3,
                }),
                ..Default::default()
            }],
        }));
        let provider = EstimatingProvider::new(inner);
        let (tx, mut rx) = mpsc::channel(16);
        provider
            .stream(
                request(vec![Turn::text(Role::User, "x".repeat(4000))]),
                tx,
                CancellationToken::new(),
            )
            .await
            .expect("stream");
        let mut usage = None;
        while let Ok(event) = rx.try_recv() {
            if let ProviderEvent::Usage(found) = event {
                usage = Some(found);
            }
        }
        let usage = usage.expect("usage");
        assert_eq!(usage.output, 2);
        assert!(usage.input >= 1000);
    }
}
