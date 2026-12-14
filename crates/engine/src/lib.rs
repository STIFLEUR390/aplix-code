//! The agent loop: model call, tool execution, results, step cap, compaction.
//!
//! No terminal, no window, no CLI parser here: the engine only emits events.

pub mod permissions;

use std::path::PathBuf;
use std::sync::Arc;

use aplix_proto::{
    Block, ChatOptions, ModelRef, ProviderError, ProviderEvent, Request, Role, SharedProvider,
    StopReason, Turn, Usage,
};
use aplix_store::{SessionStore, StoreError};
use aplix_tools::{Registry, ReviewQueue, ToolContext, bash};
use serde::Serialize;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

pub use aplix_proto::Harness;
pub use permissions::{Decision, Mode, Policy, RulesFile};

/// Hard cap on model round-trips inside one user turn.
pub const MAX_STEPS: u32 = 200;
const NUDGE_AT: u32 = MAX_STEPS * 7 / 10;
const NUDGE_WINDOW: u32 = 10;
const DEFAULT_CONTEXT_WINDOW: u64 = 128_000;
const KEEP_LAST_TURNS: usize = 6;

const NUDGE_TEXT: &str =
    "[système] Il reste peu d'étapes. Termine la tâche ou explique ce qui bloque.";

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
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
    Compacted {
        removed_turns: usize,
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

/// When to compact: an absolute token budget or a share of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CompactAt {
    Tokens(u64),
    Percent(f64),
}

impl Default for CompactAt {
    fn default() -> Self {
        Self::Percent(0.85)
    }
}

impl CompactAt {
    /// `100k`, `100000` or `85%`.
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if let Some(percent) = value.strip_suffix('%') {
            let percent = percent.parse::<f64>().ok()?;
            if percent > 0.0 && percent <= 100.0 {
                return Some(Self::Percent(percent / 100.0));
            }
            return None;
        }
        let digits = value
            .strip_suffix(['k', 'K'])
            .map(|digits| (digits, 1000))
            .unwrap_or((value, 1));
        digits
            .0
            .parse::<u64>()
            .ok()
            .map(|n| Self::Tokens(n * digits.1))
    }

    pub fn tokens(self, context_window: u64) -> u64 {
        match self {
            Self::Tokens(tokens) => tokens,
            Self::Percent(share) => (context_window as f64 * share) as u64,
        }
    }
}

pub struct Engine {
    pub provider: SharedProvider,
    pub registry: Arc<Registry>,
    pub policy: Policy,
    pub session: SessionStore,
    pub workspace: PathBuf,
    pub out_dir: PathBuf,
    pub model: ModelRef,
    pub options: ChatOptions,
    pub harness: Harness,
    pub compact_at: CompactAt,
    pub context_window: u64,
    /// When set, file writes are proposed instead of applied.
    pub review: Option<Arc<ReviewQueue>>,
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
            registry: Arc::new(registry),
            policy,
            session,
            workspace,
            out_dir: aplix_store::out_dir(),
            model,
            options: ChatOptions::default(),
            harness: Harness::native(),
            compact_at: CompactAt::default(),
            context_window: DEFAULT_CONTEXT_WINDOW,
            review: None,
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
        self.maybe_compact(events).await?;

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
            self.maybe_compact(events).await?;

            let specs = self.registry.specs();
            let mut request = Request {
                system: vec![Block::text(self.harness.system_prompt(&specs))],
                tools: if self.harness.is_native() {
                    specs
                } else {
                    Vec::new()
                },
                turns: self.turns.clone(),
                model: self.model.clone(),
                options: self.options.clone(),
            };
            // Non-native harnesses never announce native tools.
            if !self.harness.is_native() {
                request.tools.clear();
            }

            let mut assistant = self.collect_provider(request, events, cancel).await?;
            usage = merge_usage(usage, assistant.usage);

            if !self.harness.is_native() {
                let (text, parsed) = self.harness.parse_calls(&assistant.text);
                assistant.text = text;
                assistant.calls = parsed
                    .into_iter()
                    .enumerate()
                    .map(|(index, (name, args))| Call {
                        id: format!("call_{steps}_{index}"),
                        name,
                        args,
                    })
                    .collect();
                // The provider has no native tool protocol: a parsed call is
                // the tool-use signal, whatever it reported as stop reason.
                if !assistant.calls.is_empty() {
                    assistant.stop = StopReason::ToolUse;
                }
            }

            let mut blocks = Vec::new();
            if !assistant.reasoning.is_empty() || assistant.signature.is_some() {
                blocks.push(Block::Reasoning {
                    text: assistant.reasoning,
                    signature: assistant.signature,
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

            // A tool call is a tool call, whatever stop reason the provider
            // reported: OpenAI Responses says `completed` with a function call.
            if calls.is_empty() {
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

            let results = self.run_calls(&calls, events, approvals, cancel).await?;
            let tool_turn = if self.harness.is_native() {
                Turn::new(Role::Tool, results)
            } else {
                // No native tool protocol: results go back as user text.
                let formatted = results
                    .iter()
                    .filter_map(|block| match block {
                        Block::ToolResult {
                            call_id,
                            content,
                            is_error,
                        } => Some(self.harness.format_result(call_id, content, *is_error)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Turn::text(Role::User, formatted)
            };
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
                    Some(ProviderEvent::Text { text }) => {
                        draft.text.push_str(&text);
                        emit(events, Event::Delta { text }).await;
                    }
                    Some(ProviderEvent::Reasoning { text, signature }) => {
                        draft.reasoning.push_str(&text);
                        if signature.is_some() {
                            draft.signature = signature;
                        }
                        if !text.is_empty() {
                            emit(events, Event::Reasoning { text }).await;
                        }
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

    /// Decide, then run the allowed calls concurrently and keep result order.
    async fn run_calls(
        &mut self,
        calls: &[Call],
        events: &mpsc::Sender<Event>,
        approvals: &mut mpsc::Receiver<Decision>,
        cancel: &CancellationToken,
    ) -> Result<Vec<Block>, EngineError> {
        let mut results: Vec<Option<Block>> = vec![None; calls.len()];
        let mut allowed: Vec<(usize, Call)> = Vec::new();

        for (index, call) in calls.iter().enumerate() {
            match self.gate(call, events, approvals, cancel).await? {
                Gate::Run => allowed.push((index, call.clone())),
                Gate::Result(block) => results[index] = Some(block),
            }
        }

        let mut set = JoinSet::new();
        for (index, call) in allowed {
            let registry = self.registry.clone();
            let ctx = ToolContext {
                root: self.workspace.clone(),
                out_dir: self.out_dir.clone(),
                cancel: cancel.child_token(),
                review: self.review.clone(),
            };
            emit(
                events,
                Event::ToolStart {
                    call_id: call.id.clone(),
                    name: call.name.clone(),
                    args_view: subject_for(&call.name, &call.args),
                },
            )
            .await;
            set.spawn(async move {
                let result = registry.run(&call.name, &ctx, call.args.clone()).await;
                (index, call, result)
            });
        }

        let mut outcomes = Vec::new();
        while let Some(joined) = tokio::select! {
            _ = cancel.cancelled() => {
                set.abort_all();
                return Err(EngineError::Cancelled);
            }
            joined = set.join_next() => joined,
        } {
            match joined {
                Ok(outcome) => outcomes.push(outcome),
                Err(error) => {
                    tracing::error!("tool task failed: {error}");
                    return Err(EngineError::Cancelled);
                }
            }
        }
        outcomes.sort_by_key(|(index, _, _)| *index);

        for (index, call, result) in outcomes {
            let (content, is_error, summary, reduced, full_path) = match result {
                Ok(output) => {
                    let summary = first_line(&output.text);
                    (
                        output.text,
                        output.exit_code.is_some_and(|code| code != 0),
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
                    full_path: full_path.map(|path| path.display().to_string()),
                    summary,
                },
            )
            .await;
            results[index] = Some(Block::tool_result(&call.id, content, is_error));
        }

        Ok(results.into_iter().flatten().collect::<Vec<_>>())
    }

    async fn gate(
        &mut self,
        call: &Call,
        events: &mpsc::Sender<Event>,
        approvals: &mut mpsc::Receiver<Decision>,
        cancel: &CancellationToken,
    ) -> Result<Gate, EngineError> {
        let specs = self.registry.specs();
        let Some(spec) = specs.iter().find(|spec| spec.name == call.name) else {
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
            return Ok(Gate::Result(Block::tool_result(&call.id, message, true)));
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

        match decision {
            Decision::Allow => Ok(Gate::Run),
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
                Ok(Gate::Result(Block::tool_result(&call.id, message, true)))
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
                        Ok(Gate::Run)
                    }
                    Some(Decision::Confirm) => {
                        self.policy.remember(&call.name);
                        Ok(Gate::Run)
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
                        Ok(Gate::Result(Block::tool_result(&call.id, message, true)))
                    }
                }
            }
        }
    }

    /// Replace the middle of the history with a deterministic summary. The
    /// system prompt, the tools and the last turns are never touched.
    pub async fn maybe_compact(&mut self, events: &mpsc::Sender<Event>) -> Result<(), EngineError> {
        let limit = self.compact_at.tokens(self.context_window);
        if self.turns.len() <= KEEP_LAST_TURNS + 2 {
            return Ok(());
        }
        if self.estimate_tokens() < limit {
            return Ok(());
        }
        let total = self.turns.len();
        let keep_from = total - KEEP_LAST_TURNS;
        let start = 2.min(keep_from);
        if keep_from <= start {
            return Ok(());
        }
        let removed = keep_from - start;
        let calls = self.turns[start..keep_from]
            .iter()
            .flat_map(|turn| &turn.blocks)
            .filter(|block| matches!(block, Block::ToolCall { .. }))
            .count();
        let results = self.turns[start..keep_from]
            .iter()
            .flat_map(|turn| &turn.blocks)
            .filter(|block| matches!(block, Block::ToolResult { .. }))
            .count();
        let summary = format!(
            "[historique compacté] {} tours et {} appels d'outils retirés ({} résultats). \
             Les fichiers ont pu changer : relis avant d'agir.",
            removed, calls, results
        );
        let mut compacted = self.turns[..start].to_vec();
        compacted.push(Turn::text(Role::User, summary));
        compacted.extend_from_slice(&self.turns[keep_from..]);
        self.turns = compacted;
        self.session.append(
            "meta",
            serde_json::json!({"compacted": removed, "kept": KEEP_LAST_TURNS}),
        )?;
        emit(
            events,
            Event::Compacted {
                removed_turns: removed,
            },
        )
        .await;
        Ok(())
    }

    fn estimate_tokens(&self) -> u64 {
        let mut chars = 0usize;
        for block in self.turns.iter().flat_map(|turn| &turn.blocks) {
            match block {
                Block::Text { text } => chars += text.len(),
                Block::Reasoning { text, .. } => chars += text.len(),
                Block::ToolCall { args, .. } => chars += args.to_string().len(),
                Block::ToolResult { content, .. } => chars += content.len(),
                Block::Image { data, .. } => chars += data.len(),
            }
        }
        for spec in self.registry.specs() {
            chars += serde_json::to_string(&spec.schema)
                .map(|s| s.len())
                .unwrap_or(0);
            chars += spec.description.len();
        }
        (chars / 4) as u64
    }
}

enum Gate {
    Run,
    Result(Block),
}

#[derive(Debug, Default)]
struct AssistantDraft {
    text: String,
    reasoning: String,
    signature: Option<String>,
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
