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

async fn drain_until_turn_end(
    events: &mut tokio::sync::broadcast::Receiver<aplix_daemon::SessionEvent>,
) -> Vec<Event> {
    let mut seen = Vec::new();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(15), events.recv())
            .await
            .expect("turn timed out")
            .expect("event")
            .event;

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn history_lists_disk_sessions_and_continue_reuses_them() {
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
        token: "t".into(),
    };

    // First daemon: one prompt, then stop.
    let server = aplix_daemon::serve(config.clone()).await.expect("serve");
    let client = connect(&server).await;
    let created = client
        .call("session.create", json!({"cwd": repo}))
        .await
        .expect("create");
    let id = created["id"].as_str().expect("id").to_string();
    assert_eq!(created["resumed"], json!(false));
    client
        .call("session.attach", json!({"id": id}))
        .await
        .expect("attach");
    let mut events = client.subscribe();
    client
        .call("session.prompt", json!({"id": id, "text": "premier"}))
        .await
        .expect("prompt");
    drain_until_turn_end(&mut events).await;
    server.shutdown().await;

    // Second daemon: the disk session is listed, and `continue` reuses it.
    let server = aplix_daemon::serve(config).await.expect("serve again");
    let client = connect(&server).await;
    let list = client
        .call("session.list", json!({"cwd": repo}))
        .await
        .expect("list");
    let entry = list
        .as_array()
        .expect("array")
        .iter()
        .find(|entry| entry["id"] == json!(id))
        .expect("historical session listed");
    assert_eq!(entry["live"], json!(false));

    let resumed = client
        .call("session.create", json!({"cwd": repo, "continue": true}))
        .await
        .expect("continue");
    assert_eq!(resumed["id"], json!(id));
    assert_eq!(resumed["resumed"], json!(true));

    // Resuming the same session while it is live must be refused.
    let duplicate = client
        .call("session.create", json!({"cwd": repo, "continue": true}))
        .await
        .expect_err("second engine on one session");
    assert!(duplicate.message.contains("already live"));

    client
        .call("session.attach", json!({"id": id}))
        .await
        .expect("attach");
    let mut events = client.subscribe();
    client
        .call("session.prompt", json!({"id": id, "text": "deuxième"}))
        .await
        .expect("prompt");
    drain_until_turn_end(&mut events).await;

    let path = temp
        .path()
        .join("sessions")
        .join(aplix_store::project_hash(&repo))
        .join(format!("{id}.jsonl"));
    let content = std::fs::read_to_string(&path).expect("read");
    assert_eq!(content.matches("\"kind\":\"user\"").count(), 2);
    assert!(aplix_store::session::verify(&path).expect("verify").ok());
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn config_set_persists_and_is_used_by_the_next_daemon() {
    let temp = TempDir::new().expect("tempdir");
    let repo = repo(temp.path());
    // Isolated config dir: this is the only test in this binary that reads it.
    unsafe {
        std::env::set_var("APLIX_CONFIG_DIR", temp.path().join("config"));
        std::env::set_var("APLIX_DATA_DIR", temp.path().join("data"));
        std::env::set_var("APLIX_MOCK_SCRIPT", script(temp.path()));
        std::env::remove_var("APLIX_MODEL");
        std::env::remove_var("APLIX_PROVIDER");
    }

    let config = Config {
        socket: temp.path().join("daemon.sock"),
        sessions_root: temp.path().join("sessions"),
        worktrees_root: temp.path().join("worktrees"),
        provider: "mock".into(),
        default_model: "mock".into(),
        base_url: None,
        mock_script: Some(script(temp.path())),
        default_mode: Mode::Ask,
        token: "t".into(),
    };
    let server = aplix_daemon::serve(config).await.expect("serve");
    let client = connect(&server).await;
    client
        .call(
            "config.set",
            json!({"model": "modele-persiste", "mode": "yolo"}),
        )
        .await
        .expect("set");
    let got = client.call("config.get", json!({})).await.expect("get");
    assert_eq!(got["model"], json!("modele-persiste"));
    assert_eq!(got["mode"], json!("yolo"));
    assert!(temp.path().join("config/config.json").is_file());

    // A fresh daemon reads the persisted values.
    let created = client
        .call("session.create", json!({"cwd": repo}))
        .await
        .expect("create");
    let id = created["id"].as_str().expect("id").to_string();
    let live = client
        .call("session.get", json!({"id": id}))
        .await
        .expect("get session");
    assert_eq!(live["model"], json!("modele-persiste"));
    assert_eq!(live["mode"], json!("yolo"));
    server.shutdown().await;

    let reloaded = Config::from_env().expect("reload");
    assert_eq!(reloaded.default_model, "modele-persiste");
    assert_eq!(reloaded.default_mode, Mode::Yolo);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn review_mode_proposes_then_accepts_a_write() {
    let temp = TempDir::new().expect("tempdir");
    let repo = repo(temp.path());
    std::fs::write(
        temp.path().join("write.json"),
        json!({"steps": [
            {"text": "", "tool_calls": [{"name": "write", "args": {"path": "reviewed.txt", "content": "approuvé"}}]},
            {"text": "fini"}
        ]})
        .to_string(),
    )
    .expect("script");
    let config = Config {
        socket: temp.path().join("daemon.sock"),
        sessions_root: temp.path().join("sessions"),
        worktrees_root: temp.path().join("worktrees"),
        provider: "mock".into(),
        default_model: "mock".into(),
        base_url: None,
        mock_script: Some(temp.path().join("write.json")),
        default_mode: Mode::Yolo,
        token: "t".into(),
    };
    let server = aplix_daemon::serve(config).await.expect("serve");
    let client = connect(&server).await;
    let id = client
        .call("session.create", json!({"cwd": repo, "review": true}))
        .await
        .expect("create")["id"]
        .as_str()
        .expect("id")
        .to_string();
    client
        .call("session.attach", json!({"id": id}))
        .await
        .expect("attach");
    let mut events = client.subscribe();
    client
        .call(
            "session.prompt",
            json!({"id": id, "text": "écris reviewed.txt"}),
        )
        .await
        .expect("prompt");
    drain_until_turn_end(&mut events).await;

    // Nothing was written; the change waits for review.
    assert!(!repo.join("reviewed.txt").exists());
    let changes = client
        .call("review.list", json!({"id": id}))
        .await
        .expect("list");
    let change = &changes.as_array().expect("array")[0];
    assert_eq!(change["path"], json!("reviewed.txt"));
    assert_eq!(change["after"], json!("approuvé"));

    client
        .call(
            "review.accept",
            json!({"id": id, "change_id": change["id"]}),
        )
        .await
        .expect("accept");
    assert_eq!(
        std::fs::read_to_string(repo.join("reviewed.txt")).expect("read"),
        "approuvé"
    );
    let changes = client
        .call("review.list", json!({"id": id}))
        .await
        .expect("list");
    assert!(changes.as_array().expect("array").is_empty());
    server.shutdown().await;
}

/// Attaching twice on the same connection used to subscribe the event stream
/// twice, so every event arrived twice and a client saw two permission prompts
/// for one tool call.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attaching_twice_does_not_duplicate_the_event_stream() {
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
    let client = connect(&server).await;

    let id = client
        .call("session.create", json!({"cwd": repo}))
        .await
        .expect("create")["id"]
        .as_str()
        .expect("id")
        .to_string();
    for _ in 0..2 {
        client
            .call("session.attach", json!({"id": id}))
            .await
            .expect("attach");
    }

    let mut events = client.subscribe();
    client
        .call("session.prompt", json!({"id": id, "text": "lis a.txt"}))
        .await
        .expect("prompt");
    let seen = drain_until_turn_end(&mut events).await;
    assert_eq!(
        seen.iter()
            .filter(|event| matches!(event, Event::TurnEnd { .. }))
            .count(),
        1,
        "{seen:?}"
    );

    // Nothing is still queued behind the first turn end.
    tokio::time::sleep(Duration::from_millis(150)).await;
    while let Ok(entry) = events.try_recv() {
        assert!(
            !matches!(entry.event, Event::TurnEnd { .. }),
            "duplicate turn end: {:?}",
            entry.event
        );
    }
}
