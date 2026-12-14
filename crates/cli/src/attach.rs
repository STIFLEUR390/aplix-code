use std::io::Write;

use anyhow::Context;
use aplix_daemon::Client;
use aplix_engine::{Decision, Event};
use serde_json::json;

/// Attach to a live daemon session. The lease decides who may drive it; the
/// other clients only observe.
pub async fn run(session: Option<String>) -> anyhow::Result<u8> {
    let socket = aplix_store::data_dir().join("daemon.sock");
    let client = Client::connect(&socket).await.with_context(|| {
        format!(
            "cannot connect to {} (start `aplix serve`)",
            socket.display()
        )
    })?;

    let sessions = client
        .call("session.list", json!({}))
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?;
    let list = sessions.as_array().cloned().unwrap_or_default();
    let id = match session {
        Some(id) => id,
        None => match list.last().and_then(|entry| entry["id"].as_str()) {
            Some(id) => id.to_string(),
            None => {
                // No live session: create one for the current directory.
                let cwd = std::env::current_dir().context("cannot read the current directory")?;
                let created = client
                    .call("session.create", json!({"cwd": cwd}))
                    .await
                    .map_err(|error| anyhow::anyhow!(error.message))?;
                created["id"]
                    .as_str()
                    .context("the daemon did not return a session id")?
                    .to_string()
            }
        },
    };

    let attached = client
        .call("session.attach", json!({"id": id}))
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?;
    let leased = attached["lease"].as_bool().unwrap_or(false);
    if leased {
        eprintln!("[attaché à {id} · pilotage]");
    } else {
        eprintln!("[attaché à {id} · lecture seule : un autre client pilote]");
    }
    let mut events = client.subscribe();

    loop {
        print!("> ");
        std::io::stdout().flush()?;
        let Some(line) = read_line().await else {
            break;
        };
        let line = line.trim().to_string();
        if line.is_empty() {
            continue;
        }
        if line == "/exit" || line == "/quit" {
            break;
        }
        if !leased {
            eprintln!("session en lecture seule");
            continue;
        }
        client
            .call("session.prompt", json!({"id": id, "text": line}))
            .await
            .map_err(|error| anyhow::anyhow!(error.message))?;

        loop {
            tokio::select! {
                event = events.recv() => {
                    let Ok(event) = event else { break };
                    match event {
                        Event::Delta { text } => {
                            print!("{text}");
                            std::io::stdout().flush()?;
                        }
                        Event::Reasoning { .. } => {}
                        Event::ToolStart { name, args_view, .. } => {
                            eprintln!("\n● {name} {args_view}");
                        }
                        Event::ToolEnd { name, ok, summary, .. } => {
                            eprintln!("{} {name}: {summary}", if ok { "✓" } else { "✗" });
                        }
                        Event::ApprovalRequest { approval_id, preview, .. } => {
                            eprintln!("\n--- permission ---\n{preview}");
                            eprint!("[y] oui · [n] non : ");
                            std::io::stderr().flush()?;
                            let answer = read_line().await.unwrap_or_default();
                            let decision = if matches!(answer.trim(), "y" | "yes" | "o" | "oui" | "a") {
                                "allow"
                            } else {
                                "deny"
                            };
                            client
                                .call(
                                    "approval.respond",
                                    json!({"id": id, "approval_id": approval_id, "decision": decision}),
                                )
                                .await
                                .map_err(|error| anyhow::anyhow!(error.message))?;
                        }
                        Event::Compacted { removed_turns } => {
                            eprintln!("\n[historique compacté : {removed_turns} tours]");
                        }
                        Event::TurnEnd { usage, steps, .. } => {
                            println!("\n[{} étapes · {} in / {} out]", steps, usage.input, usage.output);
                            break;
                        }
                        Event::Error { message, .. } => eprintln!("\nerreur: {message}"),
                    }
                }
                _ = tokio::signal::ctrl_c() => {
                    let _ = client.call("session.cancel", json!({"id": id})).await;
                }
            }
        }
    }
    let _ = client;
    Ok(0)
}

async fn read_line() -> Option<String> {
    tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).ok().map(|_| line)
    })
    .await
    .ok()
    .flatten()
}

#[allow(dead_code)]
fn decision_of(answer: &str) -> Decision {
    if matches!(answer.trim(), "y" | "yes" | "o" | "oui" | "a") {
        Decision::Allow
    } else {
        Decision::Deny("refused".into())
    }
}
