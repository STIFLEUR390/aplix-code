use std::path::Path;
use std::sync::Arc;

use aplix_engine::{Decision, Engine, EngineError, Event, MAX_STEPS, Mode, Policy};
use aplix_proto::{MockProvider, ModelRef};
use aplix_store::SessionStore;
use aplix_tools::Registry;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn engine(temp: &Path, script: &str, mode: Mode) -> Engine {
    let provider = Arc::new(MockProvider::from_json(script).expect("script"));
    let session = SessionStore::create_in(&temp.join("sessions"), temp).expect("session");
    let mut engine = Engine::new(
        provider,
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
    engine
}

fn write_step(path: &str, content: &str) -> String {
    format!(
        r#"{{"text":"écris {path}","tool_calls":[{{"name":"write","args":{{"path":"{path}","content":"{content}"}}}}]}}"#
    )
}

/// The channel must be drained while the turn runs: `emit` awaits.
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

#[tokio::test]
async fn writes_exactly_the_requested_files_and_replays_history() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = format!(
        r#"{{"steps":[{},{} ,{{"text":"fini"}}]}}"#,
        write_step("README.md", "# projet"),
        write_step(".gitignore", "target/")
    );
    let mut engine = engine(temp.path(), &script, Mode::Yolo);
    let (events_tx, events_rx) = mpsc::channel(128);
    let consumer = drain(events_rx);
    let (_decisions_tx, mut decisions) = mpsc::channel(4);

    let outcome = engine
        .run_turn(
            "ajoute un README et un .gitignore",
            &events_tx,
            &mut decisions,
            &CancellationToken::new(),
        )
        .await
        .expect("turn");
    drop(events_tx);
    let seen = consumer.await.expect("consumer");

    assert_eq!(outcome.steps, 3);
    assert_eq!(
        std::fs::read_to_string(temp.path().join("README.md")).expect("readme"),
        "# projet"
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join(".gitignore")).expect("gitignore"),
        "target/"
    );
    // Only the two asked files exist (plus the session/out directories).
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

    // Replayed history carries the tool calls, which is what --continue needs.
    let turns = engine.turns();
    assert!(turns.iter().any(|turn| turn.blocks.iter().any(
        |block| matches!(block, aplix_proto::Block::ToolCall { name, .. } if name == "write")
    )));
    assert!(
        turns
            .iter()
            .any(|turn| matches!(turn.role, aplix_proto::Role::Tool))
    );
}

#[tokio::test]
async fn plan_mode_refuses_to_write_without_asking() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = format!(
        r#"{{"steps":[{},{{"text":"je ne peux pas écrire"}}]}}"#,
        write_step("build/out.txt", "x")
    );
    let mut engine = engine(temp.path(), &script, Mode::Plan);
    let (events_tx, events_rx) = mpsc::channel(128);
    let consumer = drain(events_rx);
    let (_decisions_tx, mut decisions) = mpsc::channel(4);

    engine
        .run_turn(
            "supprime le dossier build",
            &events_tx,
            &mut decisions,
            &CancellationToken::new(),
        )
        .await
        .expect("turn");
    drop(events_tx);
    let seen = consumer.await.expect("consumer");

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
    let mut engine = engine(temp.path(), &script, Mode::Ask);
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
async fn cancelled_turn_returns_cancelled() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut engine = engine(temp.path(), r#"{"steps":[{"text":"jamais"}]}"#, Mode::Yolo);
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
    let mut engine = engine(temp.path(), &script, Mode::Yolo);
    let (events_tx, events_rx) = mpsc::channel(64);
    let consumer = drain(events_rx);
    let (_decisions_tx, mut decisions) = mpsc::channel(4);

    let error = engine
        .run_turn(
            "boucle",
            &events_tx,
            &mut decisions,
            &CancellationToken::new(),
        )
        .await
        .expect_err("step limit");
    drop(events_tx);
    let _ = consumer.await;
    assert!(matches!(error, EngineError::StepLimit));
}

#[tokio::test]
async fn unknown_tool_becomes_an_error_result_not_a_crash() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = r#"{"steps":[
        {"tool_calls":[{"name":"nope","args":{}}]},
        {"text":"je continue"}
    ]}"#;
    let mut engine = engine(temp.path(), script, Mode::Yolo);
    let (events_tx, events_rx) = mpsc::channel(64);
    let consumer = drain(events_rx);
    let (_decisions_tx, mut decisions) = mpsc::channel(4);

    engine
        .run_turn(
            "teste un outil inconnu",
            &events_tx,
            &mut decisions,
            &CancellationToken::new(),
        )
        .await
        .expect("turn");
    drop(events_tx);
    let seen = consumer.await.expect("consumer");
    let _ = json!({});

    assert!(seen.iter().any(|event| matches!(
        event,
        Event::ToolEnd { ok: false, summary, .. } if summary.contains("unknown tool")
    )));
}
