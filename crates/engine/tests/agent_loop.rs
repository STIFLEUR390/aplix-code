use std::path::Path;
use std::sync::Arc;

use aplix_engine::{CompactAt, Decision, Engine, EngineError, Event, MAX_STEPS, Mode, Policy};
use aplix_proto::{Block, Harness, MockProvider, ModelRef, Role};
use aplix_store::SessionStore;
use aplix_tools::Registry;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn engine_with(
    temp: &Path,
    script: &str,
    mode: Mode,
    harness: Harness,
) -> (Engine, Arc<MockProvider>) {
    let provider = Arc::new(MockProvider::from_json(script).expect("script"));
    let session = SessionStore::create_in(&temp.join("sessions"), temp).expect("session");
    let mut engine = Engine::new(
        provider.clone(),
        Registry::new(),
        Policy::new(mode),
        session,
        temp.to_path_buf(),
        ModelRef {
            provider: "mock".into(),
            model: "mock".into(),
        },
    )
    .expect("engine");
    engine.out_dir = temp.join("out");
    engine.harness = harness;
    (engine, provider)
}

fn engine(temp: &Path, script: &str, mode: Mode) -> (Engine, Arc<MockProvider>) {
    engine_with(temp, script, mode, Harness::native())
}

fn write_step(path: &str, content: &str) -> String {
    format!(
        r#"{{"text":"écris {path}","tool_calls":[{{"name":"write","args":{{"path":"{path}","content":"{content}"}}}}]}}"#
    )
}

fn drain(rx: mpsc::Receiver<Event>) -> tokio::task::JoinHandle<Vec<Event>> {
    tokio::spawn(async move {
        let mut rx = rx;
        let mut seen = Vec::new();
        while let Some(event) = rx.recv().await {
            seen.push(event);
        }
        seen
    })
}

async fn run(
    engine: &mut Engine,
    prompt: &str,
) -> (Result<aplix_engine::TurnOutcome, EngineError>, Vec<Event>) {
    let (events_tx, events_rx) = mpsc::channel(256);
    let consumer = drain(events_rx);
    let (_decisions_tx, mut decisions) = mpsc::channel(4);
    let result = engine
        .run_turn(
            prompt,
            &events_tx,
            &mut decisions,
            &CancellationToken::new(),
        )
        .await;
    drop(events_tx);
    let seen = consumer.await.expect("consumer");
    (result, seen)
}

#[tokio::test]
async fn writes_exactly_the_requested_files_and_replays_history() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = format!(
        r#"{{"steps":[{},{} ,{{"text":"fini"}}]}}"#,
        write_step("README.md", "# projet"),
        write_step(".gitignore", "target/")
    );
    let (mut engine, _provider) = engine(temp.path(), &script, Mode::Yolo);
    let (outcome, seen) = run(&mut engine, "ajoute un README et un .gitignore").await;
    let outcome = outcome.expect("turn");

    assert_eq!(outcome.steps, 3);
    assert_eq!(
        std::fs::read_to_string(temp.path().join("README.md")).expect("readme"),
        "# projet"
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join(".gitignore")).expect("gitignore"),
        "target/"
    );
    let mut files = std::fs::read_dir(temp.path())
        .expect("dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name != "sessions" && name != "out")
        .collect::<Vec<_>>();
    files.sort();
    assert_eq!(files, vec![".gitignore", "README.md"]);

    assert!(
        seen.iter()
            .any(|event| matches!(event, Event::TurnEnd { .. }))
    );
    let turns = engine.turns();
    assert!(turns.iter().any(|turn| {
        turn.blocks
            .iter()
            .any(|block| matches!(block, Block::ToolCall { name, .. } if name == "write"))
    }));
    assert!(turns.iter().any(|turn| turn.role == Role::Tool));
}

#[tokio::test]
async fn plan_mode_refuses_to_write_without_asking() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = format!(
        r#"{{"steps":[{},{{"text":"je ne peux pas écrire"}}]}}"#,
        write_step("build/out.txt", "x")
    );
    let (mut engine, _) = engine(temp.path(), &script, Mode::Plan);
    let (result, seen) = run(&mut engine, "supprime le dossier build").await;
    result.expect("turn");

    assert!(!temp.path().join("build/out.txt").exists());
    assert!(
        !seen
            .iter()
            .any(|event| matches!(event, Event::ApprovalRequest { .. }))
    );
    assert!(seen.iter().any(|event| matches!(
        event,
        Event::ToolEnd { ok: false, summary, .. } if summary.contains("denied")
    )));
}

#[tokio::test]
async fn ask_mode_writes_after_approval() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = format!(
        r#"{{"steps":[{},{{"text":"ok"}}]}}"#,
        write_step("notes.txt", "approuvé")
    );
    let (mut engine, _) = engine(temp.path(), &script, Mode::Ask);
    let (events_tx, events_rx) = mpsc::channel(128);
    let consumer = drain(events_rx);
    let (decisions_tx, mut decisions) = mpsc::channel(4);
    decisions_tx.send(Decision::Allow).await.expect("approval");
    engine
        .run_turn(
            "écris notes.txt",
            &events_tx,
            &mut decisions,
            &CancellationToken::new(),
        )
        .await
        .expect("turn");
    drop(events_tx);
    let seen = consumer.await.expect("consumer");

    assert_eq!(
        std::fs::read_to_string(temp.path().join("notes.txt")).expect("notes"),
        "approuvé"
    );
    assert!(
        seen.iter()
            .any(|event| matches!(event, Event::ApprovalRequest { .. }))
    );
}

#[tokio::test]
async fn executes_tool_calls_even_when_the_provider_reports_end_turn() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = r#"{"steps":[
        {"text":"","stop":"end_turn","tool_calls":[{"name":"write","args":{"path":"resp.txt","content":"ok"}}]},
        {"text":"fini"}
    ]}"#;
    let (mut engine, _) = engine(temp.path(), script, Mode::Yolo);
    let (result, _) = run(&mut engine, "écris resp.txt").await;
    result.expect("turn");
    assert!(temp.path().join("resp.txt").exists());
}

#[tokio::test]
async fn cancelled_turn_returns_cancelled() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (mut engine, _) = engine(temp.path(), r#"{"steps":[{"text":"jamais"}]}"#, Mode::Yolo);
    let (events_tx, events_rx) = mpsc::channel(16);
    let consumer = drain(events_rx);
    let (_decisions_tx, mut decisions) = mpsc::channel(4);
    let token = CancellationToken::new();
    token.cancel();

    let error = engine
        .run_turn("stop", &events_tx, &mut decisions, &token)
        .await
        .expect_err("cancelled");
    drop(events_tx);
    let _ = consumer.await;
    assert!(matches!(error, EngineError::Cancelled));
}

#[tokio::test]
async fn step_cap_stops_a_runaway_loop() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("a.txt"), "x").expect("write");
    let step = r#"{"text":"","tool_calls":[{"name":"read","args":{"path":"a.txt"}}]}"#;
    let script = format!(
        r#"{{"steps":[{}]}}"#,
        vec![step; MAX_STEPS as usize].join(",")
    );
    let (mut engine, _) = engine(temp.path(), &script, Mode::Yolo);
    let (result, _) = run(&mut engine, "boucle").await;
    assert!(matches!(
        result.expect_err("step limit"),
        EngineError::StepLimit
    ));
}

#[tokio::test]
async fn unknown_tool_becomes_an_error_result_not_a_crash() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = r#"{"steps":[
        {"tool_calls":[{"name":"nope","args":{}}]},
        {"text":"je continue"}
    ]}"#;
    let (mut engine, _) = engine(temp.path(), script, Mode::Yolo);
    let (result, seen) = run(&mut engine, "teste un outil inconnu").await;
    result.expect("turn");
    assert!(seen.iter().any(|event| matches!(
        event,
        Event::ToolEnd { ok: false, summary, .. } if summary.contains("unknown tool")
    )));
}

#[tokio::test]
async fn runs_parallel_tool_calls_and_keeps_result_order() {
    let temp = tempfile::tempdir().expect("tempdir");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(temp.path().join(name), name).expect("write");
    }
    let script = r#"{"steps":[
        {"tool_calls":[
            {"name":"read","args":{"path":"a.txt"}},
            {"name":"read","args":{"path":"b.txt"}},
            {"name":"read","args":{"path":"c.txt"}}
        ]},
        {"text":"fini"}
    ]}"#;
    let (mut engine, _) = engine(temp.path(), script, Mode::Yolo);
    let (result, seen) = run(&mut engine, "lis les trois").await;
    result.expect("turn");

    let tool_turn = engine
        .turns()
        .iter()
        .find(|turn| turn.role == Role::Tool)
        .expect("tool turn");
    let contents = tool_turn
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::ToolResult { content, .. } => Some(content.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(contents, vec!["a.txt", "b.txt", "c.txt"]);
    assert_eq!(
        seen.iter()
            .filter(|event| matches!(event, Event::ToolEnd { .. }))
            .count(),
        3
    );
}

#[tokio::test]
async fn fenced_harness_parses_text_calls_and_sends_no_native_tools() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = r#"{"steps":[
        {"text":"```json\n{\"name\":\"write\",\"args\":{\"path\":\"h.txt\",\"content\":\"depuis le texte\"}}\n```"},
        {"text":"fini"}
    ]}"#;
    let (mut engine, provider) = engine_with(temp.path(), script, Mode::Yolo, Harness::fenced());
    let (result, _) = run(&mut engine, "écris h.txt").await;
    result.expect("turn");

    assert_eq!(
        std::fs::read_to_string(temp.path().join("h.txt")).expect("h"),
        "depuis le texte"
    );
    let first = &provider.requests()[0];
    assert!(first.tools.is_empty(), "non-native harness sends no tools");
    let system_text = first
        .system
        .iter()
        .find_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .unwrap_or_default();
    assert!(system_text.contains("nom_outil"));
    assert!(engine.turns().iter().any(|turn| {
        turn.role == Role::User
            && turn
                .blocks
                .iter()
                .any(|block| matches!(block, Block::Text { text } if text.contains("<tool_result")))
    }));
}

#[tokio::test]
async fn keeps_the_reasoning_signature_for_the_next_turn() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = r#"{"steps":[
        {"reasoning":"je réfléchis","signature":"sig-42","text":"fini"}
    ]}"#;
    let (mut engine, _) = engine(temp.path(), script, Mode::Yolo);
    let (result, _) = run(&mut engine, "pense").await;
    result.expect("turn");

    let signature = engine
        .turns()
        .iter()
        .flat_map(|turn| &turn.blocks)
        .find_map(|block| match block {
            Block::Reasoning { signature, .. } => signature.clone(),
            _ => None,
        });
    assert_eq!(signature.as_deref(), Some("sig-42"));
}

#[tokio::test]
async fn compaction_replaces_the_middle_and_keeps_the_last_turns() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("a.txt"), "x").expect("write");
    let script = r#"{"steps":[
        {"text":"","tool_calls":[{"name":"read","args":{"path":"a.txt"}}]},
        {"text":"","tool_calls":[{"name":"read","args":{"path":"a.txt"}}]},
        {"text":"","tool_calls":[{"name":"read","args":{"path":"a.txt"}}]},
        {"text":"","tool_calls":[{"name":"read","args":{"path":"a.txt"}}]},
        {"text":"fini"}
    ]}"#;
    let (mut engine, _) = engine(temp.path(), script, Mode::Yolo);
    engine.compact_at = CompactAt::Tokens(1);
    let (result, seen) = run(&mut engine, "lis plusieurs fois").await;
    result.expect("turn");

    assert!(
        seen.iter()
            .any(|event| matches!(event, Event::Compacted { .. }))
    );
    assert!(engine.turns().iter().any(|turn| turn.blocks.iter().any(
        |block| matches!(block, Block::Text { text } if text.contains("historique compacté"))
    )));
    assert!(engine.turns().len() <= aplix_engine::MAX_STEPS as usize);
}

#[tokio::test]
async fn compact_at_parses_tokens_and_percentages() {
    assert_eq!(CompactAt::parse("85%"), Some(CompactAt::Percent(0.85)));
    assert_eq!(CompactAt::parse("100k"), Some(CompactAt::Tokens(100_000)));
    assert_eq!(CompactAt::parse("40000"), Some(CompactAt::Tokens(40_000)));
    assert_eq!(CompactAt::parse("0%"), None);
    assert_eq!(CompactAt::parse("abc"), None);
    assert_eq!(CompactAt::Tokens(1000).tokens(128_000), 1000);
    assert_eq!(CompactAt::Percent(0.5).tokens(1000), 500);
}
