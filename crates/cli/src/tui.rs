use std::io::{IsTerminal, Write};

use aplix_engine::{Decision, Engine, EngineError, Event};
use crossterm::event::{Event as CrosstermEvent, KeyCode, KeyEvent, KeyModifiers};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Linear TUI: the conversation stays in the terminal scrollback, no alternate
/// screen, no panels. Only the keys needed for input and Esc are consumed.
pub async fn run(engine: &mut Engine) -> anyhow::Result<u8> {
    if !std::io::stdin().is_terminal() {
        anyhow::bail!("no prompt given and stdin is not a terminal (try `aplix -p \"...\"`)");
    }
    let keys = spawn_key_reader();
    enable_raw_mode()?;
    let result = session(engine, keys).await;
    disable_raw_mode()?;
    println!();
    result
}

async fn session(engine: &mut Engine, mut keys: mpsc::Receiver<KeyEvent>) -> anyhow::Result<u8> {
    let mut stdout = std::io::stdout();
    println!("aplix — ctrl-c ou /exit pour quitter\r");
    loop {
        print!("> ");
        stdout.flush()?;
        let Some(line) = read_line(&mut keys, &mut stdout).await? else {
            return Ok(0);
        };
        let line = line.trim().to_string();
        if line.is_empty() {
            continue;
        }
        if line == "/exit" || line == "/quit" {
            return Ok(0);
        }
        let code = turn(engine, &line, &mut keys, &mut stdout).await?;
        if code != 0 {
            return Ok(code);
        }
    }
}

fn spawn_key_reader() -> mpsc::Receiver<KeyEvent> {
    let (tx, rx) = mpsc::channel(64);
    std::thread::spawn(move || {
        while let Ok(event) = crossterm::event::read() {
            if let CrosstermEvent::Key(key) = event
                && tx.blocking_send(key).is_err()
            {
                break;
            }
        }
    });
    rx
}

/// Minimal line editor: printable chars, backspace, Enter, ctrl-c/d to quit,
/// Esc clears the line.
async fn read_line(
    keys: &mut mpsc::Receiver<KeyEvent>,
    stdout: &mut std::io::Stdout,
) -> anyhow::Result<Option<String>> {
    let mut line = String::new();
    loop {
        let Some(key) = keys.recv().await else {
            return Ok(None);
        };
        match key.code {
            KeyCode::Enter => {
                stdout.write_all(b"\r\n")?;
                return Ok(Some(line));
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                stdout.write_all(b"\r\n")?;
                return Ok(None);
            }
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                stdout.write_all(b"\r\n")?;
                return Ok(None);
            }
            KeyCode::Esc => {
                line.clear();
                stdout.write_all(b"\r                        \r> ")?;
            }
            KeyCode::Backspace => {
                if line.pop().is_some() {
                    stdout.write_all(b"\x08 \x08")?;
                }
            }
            KeyCode::Char(ch) => {
                line.push(ch);
                write!(stdout, "{ch}")?;
            }
            _ => {}
        }
        stdout.flush()?;
    }
}

async fn turn(
    engine: &mut Engine,
    prompt: &str,
    keys: &mut mpsc::Receiver<KeyEvent>,
    stdout: &mut std::io::Stdout,
) -> anyhow::Result<u8> {
    let (events_tx, mut events_rx) = mpsc::channel(128);
    let (decisions_tx, mut decisions_rx) = mpsc::channel(4);
    let cancel = CancellationToken::new();
    let mut turn = Box::pin(engine.run_turn(prompt, &events_tx, &mut decisions_rx, &cancel));
    let mut pending_approval = false;

    let result = loop {
        tokio::select! {
            result = &mut turn => break result,
            event = events_rx.recv() => {
                let Some(event) = event else { continue };
                match event {
                    Event::Delta { text } => write!(stdout, "{}", text.replace('\n', "\r\n"))?,
                    Event::Reasoning { .. } => {}
                    Event::ToolStart { name, args_view, .. } => {
                        write!(stdout, "\r\n● {name} {args_view}\r\n")?;
                    }
                    Event::ToolEnd { name, ok, reduced, full_path, summary, .. } => {
                        let mark = if ok { "✓" } else { "✗" };
                        write!(stdout, "\r\n{mark} {name}")?;
                        if reduced {
                            write!(stdout, " (réduit{})", full_path.map(|p| format!(", {p}")).unwrap_or_default())?;
                        }
                        write!(stdout, ": {summary}\r\n")?;
                    }
                    Event::ApprovalRequest { tool, preview, .. } => {
                        write!(stdout, "\r\n--- {tool} ---\r\n{preview}\r\n[y] oui · [n] non · [a] toujours\r\n")?;
                        pending_approval = true;
                    }
                    Event::Error { message, .. } => write!(stdout, "\r\nerreur: {message}\r\n")?,
                    Event::Compacted { removed_turns } => {
                        write!(stdout, "\r\n[historique compacté : {removed_turns} tours]\r\n")?
                    }
                    Event::TurnEnd { usage, steps, .. } => {
                        if usage.input > 0 {
                            write!(stdout, "\r\n[{} étapes · {} in / {} out]", steps, usage.input, usage.output)?;
                        }
                    }
                }
                stdout.flush()?;
            }
            key = keys.recv() => {
                let Some(key) = key else { continue };
                if pending_approval {
                    let decision = match key.code {
                        KeyCode::Char('y') | KeyCode::Enter => Decision::Allow,
                        KeyCode::Char('a') => Decision::Allow,
                        KeyCode::Char('n') | KeyCode::Esc => Decision::Deny("refusé".into()),
                        _ => continue,
                    };
                    pending_approval = false;
                    let _ = decisions_tx.send(decision).await;
                    write!(stdout, "\r\n")?;
                } else if key.code == KeyCode::Esc {
                    cancel.cancel();
                }
            }
        }
    };

    while let Ok(event) = events_rx.try_recv() {
        match event {
            Event::Delta { text } => write!(stdout, "{}", text.replace('\n', "\r\n"))?,
            Event::ToolStart {
                name, args_view, ..
            } => {
                write!(stdout, "\r\n● {name} {args_view}\r\n")?;
            }
            Event::ToolEnd {
                name, ok, summary, ..
            } => {
                let mark = if ok { "✓" } else { "✗" };
                write!(stdout, "\r\n{mark} {name}: {summary}\r\n")?;
            }
            _ => {}
        }
    }

    match result {
        Ok(_) => Ok(0),
        Err(EngineError::Cancelled) => Ok(0),
        Err(error) => {
            write!(stdout, "\r\nerreur: {error}\r\n")?;
            Ok(1)
        }
    }
}
