//! OpenAI-compatible Chat Completions transport (OpenAI, OpenRouter, Groq,
//! Ollama, LM Studio). Direct HTTP; `genai` is a phase 2 concern.

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::ir::{Block, Request, Role, StopReason, Turn, Usage};
use crate::provider::{Provider, ProviderError, ProviderEvent};

const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
const MAX_RETRIES: u32 = 10;

#[derive(Debug, Clone)]
pub struct OpenAiProvider {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
}

impl OpenAiProvider {
    pub fn new(api_key: impl Into<String>, base_url: Option<String>) -> Self {
        let base_url = base_url
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        Self {
            client: reqwest::Client::new(),
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key: api_key.into(),
        }
    }

    /// `APLIX_API_KEY` / `APLIX_BASE_URL`. Environment only in phase 1; the OS
    /// keychain is a later feature.
    pub fn from_env(base_url: Option<String>) -> Result<Self, ProviderError> {
        let api_key = std::env::var("APLIX_API_KEY").map_err(|_| ProviderError::Unauthorized)?;
        if api_key.trim().is_empty() {
            return Err(ProviderError::Unauthorized);
        }
        let base_url = base_url.or_else(|| std::env::var("APLIX_BASE_URL").ok());
        Ok(Self::new(api_key, base_url))
    }

    fn endpoint(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    async fn post(
        &self,
        body: &Value,
        cancel: &CancellationToken,
    ) -> Result<reqwest::Response, ProviderError> {
        let mut attempt = 0;
        loop {
            let response = tokio::select! {
                _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
                response = self
                    .client
                    .post(self.endpoint())
                    .bearer_auth(&self.api_key)
                    .json(body)
                    .send() => response.map_err(|e| ProviderError::Transport(e.to_string()))?,
            };
            let status = response.status();
            if status.is_success() {
                return Ok(response);
            }
            let code = status.as_u16();
            let retryable = code == 429 || status.is_server_error();
            if retryable && attempt < MAX_RETRIES {
                // 1s, 2s, 4s ... capped at 120s.
                let wait =
                    Duration::from_secs(1u64 << attempt.min(7)).min(Duration::from_secs(120));
                attempt += 1;
                tracing::warn!(code, attempt, "provider retry in {:?}", wait);
                tokio::select! {
                    _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
                    _ = tokio::time::sleep(wait) => {}
                }
                continue;
            }
            let body = response.text().await.unwrap_or_default();
            let body = body.chars().take(500).collect::<String>();
            return Err(match code {
                401 | 403 => ProviderError::Unauthorized,
                429 => ProviderError::RateLimited,
                _ => ProviderError::Status { code, body },
            });
        }
    }
}

/// IR -> wire. Kept pure so it is testable without a network.
pub fn build_body(req: &Request) -> Value {
    let mut messages = Vec::new();
    let system = req
        .system
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    if !system.is_empty() {
        messages.push(json!({"role": "system", "content": system}));
    }

    for turn in &req.turns {
        match turn.role {
            Role::System => {
                let text = text_of(turn);
                if !text.is_empty() {
                    messages.push(json!({"role": "system", "content": text}));
                }
            }
            Role::User => messages.push(json!({"role": "user", "content": text_of(turn)})),
            Role::Assistant => {
                let text = text_of(turn);
                let calls = turn.blocks.iter().filter_map(|block| match block {
                    Block::ToolCall { id, name, args } => Some(json!({
                        "id": id,
                        "type": "function",
                        "function": {"name": name, "arguments": serde_json::to_string(args).unwrap_or_else(|_| "{}".into())}
                    })),
                    _ => None,
                }).collect::<Vec<_>>();
                let mut message = json!({"role": "assistant"});
                if !text.is_empty() {
                    message["content"] = json!(text);
                }
                if !calls.is_empty() {
                    message["tool_calls"] = json!(calls);
                }
                messages.push(message);
            }
            Role::Tool => {
                for block in &turn.blocks {
                    if let Block::ToolResult {
                        call_id,
                        content,
                        is_error,
                    } = block
                    {
                        let content = if *is_error {
                            format!("ERROR: {content}")
                        } else {
                            content.clone()
                        };
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": call_id,
                            "content": content,
                        }));
                    }
                }
            }
        }
    }

    let tools = req
        .tools
        .iter()
        .map(|spec| {
            json!({
                "type": "function",
                "function": {
                    "name": spec.name,
                    "description": spec.description,
                    "parameters": spec.schema,
                }
            })
        })
        .collect::<Vec<_>>();

    let mut body = json!({
        "model": req.model.model,
        "messages": messages,
        "max_tokens": req.options.max_tokens,
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    if let Some(temperature) = req.options.temperature {
        body["temperature"] = json!(temperature);
    }
    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }
    body
}

fn text_of(turn: &Turn) -> String {
    turn.blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Default)]
struct PartialCall {
    id: Option<String>,
    name: String,
    arguments: String,
}

#[async_trait]
impl Provider for OpenAiProvider {
    fn name(&self) -> &str {
        "openai"
    }

    async fn stream(
        &self,
        req: Request,
        tx: mpsc::Sender<ProviderEvent>,
        cancel: CancellationToken,
    ) -> Result<(), ProviderError> {
        let body = build_body(&req);
        let mut response = self.post(&body, &cancel).await?;

        let mut buffer = String::new();
        let mut calls: BTreeMap<u64, PartialCall> = BTreeMap::new();
        let mut usage = Usage::default();
        let mut finish: Option<String> = None;
        let mut done = false;

        while !done {
            let chunk = tokio::select! {
                _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
                chunk = response.chunk() => chunk.map_err(|e| ProviderError::Transport(e.to_string()))?,
            };
            let Some(chunk) = chunk else { break };
            buffer.push_str(&String::from_utf8_lossy(&chunk));

            while let Some(pos) = buffer.find('\n') {
                let line = buffer[..pos].trim_end_matches('\r').to_string();
                buffer.drain(..=pos);
                let Some(payload) = line.strip_prefix("data:") else {
                    continue;
                };
                let payload = payload.trim();
                if payload.is_empty() {
                    continue;
                }
                if payload == "[DONE]" {
                    done = true;
                    break;
                }
                let value: Value = match serde_json::from_str(payload) {
                    Ok(value) => value,
                    Err(_) => continue,
                };
                if let Some(u) = usage_of(&value) {
                    usage = u;
                }
                let Some(choice) = value["choices"].get(0) else {
                    continue;
                };
                if let Some(reason) = choice["finish_reason"].as_str() {
                    finish = Some(reason.to_string());
                }
                let delta = &choice["delta"];
                if let Some(text) = delta["content"].as_str()
                    && !text.is_empty()
                {
                    send_text(&tx, ProviderEvent::Text(text.to_string())).await?;
                }
                for key in ["reasoning_content", "reasoning"] {
                    if let Some(text) = delta[key].as_str()
                        && !text.is_empty()
                    {
                        send_text(&tx, ProviderEvent::Reasoning(text.to_string())).await?;
                    }
                }
                if let Some(items) = delta["tool_calls"].as_array() {
                    for item in items {
                        let index = item["index"].as_u64().unwrap_or(0);
                        let entry = calls.entry(index).or_default();
                        if let Some(id) = item["id"].as_str()
                            && !id.is_empty()
                        {
                            entry.id = Some(id.to_string());
                        }
                        if let Some(name) = item["function"]["name"].as_str()
                            && !name.is_empty()
                        {
                            entry.name.push_str(name);
                        }
                        if let Some(args) = item["function"]["arguments"].as_str() {
                            entry.arguments.push_str(args);
                        }
                    }
                }
            }
        }

        let has_calls = !calls.is_empty();
        for (index, call) in calls {
            let args = parse_args(&call.arguments);
            let id = call.id.unwrap_or_else(|| format!("call_{index}"));
            send_text(
                &tx,
                ProviderEvent::ToolCall {
                    id,
                    name: call.name,
                    args,
                },
            )
            .await?;
        }
        if usage != Usage::default() {
            send_text(&tx, ProviderEvent::Usage(usage)).await?;
        }
        let stop = match finish.as_deref() {
            Some("tool_calls") => StopReason::ToolUse,
            Some("length") => StopReason::MaxTokens,
            _ if has_calls => StopReason::ToolUse,
            _ => StopReason::EndTurn,
        };
        send_text(&tx, ProviderEvent::Done { stop }).await?;
        Ok(())
    }
}

async fn send_text(
    tx: &mpsc::Sender<ProviderEvent>,
    event: ProviderEvent,
) -> Result<(), ProviderError> {
    tx.send(event)
        .await
        .map_err(|_| ProviderError::Transport("engine dropped the event channel".into()))
}

fn usage_of(value: &Value) -> Option<Usage> {
    let usage = value.get("usage")?;
    if usage.is_null() {
        return None;
    }
    Some(Usage {
        input: usage["prompt_tokens"].as_u64().unwrap_or(0),
        output: usage["completion_tokens"].as_u64().unwrap_or(0),
        cached: usage["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .unwrap_or(0),
    })
}

/// One repair attempt, then let the tool layer return a readable error to the
/// model (`Value::Null` fails schema validation with a clear message).
fn parse_args(raw: &str) -> Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return json!({});
    }
    if let Ok(value) = serde_json::from_str(trimmed) {
        return value;
    }
    let stripped = trimmed
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    serde_json::from_str(stripped).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{ChatOptions, Effect, ModelRef, ToolSpec};

    fn sample_request() -> Request {
        Request {
            system: vec![Block::text("tu es un agent")],
            tools: vec![ToolSpec {
                name: "read".into(),
                description: "lit un fichier".into(),
                schema: json!({"type": "object"}),
                effect: Effect::Read,
            }],
            turns: vec![
                Turn::text(Role::User, "lis a.txt"),
                Turn::new(
                    Role::Assistant,
                    vec![
                        Block::text("je lis"),
                        Block::ToolCall {
                            id: "call_1".into(),
                            name: "read".into(),
                            args: json!({"path": "a.txt"}),
                        },
                    ],
                ),
                Turn::new(
                    Role::Tool,
                    vec![Block::tool_result("call_1", "contenu", false)],
                ),
            ],
            model: ModelRef {
                provider: "openai".into(),
                model: "gpt-test".into(),
            },
            options: ChatOptions::default(),
        }
    }

    #[test]
    fn maps_ir_to_chat_completions_wire() {
        let body = build_body(&sample_request());
        assert_eq!(body["model"], "gpt-test");
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][2]["role"], "assistant");
        assert_eq!(body["messages"][2]["tool_calls"][0]["id"], "call_1");
        assert_eq!(body["messages"][3]["role"], "tool");
        assert_eq!(body["messages"][3]["tool_call_id"], "call_1");
        assert_eq!(body["tools"][0]["function"]["name"], "read");
        // max_tokens is always sent: Anthropic requires it, others ignore it.
        assert!(body["max_tokens"].is_number());
    }

    #[test]
    fn repairs_fenced_tool_arguments() {
        assert_eq!(parse_args("{\"path\":\"a\"}")["path"], "a");
        assert_eq!(parse_args("```json\n{\"path\":\"b\"}\n```")["path"], "b");
        assert_eq!(parse_args("not json"), Value::Null);
    }
}
