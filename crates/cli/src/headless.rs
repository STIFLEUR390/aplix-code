use std::io::{IsTerminal, Write};

use aplix_engine::{Decision, Engine, EngineError, Event};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// `-p`: no TUI, machine-readable exit code. Approvals read stdin when it is a
/// terminal; otherwise they are denied, never silently allowed.
pub async fn run(engine: &mut Engine, json: bool, prompt: &str) -> anyhow::Result<u8> {
    let (events_tx, mut events_rx) = mpsc::channel(128);
    let (decisions_tx, mut decisions_rx) = mpsc::channel(4);
    let cancel = CancellationToken::new();
    let signal_token = cancel.clone();
    let signal = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            signal_token.cancel();
        }
    });

    let mut turn = Box::pin(engine.run_turn(prompt, &events_tx, &mut decisions_rx, &cancel));
    let mut stdout = std::io::stdout();

    let result = loop {
        tokio::select! {
            result = &mut turn => break result,
            event = events_rx.recv() => {
                let Some(event) = event else { continue };
                match &event {
                    Event::ApprovalRequest { preview, .. } if !json => {
                        let decision = ask_terminal(preview).await;
                        let allowed = matches!(decision, Decision::Allow);
                        eprintln!("{}", if allowed { "autorisé" } else { "refusé" });
                        let _ = decisions_tx.send(decision).await;
                    }
                    Event::ApprovalRequest { .. } => {
                        let _ = decisions_tx
                            .send(Decision::Deny("non-interactive approval".into()))
                            .await;
                    }
                    _ => {}
                }
                if json {
                    println!("{}", serde_json::to_string(&event)?);
                } else {
                    render_text(&event, &mut stdout)?;
                }
            }
        }
    };

    signal.abort();
    // `select!` may see the turn complete while events are still queued.
    while let Ok(event) = events_rx.try_recv() {
        if json {
            println!("{}", serde_json::to_string(&event)?);
        } else {
            render_text(&event, &mut stdout)?;
        }
    }
    match result {
        Ok(outcome) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "type": "result",
                        "text": outcome.text,
                        "steps": outcome.steps,
                        "usage": outcome.usage,
                    })
                );
            } else {
                stdout.write_all(b"\n")?;
                stdout.flush()?;
                eprintln!(
                    "[{} étapes · {} tokens in / {} out]",
                    outcome.steps, outcome.usage.input, outcome.usage.output
                );
            }
            Ok(0)
        }
        Err(EngineError::Cancelled) => {
            eprintln!("annulé");
            Ok(130)
        }
        Err(error) => {
            eprintln!("aplix: {error}");
            Ok(1)
        }
    }
}

fn render_text(event: &Event, stdout: &mut std::io::Stdout) -> std::io::Result<()> {
    match event {
        Event::Delta { text } => {
            stdout.write_all(text.as_bytes())?;
            stdout.flush()?;
        }
        Event::Reasoning { .. } => {}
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
        Event::Error { message, .. } => eprintln!("erreur: {message}"),
        _ => {}
    }
    Ok(())
}

async fn ask_terminal(preview: &str) -> Decision {
    if !std::io::stdin().is_terminal() {
        return Decision::Deny("approval needs a terminal".into());
    }
    eprintln!("\n--- permission ---\n{preview}\n");
    eprint!("autoriser ? [y] oui · [n] non · [a] toujours : ");
    let _ = std::io::stderr().flush();
    let answer = tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map(|_| line)
    })
    .await;
    match answer {
        Ok(Ok(line)) => match line.trim().to_lowercase().as_str() {
            "y" | "yes" | "o" | "oui" | "a" => Decision::Allow,
            _ => Decision::Deny("refusé".into()),
        },
        _ => Decision::Deny("approval read failed".into()),
    }
}
