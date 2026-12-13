//! Record and replay provider streams. Fixtures are protocol-neutral: they store
//! the events the engine consumes, so replaying one needs no network.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::ir::Request;
use crate::provider::{Provider, ProviderError, ProviderEvent, SharedProvider};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fixture {
    /// Adapter that produced the recording (`openai`, `anthropic`, …).
    #[serde(default)]
    pub protocol: String,
    /// One entry per model response: a complete event sequence ending in `done`.
    pub steps: Vec<Vec<ProviderEvent>>,
}

#[derive(Debug)]
pub struct FixtureProvider {
    fixture: Fixture,
    step: Mutex<usize>,
    requests: Mutex<Vec<Request>>,
}

impl FixtureProvider {
    pub fn new(fixture: Fixture) -> Self {
        Self {
            fixture,
            step: Mutex::new(0),
            requests: Mutex::new(Vec::new()),
        }
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        Ok(Self::new(serde_json::from_str(json)?))
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read fixture {}: {e}", path.display()))?;
        Self::from_json(&text).map_err(|e| format!("invalid fixture {}: {e}", path.display()))
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().map(|r| r.clone()).unwrap_or_default()
    }
}

#[async_trait]
impl Provider for FixtureProvider {
    fn name(&self) -> &str {
        "fixture"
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
        let index = self
            .step
            .lock()
            .map(|mut step| {
                let index = *step;
                *step += 1;
                index
            })
            .unwrap_or(0);
        let events = self.fixture.steps.get(index).cloned().unwrap_or_else(|| {
            vec![ProviderEvent::Done {
                stop: crate::ir::StopReason::EndTurn,
            }]
        });
        for event in events {
            if cancel.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            tx.send(event)
                .await
                .map_err(|_| ProviderError::Transport("engine dropped the event channel".into()))?;
        }
        Ok(())
    }
}

/// Wraps a live provider and appends each stream to a fixture file.
pub struct RecordingProvider {
    inner: SharedProvider,
    path: PathBuf,
    protocol: String,
    steps: Mutex<Vec<Vec<ProviderEvent>>>,
}

impl RecordingProvider {
    pub fn new(inner: SharedProvider, path: PathBuf, protocol: impl Into<String>) -> Self {
        Self {
            inner,
            path,
            protocol: protocol.into(),
            steps: Mutex::new(Vec::new()),
        }
    }

    fn flush(&self, steps: Vec<Vec<ProviderEvent>>) {
        let fixture = Fixture {
            protocol: self.protocol.clone(),
            steps,
        };
        match serde_json::to_string_pretty(&fixture) {
            Ok(text) => {
                if let Err(error) = std::fs::write(&self.path, text) {
                    tracing::warn!("cannot write fixture {}: {error}", self.path.display());
                }
            }
            Err(error) => tracing::warn!("cannot serialize fixture: {error}"),
        }
    }
}

#[async_trait]
impl Provider for RecordingProvider {
    fn name(&self) -> &str {
        self.inner.name()
    }

    async fn stream(
        &self,
        req: Request,
        tx: mpsc::Sender<ProviderEvent>,
        cancel: CancellationToken,
    ) -> Result<(), ProviderError> {
        let (record_tx, mut record_rx) = mpsc::channel(64);
        let inner = self.inner.clone();
        let token = cancel.clone();
        let handle = tokio::spawn(async move { inner.stream(req, record_tx, token).await });

        let mut recorded = Vec::new();
        while let Some(event) = record_rx.recv().await {
            recorded.push(event.clone());
            if tx.send(event).await.is_err() {
                break;
            }
        }
        let result = handle.await.unwrap_or(Ok(()));
        if let Ok(mut steps) = self.steps.lock() {
            steps.push(recorded);
            self.flush(steps.clone());
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{ChatOptions, ModelRef, Role, StopReason, Turn, Usage};
    use serde_json::json;

    fn request() -> Request {
        Request {
            system: vec![],
            tools: vec![],
            turns: vec![Turn::text(Role::User, "salut")],
            model: ModelRef {
                provider: "fixture".into(),
                model: "fixture".into(),
            },
            options: ChatOptions::default(),
        }
    }

    async fn drain(provider: &FixtureProvider) -> Vec<ProviderEvent> {
        let (tx, mut rx) = mpsc::channel(16);
        provider
            .stream(request(), tx, CancellationToken::new())
            .await
            .expect("fixture stream");
        let mut seen = Vec::new();
        while let Ok(event) = rx.try_recv() {
            seen.push(event);
        }
        seen
    }

    #[tokio::test]
    async fn replays_text_two_tool_calls_and_reasoning_offline() {
        let fixture = Fixture {
            protocol: "openai".into(),
            steps: vec![vec![
                ProviderEvent::Reasoning {
                    text: "je réfléchis".into(),
                    signature: Some("sig".into()),
                },
                ProviderEvent::Text {
                    text: "je lis".into(),
                },
                ProviderEvent::ToolCall {
                    id: "c1".into(),
                    name: "read".into(),
                    args: json!({"path": "a"}),
                },
                ProviderEvent::ToolCall {
                    id: "c2".into(),
                    name: "read".into(),
                    args: json!({"path": "b"}),
                },
                ProviderEvent::Usage(Usage {
                    input: 10,
                    output: 5,
                    cached: 4,
                }),
                ProviderEvent::Done {
                    stop: StopReason::ToolUse,
                },
            ]],
        };
        let provider = FixtureProvider::new(fixture);
        let events = drain(&provider).await;
        assert_eq!(events.len(), 6);
        assert!(matches!(&events[1], ProviderEvent::Text { text } if text == "je lis"));
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, ProviderEvent::ToolCall { .. }))
                .count(),
            2
        );
        assert!(matches!(
            &events[2],
            ProviderEvent::ToolCall { args, .. } if args["path"] == "a"
        ));
        assert_eq!(provider.requests().len(), 1);
        // Second call without a scripted step ends cleanly.
        let empty = drain(&provider).await;
        assert!(matches!(
            &empty[0],
            ProviderEvent::Done {
                stop: StopReason::EndTurn
            }
        ));
    }

    #[tokio::test]
    async fn round_trips_through_json() {
        let fixture = Fixture {
            protocol: "anthropic".into(),
            steps: vec![vec![ProviderEvent::Done {
                stop: StopReason::EndTurn,
            }]],
        };
        let text = serde_json::to_string(&fixture).expect("serialize");
        let parsed = FixtureProvider::from_json(&text).expect("parse");
        let events = drain(&parsed).await;
        assert_eq!(events.len(), 1);
    }
}
