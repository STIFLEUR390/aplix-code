//! genai-backed transport. `proto` is the only crate allowed to know a vendor
//! protocol, and `genai` is the only transport dependency.

use async_trait::async_trait;
use futures_util::StreamExt;
use genai::adapter::AdapterKind;
use genai::chat::{
    CacheControl, ChatMessage, ChatOptions, ChatRequest, ChatRole, ChatStreamEvent, ContentPart,
    MessageContent, Tool, ToolResponse,
};
use genai::resolver::{AuthData, Endpoint, ServiceTargetResolver};
use genai::{Client, ModelIden, ModelName, ModelSpec, ServiceTarget};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::ir::{Block, Request, Role, StopReason, Usage};
use crate::provider::{Provider, ProviderError, ProviderEvent};

const MAX_RETRIES: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    OpenAi,
    OpenAiResp,
    Anthropic,
    Gemini,
    Ollama,
}

impl Protocol {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "openai" => Some(Self::OpenAi),
            "openai-resp" | "openai_resp" | "responses" => Some(Self::OpenAiResp),
            "anthropic" => Some(Self::Anthropic),
            "gemini" => Some(Self::Gemini),
            "ollama" => Some(Self::Ollama),
            _ => None,
        }
    }

    fn adapter_kind(self) -> AdapterKind {
        match self {
            Self::OpenAi => AdapterKind::OpenAI,
            Self::OpenAiResp => AdapterKind::OpenAIResp,
            Self::Anthropic => AdapterKind::Anthropic,
            Self::Gemini => AdapterKind::Gemini,
            Self::Ollama => AdapterKind::Ollama,
        }
    }

    fn explicit_cache(self) -> bool {
        // Anthropic needs an explicit breakpoint; OpenAI caches the prefix
        // automatically and a stray breakpoint can be rejected.
        matches!(self, Self::Anthropic)
    }
}

pub struct GenaiProvider {
    client: Client,
    protocol: Protocol,
    model: String,
    cache: bool,
}

impl GenaiProvider {
    pub fn new(
        protocol: Protocol,
        model: impl Into<String>,
        api_key: Option<String>,
        base_url: Option<String>,
    ) -> Result<Self, ProviderError> {
        let adapter = protocol.adapter_kind();
        // genai joins the endpoint as a URL base: a trailing slash is required,
        // otherwise the last path segment (`/v1`) is replaced.
        let base_url = base_url.map(|url| {
            let url = url.trim_end_matches('/');
            format!("{url}/")
        });
        let resolver = ServiceTargetResolver::from_resolver_fn(
            move |target: ServiceTarget| -> Result<ServiceTarget, genai::resolver::Error> {
                let endpoint = match &base_url {
                    Some(url) => Endpoint::from_owned(url.clone()),
                    None => target.endpoint,
                };
                let auth = match &api_key {
                    Some(key) => AuthData::from_single(key.clone()),
                    None => AuthData::None,
                };
                Ok(ServiceTarget {
                    endpoint,
                    auth,
                    model: ModelIden::new(adapter, target.model.model_name),
                })
            },
        );
        let client = Client::builder()
            .with_service_target_resolver(resolver)
            .build()
            .map_err(|error| ProviderError::Transport(error.to_string()))?;
        Ok(Self {
            client,
            protocol,
            model: model.into(),
            cache: true,
        })
    }

    /// `APLIX_API_KEY` / `APLIX_BASE_URL`; Ollama needs no key.
    pub fn from_env(
        protocol: Protocol,
        model: impl Into<String>,
        base_url: Option<String>,
    ) -> Result<Self, ProviderError> {
        let api_key = std::env::var("APLIX_API_KEY")
            .ok()
            .filter(|key| !key.trim().is_empty());
        let base_url = base_url.or_else(|| std::env::var("APLIX_BASE_URL").ok());
        Self::new(protocol, model, api_key, base_url)
    }

    /// Baseline for the token measurement: same protocol, no cache hints.
    pub fn without_cache(mut self) -> Self {
        self.cache = false;
        self
    }

    fn model_iden(&self) -> ModelIden {
        ModelIden::new(
            self.protocol.adapter_kind(),
            ModelName::new(self.model.as_str()),
        )
    }

    fn chat_options(&self, req: &Request) -> ChatOptions {
        let mut options = ChatOptions::default()
            .with_capture_usage(true)
            .with_capture_content(true)
            .with_capture_tool_calls(true)
            .with_capture_reasoning_content(true)
            .with_max_tokens(req.options.max_tokens);
        if let Some(temperature) = req.options.temperature {
            options = options.with_temperature(temperature as f64);
        }
        if !self.cache {
            return options;
        }
        if self.protocol.explicit_cache() {
            options = options.with_cache_control(CacheControl::Ephemeral);
        }
        if matches!(self.protocol, Protocol::OpenAi | Protocol::OpenAiResp) {
            // A stable key improves cache routing; the value only has to be
            // identical for an identical prefix.
            options = options.with_prompt_cache_key(cache_key(req));
        }
        options
    }

    async fn exec_with_retry(
        &self,
        model: ModelSpec,
        chat_req: ChatRequest,
        options: &ChatOptions,
        cancel: &CancellationToken,
    ) -> Result<genai::chat::ChatStreamResponse, ProviderError> {
        let mut attempt = 0;
        loop {
            let result = tokio::select! {
                _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
                result = self.client.exec_chat_stream(model.clone(), chat_req.clone(), Some(options)) => result,
            };
            match result {
                Ok(response) => return Ok(response),
                Err(error) => {
                    let retryable = matches!(http_status(&error), Some(429 | 500..=599));
                    if !retryable || attempt >= MAX_RETRIES {
                        return Err(map_error(error));
                    }
                    let wait = std::time::Duration::from_secs(1u64 << attempt.min(7));
                    attempt += 1;
                    tracing::warn!("provider retry {attempt} in {:?}", wait);
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
                        _ = tokio::time::sleep(wait) => {}
                    }
                }
            }
        }
    }
}

/// Hash of everything that belongs to the stable prefix.
pub fn cache_key(req: &Request) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(req.model.model.as_bytes());
    for block in &req.system {
        if let Block::Text { text } = block {
            hasher.update(text.as_bytes());
        }
    }
    for tool in &req.tools {
        hasher.update(tool.name.as_bytes());
        hasher.update(
            serde_json::to_string(&tool.schema)
                .unwrap_or_default()
                .as_bytes(),
        );
    }
    hasher
        .finalize()
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// IR -> genai request. The prefix order is fixed: system, tools, history.
pub fn to_chat_request(req: &Request, explicit_cache: bool) -> ChatRequest {
    let system = req
        .system
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n");

    let mut messages = Vec::new();
    for turn in &req.turns {
        let message = match turn.role {
            Role::System => {
                let text = joined_text(&turn.blocks);
                if text.is_empty() {
                    continue;
                }
                ChatMessage::system(text)
            }
            Role::User => ChatMessage::user(joined_text(&turn.blocks)),
            Role::Assistant => {
                let mut parts = Vec::new();
                for block in &turn.blocks {
                    match block {
                        Block::Reasoning { text, signature } => {
                            if !text.is_empty() {
                                parts.push(ContentPart::ReasoningContent(text.clone()));
                            }
                            if let Some(signature) = signature
                                && !signature.is_empty()
                            {
                                parts.push(ContentPart::ThoughtSignature(signature.clone()));
                            }
                        }
                        Block::Text { text } => {
                            if !text.is_empty() {
                                parts.push(ContentPart::Text(text.clone()));
                            }
                        }
                        Block::ToolCall { id, name, args } => {
                            parts.push(ContentPart::ToolCall(genai::chat::ToolCall {
                                call_id: id.clone(),
                                fn_name: name.clone(),
                                fn_arguments: args.clone(),
                                thought_signatures: None,
                            }));
                        }
                        _ => {}
                    }
                }
                ChatMessage::new(ChatRole::Assistant, MessageContent::from_parts(parts))
            }
            Role::Tool => {
                let responses = turn
                    .blocks
                    .iter()
                    .filter_map(|block| match block {
                        Block::ToolResult {
                            call_id,
                            content,
                            is_error,
                        } => Some(ToolResponse::new(
                            call_id.clone(),
                            if *is_error {
                                format!("ERROR: {content}")
                            } else {
                                content.clone()
                            },
                        )),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                ChatMessage::new(
                    ChatRole::Tool,
                    MessageContent::from_tool_responses(responses),
                )
            }
        };
        messages.push(message);
    }

    let mut chat_req = ChatRequest::new(messages);
    if !system.is_empty() {
        chat_req = chat_req.with_system(system);
    }
    if !req.tools.is_empty() {
        chat_req = chat_req.with_tools(req.tools.iter().map(|spec| {
            Tool::new(spec.name.clone())
                .with_description(spec.description.clone())
                .with_schema(spec.schema.clone())
        }));
    }
    if explicit_cache {
        // Message-level breakpoints are handled by the adapter when it supports
        // them; `ChatOptions::with_cache_control` already applies request-level.
    }
    chat_req
}

fn joined_text(blocks: &[Block]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[async_trait]
impl Provider for GenaiProvider {
    fn name(&self) -> &str {
        match self.protocol {
            Protocol::OpenAi => "openai",
            Protocol::OpenAiResp => "openai-resp",
            Protocol::Anthropic => "anthropic",
            Protocol::Gemini => "gemini",
            Protocol::Ollama => "ollama",
        }
    }

    async fn stream(
        &self,
        req: Request,
        tx: mpsc::Sender<ProviderEvent>,
        cancel: CancellationToken,
    ) -> Result<(), ProviderError> {
        let chat_req = to_chat_request(&req, self.protocol.explicit_cache());
        let options = self.chat_options(&req);
        let model = ModelSpec::from_iden(self.model_iden());

        let mut chat_stream = self
            .exec_with_retry(model, chat_req, &options, &cancel)
            .await?;

        let mut sent_text = false;
        let mut sent_reasoning = false;
        while let Some(event) = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            event = chat_stream.stream.next() => event,
        } {
            let event = event.map_err(map_error)?;
            match event {
                ChatStreamEvent::Start | ChatStreamEvent::Heartbeat => {}
                ChatStreamEvent::Chunk(chunk) => {
                    sent_text = true;
                    send(
                        &tx,
                        ProviderEvent::Text {
                            text: chunk.content,
                        },
                    )
                    .await?;
                }
                ChatStreamEvent::ReasoningChunk(chunk) => {
                    sent_reasoning = true;
                    send(
                        &tx,
                        ProviderEvent::Reasoning {
                            text: chunk.content,
                            signature: None,
                        },
                    )
                    .await?;
                }
                ChatStreamEvent::ThoughtSignatureChunk(chunk) => {
                    send(
                        &tx,
                        ProviderEvent::Reasoning {
                            text: String::new(),
                            signature: Some(chunk.content),
                        },
                    )
                    .await?;
                }
                ChatStreamEvent::ToolCallChunk(_) => {}
                ChatStreamEvent::End(end) => {
                    let usage = end.captured_usage.map(Into::into).unwrap_or_default();
                    let stop = stop_reason(end.captured_stop_reason.as_ref());
                    let captured = end.captured_content.unwrap_or_default();
                    // Some providers only send captured content at the end.
                    if !sent_text {
                        for part in captured.parts() {
                            if let ContentPart::Text(text) = part
                                && !text.is_empty()
                            {
                                send(&tx, ProviderEvent::Text { text: text.clone() }).await?;
                            }
                        }
                    }
                    if !sent_reasoning {
                        for part in captured.parts() {
                            if let ContentPart::ReasoningContent(text) = part
                                && !text.is_empty()
                            {
                                send(
                                    &tx,
                                    ProviderEvent::Reasoning {
                                        text: text.clone(),
                                        signature: None,
                                    },
                                )
                                .await?;
                            }
                        }
                    }
                    for part in captured.into_parts() {
                        if let ContentPart::ToolCall(call) = part {
                            send(
                                &tx,
                                ProviderEvent::ToolCall {
                                    id: call.call_id,
                                    name: call.fn_name,
                                    args: call.fn_arguments,
                                },
                            )
                            .await?;
                        }
                    }
                    if usage != Usage::default() {
                        send(&tx, ProviderEvent::Usage(usage)).await?;
                    }
                    send(&tx, ProviderEvent::Done { stop }).await?;
                    return Ok(());
                }
            }
        }
        // Stream ended without End: treat as a completed empty turn.
        send(
            &tx,
            ProviderEvent::Done {
                stop: StopReason::EndTurn,
            },
        )
        .await?;
        Ok(())
    }
}

async fn send(tx: &mpsc::Sender<ProviderEvent>, event: ProviderEvent) -> Result<(), ProviderError> {
    tx.send(event)
        .await
        .map_err(|_| ProviderError::Transport("engine dropped the event channel".into()))
}

fn http_status(error: &genai::Error) -> Option<u16> {
    match error {
        genai::Error::HttpError { status, .. } => Some(status.as_u16()),
        _ => None,
    }
}

fn map_error(error: genai::Error) -> ProviderError {
    match &error {
        genai::Error::HttpError { status, body, .. } => match status.as_u16() {
            401 | 403 => ProviderError::Unauthorized,
            429 => ProviderError::RateLimited,
            code => ProviderError::Status {
                code,
                body: body.chars().take(500).collect(),
            },
        },
        genai::Error::RequiresApiKey { .. }
        | genai::Error::NoAuthData { .. }
        | genai::Error::NoAuthResolver { .. } => ProviderError::Unauthorized,
        _ => ProviderError::Transport(error.to_string()),
    }
}

fn stop_reason(reason: Option<&genai::chat::StopReason>) -> StopReason {
    match reason {
        Some(genai::chat::StopReason::ToolCall(_)) => StopReason::ToolUse,
        Some(genai::chat::StopReason::MaxTokens(_)) => StopReason::MaxTokens,
        _ => StopReason::EndTurn,
    }
}

impl From<genai::chat::Usage> for Usage {
    fn from(usage: genai::chat::Usage) -> Self {
        Usage {
            input: usage.prompt_tokens.unwrap_or(0).max(0) as u64,
            output: usage.completion_tokens.unwrap_or(0).max(0) as u64,
            cached: usage
                .prompt_tokens_details
                .and_then(|details| details.cached_tokens)
                .unwrap_or(0)
                .max(0) as u64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{ChatOptions, Effect, ModelRef, ToolSpec, Turn};
    use serde_json::json;

    fn request(turns: Vec<Turn>) -> Request {
        Request {
            system: vec![Block::text("tu es un agent")],
            tools: vec![ToolSpec {
                name: "read".into(),
                description: "lit".into(),
                schema: json!({"type": "object"}),
                effect: Effect::Read,
            }],
            turns,
            model: ModelRef {
                provider: "openai".into(),
                model: "gpt-test".into(),
            },
            options: ChatOptions::default(),
        }
    }

    #[test]
    fn maps_the_ir_to_genai_messages() {
        let req = request(vec![
            Turn::text(Role::User, "lis a.txt"),
            Turn::new(
                Role::Assistant,
                vec![
                    Block::Reasoning {
                        text: "je réfléchis".into(),
                        signature: Some("sig-1".into()),
                    },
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
        ]);
        let chat = to_chat_request(&req, true);
        assert_eq!(chat.system.as_deref(), Some("tu es un agent"));
        assert_eq!(chat.messages.len(), 3);
        assert_eq!(chat.tools.as_ref().map(|t| t.len()), Some(1));
        let assistant = &chat.messages[1];
        assert!(assistant.content.contains_reasoning_content());
        assert!(assistant.content.contains_thought_signature());
        assert!(assistant.content.contains_tool_call());
        assert!(chat.messages[2].content.contains_tool_response());
    }

    #[test]
    fn the_cache_key_only_depends_on_the_stable_prefix() {
        let first = request(vec![Turn::text(Role::User, "un")]);
        let second = request(vec![
            Turn::text(Role::User, "un"),
            Turn::text(Role::Assistant, "deux"),
            Turn::text(Role::User, "trois"),
        ]);
        assert_eq!(cache_key(&first), cache_key(&second));
        let mut changed = request(vec![]);
        changed.system = vec![Block::text("autre système")];
        assert_ne!(cache_key(&first), cache_key(&changed));
    }

    #[test]
    fn protocols_parse_from_cli_names() {
        assert_eq!(Protocol::parse("openai"), Some(Protocol::OpenAi));
        assert_eq!(Protocol::parse("openai-resp"), Some(Protocol::OpenAiResp));
        assert_eq!(Protocol::parse("anthropic"), Some(Protocol::Anthropic));
        assert_eq!(Protocol::parse("gemini"), Some(Protocol::Gemini));
        assert_eq!(Protocol::parse("ollama"), Some(Protocol::Ollama));
        assert_eq!(Protocol::parse("nope"), None);
    }
}
