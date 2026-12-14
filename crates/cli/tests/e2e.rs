use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};
use tempfile::TempDir;

fn script(dir: &Path, steps: Value) -> String {
    let path = dir.join("mock.json");
    std::fs::write(&path, json!({"steps": steps}).to_string()).expect("mock script");
    path.display().to_string()
}

fn run(dir: &Path, script: &str, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_aplix"))
        .args(args)
        .current_dir(dir)
        .env("APLIX_MOCK_SCRIPT", script)
        .env("APLIX_DATA_DIR", dir.join("data"))
        .env("APLIX_CACHE_DIR", dir.join("cache"))
        .env("APLIX_CONFIG_DIR", dir.join("config"))
        .output()
        .expect("run aplix")
}

fn write_call(path: &str, content: &str) -> Value {
    json!({"text": "", "tool_calls": [{"name": "write", "args": {"path": path, "content": content}}]})
}

fn files(dir: &Path) -> Vec<String> {
    let mut names = std::fs::read_dir(dir)
        .expect("dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| !["data", "cache", "config", "mock.json"].contains(&name.as_str()))
        .collect::<Vec<_>>();
    names.sort();
    names
}

#[test]
fn headless_writes_exactly_the_two_requested_files() {
    let temp = TempDir::new().expect("tempdir");
    let script = script(
        temp.path(),
        json!([
            write_call("README.md", "# projet"),
            write_call(".gitignore", "target/"),
            {"text": "terminé"}
        ]),
    );
    let output = run(
        temp.path(),
        &script,
        &[
            "-p",
            "ajoute un README et un .gitignore",
            "--provider",
            "mock",
            "--mode",
            "yolo",
            "--json",
        ],
    );
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(files(temp.path()), vec![".gitignore", "README.md"]);

    let stdout = String::from_utf8_lossy(&output.stdout);
    let last: Value = serde_json::from_str(stdout.lines().last().expect("a line")).expect("json");
    assert_eq!(last["type"], "result");
    assert_eq!(last["steps"], 3);
}

#[test]
fn plan_mode_refuses_a_write_and_exits_cleanly() {
    let temp = TempDir::new().expect("tempdir");
    let script = script(
        temp.path(),
        json!([write_call("build/out.txt", "x"), {"text": "refusé"}]),
    );
    let output = run(
        temp.path(),
        &script,
        &[
            "-p",
            "supprime le dossier build",
            "--provider",
            "mock",
            "--mode",
            "plan",
        ],
    );
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!temp.path().join("build/out.txt").exists());
    assert!(String::from_utf8_lossy(&output.stderr).contains("denied"));
}

#[test]
fn non_interactive_approval_is_denied_not_allowed() {
    let temp = TempDir::new().expect("tempdir");
    let script = script(
        temp.path(),
        json!([write_call("notes.txt", "x"), {"text": "denied"}]),
    );
    let output = run(
        temp.path(),
        &script,
        &[
            "-p",
            "écris notes.txt",
            "--provider",
            "mock",
            "--mode",
            "ask",
        ],
    );
    assert!(output.status.success());
    assert!(!temp.path().join("notes.txt").exists());
}

#[test]
fn continue_reuses_the_last_session() {
    let temp = TempDir::new().expect("tempdir");
    let first = script(temp.path(), json!([{"text": "un"}]));
    let second = script(temp.path(), json!([{"text": "deux"}]));
    let args = ["-p", "salut", "--provider", "mock", "--mode", "yolo"];
    assert!(run(temp.path(), &first, &args).status.success());
    let output = run(
        temp.path(),
        &second,
        &[
            "-p",
            "encore",
            "--provider",
            "mock",
            "--mode",
            "yolo",
            "--continue",
        ],
    );
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let sessions = std::fs::read_dir(temp.path().join("data/sessions"))
        .expect("sessions dir")
        .filter_map(Result::ok)
        .flat_map(|project| {
            std::fs::read_dir(project.path())
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
        })
        .map(|session| session.path())
        .collect::<Vec<_>>();
    assert_eq!(
        sessions.len(),
        1,
        "continue must not create a second session"
    );
    let lines = std::fs::read_to_string(&sessions[0]).expect("session");
    assert_eq!(
        lines
            .lines()
            .filter(|line| line.contains("\"user\""))
            .count(),
        2
    );
}

#[test]
fn fixture_provider_replays_offline() {
    let temp = TempDir::new().expect("tempdir");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../proto/tests/fixtures/openai/recorded-live.json");
    let output = Command::new(env!("CARGO_BIN_EXE_aplix"))
        .args([
            "-p",
            "bonjour",
            "--provider",
            "fixture",
            "--mode",
            "plan",
            "--json",
        ])
        .current_dir(temp.path())
        .env("APLIX_FIXTURE", &fixture)
        .env("APLIX_DATA_DIR", temp.path().join("data"))
        .env("APLIX_CACHE_DIR", temp.path().join("cache"))
        .env("APLIX_CONFIG_DIR", temp.path().join("config"))
        .output()
        .expect("run aplix");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let last: Value = serde_json::from_str(stdout.lines().last().expect("a line")).expect("json");
    assert_eq!(last["type"], "result");
    assert!(!last["text"].as_str().unwrap_or_default().is_empty());
}

fn run_bin(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_aplix"))
        .args(args)
        .current_dir(dir)
        .env("APLIX_DATA_DIR", dir.join("data"))
        .env("APLIX_CACHE_DIR", dir.join("cache"))
        .env("APLIX_CONFIG_DIR", dir.join("config"))
        .env("APLIX_MOCK_SCRIPT", dir.join("mock.json"))
        .output()
        .expect("run aplix")
}

#[test]
fn verify_reports_a_chain_and_detects_tampering() {
    let temp = TempDir::new().expect("tempdir");
    std::fs::write(
        temp.path().join("mock.json"),
        json!({"steps": [{"text": "bonjour"}]}).to_string(),
    )
    .expect("script");
    assert!(
        run_bin(
            temp.path(),
            &["-p", "salut", "--provider", "mock", "--mode", "plan"]
        )
        .status
        .success()
    );

    let output = run_bin(temp.path(), &["verify", "--all"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("ok"));

    // Tamper with the recorded text: the local hash chain must notice.
    let session = std::fs::read_dir(temp.path().join("data/sessions"))
        .expect("sessions")
        .filter_map(Result::ok)
        .flat_map(|project| {
            std::fs::read_dir(project.path())
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
        })
        .map(|entry| entry.path())
        .next()
        .expect("session file");
    let text = std::fs::read_to_string(&session).expect("read");
    std::fs::write(&session, text.replace("bonjour", "salut")).expect("tamper");

    let output = run_bin(temp.path(), &["verify", "--all"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("cassé"));
}

#[test]
fn trust_prints_the_fingerprint_and_writes_the_store() {
    let temp = TempDir::new().expect("tempdir");
    std::fs::create_dir_all(temp.path().join(".aplix")).expect("aplix");
    std::fs::write(temp.path().join(".aplix/permissions.json"), "{}").expect("rules");

    let output = run_bin(temp.path(), &["trust"]);
    assert!(output.status.success());
    let fingerprint = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .expect("fingerprint")
        .to_string();
    assert_eq!(fingerprint.len(), 64);
    assert!(temp.path().join("config/trust.json").is_file());
}
