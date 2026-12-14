use std::io::Write;

use anyhow::Context;
use aplix_daemon::Client;
use aplix_engine::Event;
use serde_json::json;

/// `aplix attach`: connect, pick a session (or create one), then drive it.
pub async fn run(session: Option<String>) -> anyhow::Result<u8> {
    let socket = aplix_store::data_dir().join("daemon.sock");
    let client = Client::connect(&socket).await.with_context(|| {
        format!(
            "cannot connect to {} (start `aplix serve`)",
            socket.display()
        )
    })?;
    let id = resolve_session(&client, session).await?;
    run_with(client, id).await
}

async fn resolve_session(client: &Client, session: Option<String>) -> anyhow::Result<String> {
    if let Some(id) = session {
        return Ok(id);
    }
    let cwd = std::env::current_dir().context("cannot read the current directory")?;
    let list = client
        .call("session.list", json!({"cwd": cwd}))
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?;
    if let Some(id) = list
        .as_array()
        .and_then(|list| list.last())
        .and_then(|entry| entry["id"].as_str())
    {
        return Ok(id.to_string());
    }
    let created = client
        .call("session.create", json!({"cwd": cwd}))
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?;
    Ok(created["id"]
        .as_str()
        .context("the daemon did not return a session id")?
        .to_string())
}

/// Drive an already selected session: prompts, events, approvals.
pub async fn run_with(client: Client, id: String) -> anyhow::Result<u8> {
    let attached = client
        .call("session.attach", json!({"id": id}))
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?;
    let leased = attached["lease"].as_bool().unwrap_or(false);
    // A real terminal gets the panes; pipes and CI keep the plain REPL.
    if crate::tui::supported() {
        return crate::tui::run(client, id, leased).await;
    }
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
                    let Ok(entry) = event else { break };
                    if entry.session != id { continue; }
                    match entry.event {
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
                            let allowed = matches!(answer.trim(), "y" | "yes" | "o" | "oui" | "a");
                            client
                                .call(
                                    "approval.respond",
                                    json!({
                                        "id": id,
                                        "approval_id": approval_id,
                                        "decision": if allowed { "allow" } else { "deny" },
                                    }),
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
                        Event::Error { message, .. } => {
                            eprintln!("\nerreur: {message}");
                            break;
                        }
                    }
                }
                _ = tokio::signal::ctrl_c() => {
                    let _ = client.call("session.cancel", json!({"id": id})).await;
                }
            }
        }
    }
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
