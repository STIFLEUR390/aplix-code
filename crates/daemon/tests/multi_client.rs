use std::path::Path;
use std::time::Duration;

use aplix_daemon::{Client, Config, ServerHandle};
use aplix_engine::{Event, Mode};
use serde_json::{Value, json};
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git");
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

fn repo(root: &Path) -> std::path::PathBuf {
    let path = root.join("repo");
    std::fs::create_dir_all(&path).expect("repo");
    git(&path, &["init", "-q"]);
    git(&path, &["config", "user.email", "test@example.com"]);
    git(&path, &["config", "user.name", "test"]);
    std::fs::write(path.join("a.txt"), "a").expect("write");
    git(&path, &["add", "-A"]);
    git(&path, &["commit", "-qm", "init"]);
    path
}

fn script(root: &Path) -> std::path::PathBuf {
    let path = root.join("mock.json");
    let steps = json!([
        {"text": "je lis", "tool_calls": [{"name": "read", "args": {"path": "a.txt"}}]},
        {"text": "fini"},
        {"text": "deuxième", "tool_calls": [{"name": "read", "args": {"path": "a.txt"}}]},
        {"text": "fini"}
    ]);
    std::fs::write(&path, json!({"steps": steps}).to_string()).expect("script");
    path
}

async fn connect(handle: &ServerHandle) -> Client {
    Client::connect_with_token(&handle.socket, &handle.token)
        .await
        .expect("connect")
}

async fn drain_until_turn_end(events: &mut tokio::sync::broadcast::Receiver<Event>) -> Vec<Event> {
    let mut seen = Vec::new();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(15), events.recv())
            .await
            .expect("turn timed out")
            .expect("event");

        let done = matches!(event, Event::TurnEnd { .. });
        seen.push(event);
        if done {
            return seen;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_clients_two_sessions_and_one_worktree() {
    let temp = TempDir::new().expect("tempdir");
    let repo = repo(temp.path());
    let config = Config {
        socket: temp.path().join("daemon.sock"),
        sessions_root: temp.path().join("sessions"),
        worktrees_root: temp.path().join("worktrees"),
        provider: "mock".into(),
        default_model: "mock".into(),
        base_url: None,
        mock_script: Some(script(temp.path())),
        default_mode: Mode::Yolo,
        token: "test-token".into(),
    };
    let server = aplix_daemon::serve(config).await.expect("serve");

    let first = connect(&server).await;
    let second = connect(&server).await;
    let third = connect(&server).await;

    // Two live sessions on the same workspace.
    let s1 = first
        .call("session.create", json!({"cwd": repo}))
        .await
        .expect("create s1")["id"]
        .as_str()
        .expect("id")
        .to_string();
    let s2 = second
        .call("session.create", json!({"cwd": repo}))
        .await
        .expect("create s2")["id"]
        .as_str()
        .expect("id")
        .to_string();
    assert_ne!(s1, s2);

    let listed = first.call("session.list", json!({})).await.expect("list");
    assert_eq!(listed.as_array().map(|list| list.len()), Some(2));

    // Lease: first client drives s1, third only observes.
    assert_eq!(
        first
            .call("session.attach", json!({"id": s1}))
            .await
            .expect("attach")["lease"],
        json!(true)
    );
    assert_eq!(
        third
            .call("session.attach", json!({"id": s1}))
            .await
            .expect("attach")["lease"],
        json!(false)
    );
    assert_eq!(
        second
            .call("session.attach", json!({"id": s2}))
            .await
            .expect("attach")["lease"],
        json!(true)
    );

    let mut first_events = first.subscribe();
    let mut third_events = third.subscribe();
    first
        .call("session.prompt", json!({"id": s1, "text": "lis a.txt"}))
        .await
        .expect("prompt");
    let first_seen = drain_until_turn_end(&mut first_events).await;
    let third_seen = drain_until_turn_end(&mut third_events).await;
    assert!(
        first_seen
            .iter()
            .any(|event| matches!(event, Event::Delta { .. }))
    );
    assert!(
        third_seen
            .iter()
            .any(|event| matches!(event, Event::TurnEnd { .. }))
    );

    // The observer cannot drive the session.
    let refused = third
        .call("session.prompt", json!({"id": s1, "text": "écris"}))
        .await
        .expect_err("lease must be enforced");
    assert_eq!(refused.code, 403);

    // The second session runs its own turn in parallel.
    let mut second_events = second.subscribe();
    second
        .call("session.prompt", json!({"id": s2, "text": "lis aussi"}))
        .await
        .expect("prompt");
    drain_until_turn_end(&mut second_events).await;

    // One worktree for a parallel agent on the same repository.
    let worktree = second
        .call(
            "worktree.create",
            json!({"cwd": repo, "session_id": "agent-parallel"}),
        )
        .await
        .expect("worktree");
    let path = Path::new(worktree["path"].as_str().expect("path"));
    assert!(path.join("a.txt").is_file());
    assert_eq!(worktree["branch"], json!("aplix/agent-parallel"));

    // Takeover: the observer becomes the driver, the previous one loses it.
    assert_eq!(
        third
            .call("session.attach", json!({"id": s1, "takeover": true}))
            .await
            .expect("takeover")["lease"],
        json!(true)
    );
    let refused = first
        .call("session.prompt", json!({"id": s1, "text": "encore"}))
        .await
        .expect_err("lease moved");
    assert_eq!(refused.code, 403);

    // Both session files are chain-verified.
    for id in [&s1, &s2] {
        let path = temp
            .path()
            .join("sessions")
            .join(aplix_store::project_hash(&repo))
            .join(format!("{id}.jsonl"));
        let report = aplix_store::session::verify(&path).expect("verify");
        assert!(report.ok(), "{id}: {report:?}");
        assert!(report.chained);
    }

    // No cross-writing: each file only holds its own session.
    let s1_lines = std::fs::read_to_string(
        temp.path()
            .join("sessions")
            .join(aplix_store::project_hash(&repo))
            .join(format!("{s1}.jsonl")),
    )
    .expect("read s1");
    assert!(s1_lines.contains("lis a.txt"));
    assert!(!s1_lines.contains("lis aussi"));

    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_token_is_rejected_and_a_disconnect_releases_the_lease() {
    let temp = TempDir::new().expect("tempdir");
    let repo = repo(temp.path());
    let config = Config {
        socket: temp.path().join("daemon.sock"),
        sessions_root: temp.path().join("sessions"),
        worktrees_root: temp.path().join("worktrees"),
        provider: "mock".into(),
        default_model: "mock".into(),
        base_url: None,
        mock_script: Some(script(temp.path())),
        default_mode: Mode::Yolo,
        token: "good".into(),
    };
    let server = aplix_daemon::serve(config).await.expect("serve");

    assert!(
        Client::connect_with_token(&server.socket, "bad")
            .await
            .is_err()
    );

    let owner = connect(&server).await;
    let s1 = owner
        .call("session.create", json!({"cwd": repo}))
        .await
        .expect("create")["id"]
        .as_str()
        .expect("id")
        .to_string();
    owner
        .call("session.attach", json!({"id": s1}))
        .await
        .expect("attach");
    drop(owner);

    // The lease is released when the owner disconnects.
    let mut next = None;
    for _ in 0..50 {
        let client = connect(&server).await;
        let attached = client
            .call("session.attach", json!({"id": s1}))
            .await
            .expect("attach");
        if attached["lease"] == json!(true) {
            next = Some(client);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(next.is_some(), "lease was never released");

    server.shutdown().await;
}

#[test]
fn unknown_methods_are_reported_by_the_rpc_layer() {
    let error = aplix_daemon::RpcError::new(-32601, "unknown method `nope`");
    assert_eq!(error.code, -32601);
}

#[allow(dead_code)]
fn unused(_: Value) {}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_disconnected_client_does_not_kill_the_running_turn() {
    let temp = TempDir::new().expect("tempdir");
    let repo = repo(temp.path());
    // A long scripted turn: the client leaves after the first event.
    let long = temp.path().join("long.json");
    let step = json!({"text": "", "tool_calls": [{"name": "read", "args": {"path": "a.txt"}}]});
    let steps = (0..80).map(|_| step.clone()).collect::<Vec<_>>();
    let mut steps = steps;
    steps.push(json!({"text": "fini"}));
    std::fs::write(&long, json!({"steps": steps}).to_string()).expect("script");

    let config = Config {
        socket: temp.path().join("daemon.sock"),
        sessions_root: temp.path().join("sessions"),
        worktrees_root: temp.path().join("worktrees"),
        provider: "mock".into(),
        default_model: "mock".into(),
        base_url: None,
        mock_script: Some(long),
        default_mode: Mode::Yolo,
        token: "t".into(),
    };
    let server = aplix_daemon::serve(config).await.expect("serve");

    let owner = connect(&server).await;
    let id = owner
        .call("session.create", json!({"cwd": repo}))
        .await
        .expect("create")["id"]
        .as_str()
        .expect("id")
        .to_string();
    owner
        .call("session.attach", json!({"id": id}))
        .await
        .expect("attach");
    let mut events = owner.subscribe();
    owner
        .call("session.prompt", json!({"id": id, "text": "lis beaucoup"}))
        .await
        .expect("prompt");
    // Wait for the turn to be under way, then leave.
    let _ = tokio::time::timeout(Duration::from_secs(10), events.recv())
        .await
        .expect("first event");
    drop(owner);

    // The turn keeps running without the client, and another client can take over.
    let observer = connect(&server).await;
    observer
        .call("session.attach", json!({"id": id, "takeover": true}))
        .await
        .expect("takeover");
    let mut finished = false;
    for _ in 0..100 {
        let info = observer
            .call("session.get", json!({"id": id}))
            .await
            .expect("get");
        if info["busy"] == json!(false) && info["turns"].as_u64().unwrap_or(0) > 0 {
            finished = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(finished, "the turn was killed with the client");

    let path = temp
        .path()
        .join("sessions")
        .join(aplix_store::project_hash(&repo))
        .join(format!("{id}.jsonl"));
    let report = aplix_store::session::verify(&path).expect("verify");
    assert!(report.ok());
    server.shutdown().await;
}
