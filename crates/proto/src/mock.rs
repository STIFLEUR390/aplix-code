use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;

use async_trait::async_trait;
use serde::Deserialize;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::ir::{Request, StopReason, Usage};
use crate::provider::{Provider, ProviderError, ProviderEvent};

/// A step is one model response: text, tool calls, or both.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MockStep {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub tool_calls: Vec<MockToolCall>,
    #[serde(default)]
    pub usage: Option<Usage>,
    /// Overrides the stop reason the provider reports (some protocols report
    /// `completed` while still returning tool calls).
    #[serde(default)]
    pub stop: Option<StopReason>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MockToolCall {
    pub name: String,
    #[serde(default)]
    pub args: serde_json::Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MockScript {
    #[serde(default)]
    pub steps: Vec<MockStep>,
}

/// Scripted provider: the whole point is running the loop offline.
#[derive(Debug, Default)]
pub struct MockProvider {
    steps: Mutex<VecDeque<MockStep>>,
    requests: Mutex<Vec<Request>>,
}

impl MockProvider {
    pub fn new(script: MockScript) -> Self {
        Self {
            steps: Mutex::new(script.steps.into()),
            requests: Mutex::new(Vec::new()),
        }
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        Ok(Self::new(serde_json::from_str(json)?))
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read mock script {}: {e}", path.display()))?;
        Self::from_json(&text).map_err(|e| format!("invalid mock script {}: {e}", path.display()))
    }

    /// Requests seen so far, for tests that assert on replayed history.
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().map(|r| r.clone()).unwrap_or_default()
    }

    fn next_step(&self) -> Option<MockStep> {
        self.steps.lock().ok().and_then(|mut s| s.pop_front())
    }
}

#[async_trait]
impl Provider for MockProvider {
    fn name(&self) -> &str {
        "mock"
    }

    async fn stream(
        &self,
        req: Request,
        tx: mpsc::Sender<ProviderEvent>,
        cancel: CancellationToken,
    ) -> Result<(), ProviderError> {
        if let Ok(mut requests) = self.requests.lock() {
            requests.push(req);
        }
        let step = self.next_step().unwrap_or_default();
        let send = |event: ProviderEvent| async {
            if cancel.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            tx.send(event)
                .await
                .map_err(|_| ProviderError::Transport("engine dropped the event channel".into()))
        };

        if let Some(reasoning) = step.reasoning {
            send(ProviderEvent::Reasoning {
                text: reasoning,
                signature: step.signature.clone(),
            })
            .await?;
        }
        if !step.text.is_empty() {
            // Emit word by word so streaming renderers are actually exercised.
            let mut chunk = String::new();
            for word in step.text.split_inclusive(' ') {
                chunk.push_str(word);
                if chunk.len() >= 24 {
                    send(ProviderEvent::Text {
                        text: std::mem::take(&mut chunk),
                    })
                    .await?;
                }
            }
            if !chunk.is_empty() {
                send(ProviderEvent::Text { text: chunk }).await?;
            }
        }
        for (i, call) in step.tool_calls.iter().enumerate() {
            send(ProviderEvent::ToolCall {
                id: format!("call_{i}"),
                name: call.name.clone(),
                args: call.args.clone(),
            })
            .await?;
        }
        if let Some(usage) = step.usage {
            send(ProviderEvent::Usage(usage)).await?;
        }
        let stop = step.stop.unwrap_or(if step.tool_calls.is_empty() {
            StopReason::EndTurn
        } else {
            StopReason::ToolUse
        });
        send(ProviderEvent::Done { stop }).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Block, ChatOptions, ModelRef, Turn};

    fn request() -> Request {
        Request {
            system: vec![],
            tools: vec![],
            turns: vec![Turn::text(crate::ir::Role::User, "hi")],
            model: ModelRef {
                provider: "mock".into(),
                model: "mock".into(),
            },
            options: ChatOptions::default(),
        }
    }

    async fn drain(provider: &MockProvider) -> Vec<ProviderEvent> {
        let (tx, mut rx) = mpsc::channel(8);
        let token = CancellationToken::new();
        provider
            .stream(request(), tx, token)
            .await
            .expect("mock stream");
        let mut out = Vec::new();
        while let Ok(event) = rx.try_recv() {
            out.push(event);
        }
        out
    }

    #[tokio::test]
    async fn replays_scripted_steps_in_order() {
        let provider = MockProvider::from_json(
            r#"{"steps":[
                {"text":"coucou monde","tool_calls":[{"name":"read","args":{"path":"a"}}]},
                {"text":"fini"}
            ]}"#,
        )
        .expect("script");
        let first = drain(&provider).await;
        assert!(matches!(&first[0], ProviderEvent::Text { text } if !text.is_empty()));
        assert!(matches!(&first[1], ProviderEvent::ToolCall { name, .. } if name == "read"));
        assert!(matches!(
            first.last(),
            Some(ProviderEvent::Done {
                stop: StopReason::ToolUse
            })
        ));

        let second = drain(&provider).await;
        assert!(matches!(
            second.last(),
            Some(ProviderEvent::Done {
                stop: StopReason::EndTurn
            })
        ));

        let requests = provider.requests();
        assert_eq!(requests.len(), 2);
        assert!(matches!(&requests[0].turns[0].blocks[0], Block::Text { text } if text == "hi"));
    }

    #[tokio::test]
    async fn cancelled_token_stops_the_stream() {
        let provider = MockProvider::from_json(r#"{"steps":[{"text":"x"}]}"#).expect("script");
        let (tx, _rx) = mpsc::channel(8);
        let token = CancellationToken::new();
        token.cancel();
        let err = provider
            .stream(request(), tx, token)
            .await
            .expect_err("cancelled");
        assert!(matches!(err, ProviderError::Cancelled));
    }
}
