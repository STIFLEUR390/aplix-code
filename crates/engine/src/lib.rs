//! The agent loop: model call, tool execution, results, step cap.
//!
//! No terminal, no window, no CLI parser here: the engine only emits events.

pub mod permissions;

use std::path::PathBuf;

use aplix_proto::{
    Block, ChatOptions, ModelRef, ProviderError, ProviderEvent, Request, Role, SYSTEM_PROMPT,
    SharedProvider, StopReason, ToolSpec, Turn, Usage,
};
use aplix_store::{SessionStore, StoreError};
use aplix_tools::{Registry, ToolContext, bash};
use serde::Serialize;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use permissions::{Decision, Mode, Policy, RulesFile};

/// Hard cap on model round-trips inside one user turn.
pub const MAX_STEPS: u32 = 200;
const NUDGE_AT: u32 = MAX_STEPS * 7 / 10;
const NUDGE_WINDOW: u32 = 10;

const NUDGE_TEXT: &str =
    "[système] Il reste peu d'étapes. Termine la tâche ou explique ce qui bloque.";

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Delta {
        text: String,
    },
    Reasoning {
        text: String,
    },
    ToolStart {
        call_id: String,
        name: String,
        args_view: String,
    },
    ToolEnd {
        call_id: String,
        name: String,
        ok: bool,
        reduced: bool,
        full_path: Option<String>,
        summary: String,
    },
    ApprovalRequest {
        approval_id: String,
        tool: String,
        kind: String,
        preview: String,
    },
    TurnEnd {
        reason: String,
        usage: Usage,
        steps: u32,
    },
    Error {
        code: String,
        message: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("cancelled")]
    Cancelled,
    #[error("step limit reached ({MAX_STEPS} steps)")]
    StepLimit,
}

#[derive(Debug, Clone)]
pub struct TurnOutcome {
    pub text: String,
    pub usage: Usage,
    pub steps: u32,
}

pub struct Engine {
    pub provider: SharedProvider,
    pub registry: Registry,
    pub policy: Policy,
    pub session: SessionStore,
    pub workspace: PathBuf,
    pub out_dir: PathBuf,
    pub model: ModelRef,
    pub options: ChatOptions,
    pub system: Vec<Block>,
    turns: Vec<Turn>,
}

impl Engine {
    pub fn new(
        provider: SharedProvider,
        registry: Registry,
        policy: Policy,
        session: SessionStore,
        workspace: PathBuf,
        model: ModelRef,
    ) -> Result<Self, EngineError> {
        let turns = session.replay()?;
        Ok(Self {
            provider,
            registry,
            policy,
            session,
            workspace,
            out_dir: aplix_store::out_dir(),
            model,
            options: ChatOptions::default(),
            system: vec![Block::text(SYSTEM_PROMPT)],
            turns,
        })
    }

    pub fn turns(&self) -> &[Turn] {
        &self.turns
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.policy.mode = mode;
    }

    /// Run one user turn to completion. `approvals` yields the user's answer for
    /// each `ApprovalRequest` event.
    pub async fn run_turn(
        &mut self,
        prompt: &str,
        events: &mpsc::Sender<Event>,
        approvals: &mut mpsc::Receiver<Decision>,
        cancel: &CancellationToken,
    ) -> Result<TurnOutcome, EngineError> {
        let user_turn = Turn::text(Role::User, prompt);
        self.turns.push(user_turn.clone());
        self.session.append_turn(&user_turn)?;

        let mut usage = Usage::default();
        let mut steps = 0;

        loop {
            if steps >= MAX_STEPS {
                emit(
                    events,
                    Event::Error {
                        code: "step_limit".into(),
                        message: format!("stopped after {MAX_STEPS} steps"),
                    },
                )
                .await;
                return Err(EngineError::StepLimit);
            }
            if steps == NUDGE_AT || steps + NUDGE_WINDOW == MAX_STEPS {
                self.turns.push(Turn::text(Role::User, NUDGE_TEXT));
            }
            steps += 1;

            let request = Request {
                system: self.system.clone(),
                tools: self.registry.specs(),
                turns: self.turns.clone(),
                model: self.model.clone(),
                options: self.options.clone(),
            };
            let assistant = self.collect_provider(request, events, cancel).await?;
            usage = merge_usage(usage, assistant.usage);

            let mut blocks = Vec::new();
            if !assistant.reasoning.is_empty() {
                blocks.push(Block::Reasoning {
                    text: assistant.reasoning,
                    signature: None,
                });
            }
            if !assistant.text.is_empty() {
                blocks.push(Block::text(assistant.text));
            }
            for call in &assistant.calls {
                blocks.push(Block::ToolCall {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    args: call.args.clone(),
                });
            }
            if blocks.is_empty() {
                blocks.push(Block::text(""));
            }

            let stop = assistant.stop;
            let calls = assistant.calls;
            let text = assistant_text(&blocks);

            if !blocks.is_empty() {
                let turn = Turn::new(Role::Assistant, blocks);
                self.turns.push(turn.clone());
                self.session.append_turn(&turn)?;
            }

            if calls.is_empty() || stop == StopReason::EndTurn {
                emit(
                    events,
                    Event::TurnEnd {
                        reason: match stop {
                            StopReason::MaxTokens => "max_tokens",
                            StopReason::EndTurn => "end_turn",
                            StopReason::ToolUse => "tool_use",
                            StopReason::Cancelled => "cancelled",
                        }
                        .into(),
                        usage,
                        steps,
                    },
                )
                .await;
                return Ok(TurnOutcome { text, usage, steps });
            }

            let mut results = Vec::new();
            for call in calls {
                results.push(self.run_call(&call, events, approvals, cancel).await?);
            }
            let tool_turn = Turn::new(Role::Tool, results);
            self.turns.push(tool_turn.clone());
            self.session.append_turn(&tool_turn)?;
        }
    }

    async fn collect_provider(
        &self,
        request: Request,
        events: &mpsc::Sender<Event>,
        cancel: &CancellationToken,
    ) -> Result<AssistantDraft, EngineError> {
        let (tx, mut rx) = mpsc::channel(64);
        let provider = self.provider.clone();
        let token = cancel.child_token();
        let handle = tokio::spawn(async move { provider.stream(request, tx, token).await });

        let mut draft = AssistantDraft::default();
        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    handle.abort();
                    emit(events, Event::Error { code: "cancelled".into(), message: "turn cancelled".into() }).await;
                    return Err(EngineError::Cancelled);
                }
                event = rx.recv() => match event {
                    None => break,
                    Some(ProviderEvent::Text(text)) => {
                        draft.text.push_str(&text);
                        emit(events, Event::Delta { text }).await;
                    }
                    Some(ProviderEvent::Reasoning(text)) => {
                        draft.reasoning.push_str(&text);
                        emit(events, Event::Reasoning { text }).await;
                    }
                    Some(ProviderEvent::ToolCall { id, name, args }) => {
                        draft.calls.push(Call { id, name, args });
                    }
                    Some(ProviderEvent::Usage(usage)) => draft.usage = usage,
                    Some(ProviderEvent::Done { stop }) => draft.stop = stop,
                }
            }
        }
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                if matches!(error, ProviderError::Cancelled) {
                    return Err(EngineError::Cancelled);
                }
                emit(
                    events,
                    Event::Error {
                        code: "provider".into(),
                        message: error.to_string(),
                    },
                )
                .await;
                return Err(EngineError::Provider(error));
            }
            Err(_) => return Err(EngineError::Cancelled),
        }
        Ok(draft)
    }

    async fn run_call(
        &mut self,
        call: &Call,
        events: &mpsc::Sender<Event>,
        approvals: &mut mpsc::Receiver<Decision>,
        cancel: &CancellationToken,
    ) -> Result<Block, EngineError> {
        let spec: Option<ToolSpec> = self
            .registry
            .specs()
            .into_iter()
            .find(|s| s.name == call.name);
        let Some(spec) = spec else {
            let message = format!("unknown tool `{}`", call.name);
            emit(
                events,
                Event::ToolEnd {
                    call_id: call.id.clone(),
                    name: call.name.clone(),
                    ok: false,
                    reduced: false,
                    full_path: None,
                    summary: message.clone(),
                },
            )
            .await;
            return Ok(Block::tool_result(&call.id, message, true));
        };
        let subject = subject_for(&call.name, &call.args);
        let effect = if call.name == "bash" {
            bash::classify(&subject)
        } else {
            spec.effect
        };
        let must_confirm = call.name == "bash" && bash::needs_confirm(&subject);

        let mut decision = self
            .policy
            .decide(&call.name, effect, &subject, must_confirm);
        if must_confirm && !matches!(decision, Decision::Deny(_)) {
            decision = Decision::Confirm;
        }

        let allowed = match decision {
            Decision::Allow => true,
            Decision::Deny(reason) => {
                let message = format!("permission denied ({reason})");
                emit(
                    events,
                    Event::ToolEnd {
                        call_id: call.id.clone(),
                        name: call.name.clone(),
                        ok: false,
                        reduced: false,
                        full_path: None,
                        summary: message.clone(),
                    },
                )
                .await;
                return Ok(Block::tool_result(&call.id, message, true));
            }
            Decision::Ask | Decision::Confirm => {
                let kind = if matches!(decision, Decision::Confirm) {
                    "confirm"
                } else {
                    "ask"
                };
                emit(
                    events,
                    Event::ApprovalRequest {
                        approval_id: call.id.clone(),
                        tool: call.name.clone(),
                        kind: kind.to_string(),
                        preview: preview(&call.name, &call.args),
                    },
                )
                .await;
                let answer = tokio::select! {
                    _ = cancel.cancelled() => return Err(EngineError::Cancelled),
                    answer = approvals.recv() => answer,
                };
                match answer {
                    Some(Decision::Allow) | Some(Decision::Ask) => {
                        self.policy.remember(&call.name);
                        true
                    }
                    Some(Decision::Confirm) => {
                        self.policy.remember(&call.name);
                        true
                    }
                    Some(Decision::Deny(_)) | None => {
                        let message = "permission denied by user".to_string();
                        emit(
                            events,
                            Event::ToolEnd {
                                call_id: call.id.clone(),
                                name: call.name.clone(),
                                ok: false,
                                reduced: false,
                                full_path: None,
                                summary: message.clone(),
                            },
                        )
                        .await;
                        return Ok(Block::tool_result(&call.id, message, true));
                    }
                }
            }
        };
        if !allowed {
            return Ok(Block::tool_result(&call.id, "permission denied", true));
        }

        emit(
            events,
            Event::ToolStart {
                call_id: call.id.clone(),
                name: call.name.clone(),
                args_view: subject.clone(),
            },
        )
        .await;

        let ctx = ToolContext {
            root: self.workspace.clone(),
            out_dir: self.out_dir.clone(),
            cancel: cancel.child_token(),
        };
        let (content, is_error, summary, reduced, full_path) =
            match self.registry.run(&call.name, &ctx, call.args.clone()).await {
                Ok(output) => {
                    let summary = first_line(&output.text);
                    (
                        output.text,
                        output.exit_code.is_some_and(|c| c != 0),
                        summary,
                        output.truncated,
                        output.full,
                    )
                }
                Err(error) => (
                    format!("tool error: {error}"),
                    true,
                    error.to_string(),
                    false,
                    None,
                ),
            };
        emit(
            events,
            Event::ToolEnd {
                call_id: call.id.clone(),
                name: call.name.clone(),
                ok: !is_error,
                reduced,
                full_path: full_path.map(|p| p.display().to_string()),
                summary,
            },
        )
        .await;
        Ok(Block::tool_result(&call.id, content, is_error))
    }
}

#[derive(Debug, Default)]
struct AssistantDraft {
    text: String,
    reasoning: String,
    calls: Vec<Call>,
    usage: Usage,
    stop: StopReason,
}

#[derive(Debug, Clone)]
struct Call {
    id: String,
    name: String,
    args: serde_json::Value,
}

fn assistant_text(blocks: &[Block]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn subject_for(tool: &str, args: &serde_json::Value) -> String {
    let key = match tool {
        "bash" => "command",
        _ => "path",
    };
    args.get(key)
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string()
}

fn preview(tool: &str, args: &serde_json::Value) -> String {
    match tool {
        "bash" => subject_for(tool, args),
        "write" => format!(
            "écrire {} ({} octets)",
            subject_for(tool, args),
            args.get("content")
                .and_then(|value| value.as_str())
                .map(|content| content.len())
                .unwrap_or(0)
        ),
        "edit" => format!(
            "modifier {}\n- {}\n+ {}",
            subject_for(tool, args),
            args.get("old").and_then(|v| v.as_str()).unwrap_or_default(),
            args.get("new").and_then(|v| v.as_str()).unwrap_or_default()
        ),
        _ => subject_for(tool, args),
    }
}

fn first_line(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(160)
        .collect()
}

fn merge_usage(a: Usage, b: Usage) -> Usage {
    Usage {
        input: a.input + b.input,
        output: a.output + b.output,
        cached: a.cached + b.cached,
    }
}

async fn emit(events: &mpsc::Sender<Event>, event: Event) {
    // A closed channel means the client is gone; the engine keeps the session
    // coherent and simply drops the event.
    let _ = events.send(event).await;
}
