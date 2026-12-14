use std::io::{IsTerminal, Write};

use aplix_daemon::Client;
use aplix_engine::Event;
use serde_json::json;

/// `-p`: drives a daemon session, renders events, returns a machine exit code.
/// Approvals read stdin when it is a terminal; otherwise they are denied.
pub async fn run(client: &Client, json: bool, session: &str, prompt: &str) -> anyhow::Result<u8> {
    let mut events = client.subscribe();
    client
        .call("session.prompt", json!({"id": session, "text": prompt}))
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?;

    let mut stdout = std::io::stdout();
    // Only the last assistant segment is the answer (text before a tool call is
    // intermediate reasoning shown to the user, not the final result).
    let mut final_text = String::new();

    let (usage, steps) = loop {
        let event = tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                let _ = client.call("session.cancel", json!({"id": session})).await;
                continue;
            }
            event = events.recv() => match event {
                Ok(entry) if entry.session == session => entry.event,
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return Ok(1),
            },
        };

        if json {
            println!("{}", serde_json::to_string(&event)?);
        } else {
            render(&event, &mut stdout)?;
        }

        match event {
            Event::Delta { text } => final_text.push_str(&text),
            Event::ToolStart { .. } => final_text.clear(),
            Event::ApprovalRequest {
                approval_id,
                preview,
                ..
            } => {
                let allowed = if json {
                    false
                } else {
                    ask_terminal(&preview).await
                };
                client
                    .call(
                        "approval.respond",
                        json!({
                            "id": session,
                            "approval_id": approval_id,
                            "decision": if allowed { "allow" } else { "deny" },
                        }),
                    )
                    .await
                    .map_err(|error| anyhow::anyhow!(error.message))?;
                if !json {
                    eprintln!("{}", if allowed { "autorisé" } else { "refusé" });
                }
            }
            Event::TurnEnd {
                usage: turn_usage,
                steps: turn_steps,
                ..
            } => break (turn_usage, turn_steps),
            Event::Error { code, message } => {
                eprintln!("aplix: {message}");
                return Ok(if code == "cancelled" { 130 } else { 1 });
            }
            Event::Compacted { removed_turns } if !json => {
                eprintln!("[historique compacté : {removed_turns} tours]");
            }
            _ => {}
        }
    };

    if json {
        println!(
            "{}",
            json!({
                "type": "result",
                "text": final_text,
                "steps": steps,
                "usage": usage,
            })
        );
    } else {
        stdout.write_all(b"\n")?;
        stdout.flush()?;
        eprintln!(
            "[{} étapes · {} tokens in / {} out]",
            steps, usage.input, usage.output
        );
    }
    Ok(0)
}

fn render(event: &Event, stdout: &mut std::io::Stdout) -> std::io::Result<()> {
    match event {
        Event::Delta { text } => {
            stdout.write_all(text.as_bytes())?;
            stdout.flush()?;
        }
        Event::ToolStart {
            name, args_view, ..
        } => eprintln!("● {name} {args_view}"),
        Event::ToolEnd {
            name,
            ok,
            reduced,
            full_path,
            summary,
            ..
        } => {
            let mark = if *ok { "✓" } else { "✗" };
            let suffix = if *reduced {
                format!(
                    " (réduit{})",
                    full_path
                        .as_ref()
                        .map(|path| format!(", complet: {path}"))
                        .unwrap_or_default()
                )
            } else {
                String::new()
            };
            eprintln!("{mark} {name}{suffix}: {summary}");
        }
        Event::TurnEnd { usage, .. } => {
            if usage.input > 0 {
                eprintln!("[{} tokens in / {} out]", usage.input, usage.output);
            }
        }
        Event::Compacted { removed_turns } => {
            eprintln!("[historique compacté : {removed_turns} tours]")
        }
        Event::Error { message, .. } => eprintln!("erreur: {message}"),
        _ => {}
    }
    Ok(())
}

async fn ask_terminal(preview: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprintln!("\n--- permission ---\n{preview}\n");
    eprint!("autoriser ? [y] oui · [n] non · [a] toujours : ");
    let _ = std::io::stderr().flush();
    tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin()
            .read_line(&mut line)
            .map(|_| matches!(line.trim(), "y" | "yes" | "o" | "oui" | "a"))
    })
    .await
    .unwrap_or(Ok(false))
    .unwrap_or(false)
}
