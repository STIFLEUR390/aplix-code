//! Terminal UI: a client of the daemon event stream, like the desktop app.
//!
//! Layout is one transcript, one approval prompt, one input line and one status
//! bar. No markdown, no syntax highlighting, no themes: the transcript stays a
//! readable log of what the agent did.

mod state;

use std::io::IsTerminal;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Context;
use aplix_daemon::Client;
use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::crossterm::event::{
    self, Event as TerminalEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use state::{App, Entry};

/// A TUI needs both ends on a terminal: pipes keep the plain REPL.
pub fn supported() -> bool {
    std::io::stdout().is_terminal() && std::io::stdin().is_terminal()
}

/// Run the interactive UI for a session that is already attached.
pub async fn run(client: Client, id: String, leased: bool) -> anyhow::Result<u8> {
    let mut terminal = ratatui::try_init().context("cannot start the terminal UI")?;
    let code = run_loop(&mut terminal, client, id, leased).await;
    ratatui::restore();
    code
}

async fn run_loop(
    terminal: &mut DefaultTerminal,
    client: Client,
    id: String,
    leased: bool,
) -> anyhow::Result<u8> {
    let mut app = App::new(&id, leased);
    let mut events = client.subscribe();
    let (mut keys, stop_keys) = spawn_key_reader().context("cannot read keyboard events")?;

    let code = loop {
        terminal.draw(|frame| draw(frame, &app))?;
        if app.quit {
            break Ok(0);
        }
        tokio::select! {
            key = keys.recv() => {
                let Some(key) = key else { break Ok(0) };
                handle_key(&mut app, &client, &id, key).await;
            }
            received = events.recv() => match received {
                Ok(entry) if entry.session == id => app.apply(entry.event),
                Ok(_) => {}
                // A slow draw can lag the broadcast; the next event resyncs.
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => {
                    app.entries.push(Entry::Error("daemon déconnecté".into()));
                    app.quit = true;
                }
            },
        }
    };
    stop_keys.store(true, Ordering::Relaxed);
    code
}

/// Blocking `crossterm::event::read` never runs inside `select!`: a dedicated
/// thread forwards presses and polls, so the daemon events keep flowing.
fn spawn_key_reader() -> anyhow::Result<(UnboundedReceiver<KeyEvent>, Arc<AtomicBool>)> {
    let (sender, receiver): (UnboundedSender<KeyEvent>, _) = unbounded_channel();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::Builder::new()
        .name("aplix-keys".into())
        .spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match event::poll(Duration::from_millis(100)) {
                    Ok(true) => match event::read() {
                        Ok(TerminalEvent::Key(key)) => {
                            if sender.send(key).is_err() {
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    },
                    Ok(false) => {}
                    Err(_) => break,
                }
            }
        })?;
    Ok((receiver, stop))
}

async fn handle_key(app: &mut App, client: &Client, id: &str, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }

    // An approval holds the turn: it is answered before anything else.
    if app.approval().is_some() {
        let decision = match key.code {
            KeyCode::Char('y') | KeyCode::Enter => Some("allow"),
            KeyCode::Char('a') => Some("always"),
            KeyCode::Char('n') | KeyCode::Char('q') => Some("deny"),
            KeyCode::Esc => Some("deny"),
            _ => None,
        };
        if let Some(decision) = decision
            && let Some((approval_id, decision)) = app.answer(decision)
            && let Err(error) = client
                .call(
                    "approval.respond",
                    json!({"id": id, "approval_id": approval_id, "decision": decision}),
                )
                .await
        {
            app.entries.push(Entry::Error(format!(
                "approbation refusée par le daemon: {}",
                error.message
            )));
        }
        return;
    }

    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Char('c') if control => {
            if app.running {
                cancel(app, client, id).await;
            } else {
                app.quit = true;
            }
        }
        KeyCode::Esc if app.running => cancel(app, client, id).await,
        KeyCode::Esc => app.clear_input(),
        KeyCode::Char('u') if control => app.clear_input(),
        KeyCode::Enter => {
            if let Some(text) = app.submit()
                && let Err(error) = client
                    .call("session.prompt", json!({"id": id, "text": text}))
                    .await
            {
                app.running = false;
                app.entries
                    .push(Entry::Error(format!("prompt refusé: {}", error.message)));
            }
        }
        KeyCode::Backspace => app.backspace(),
        KeyCode::Up => app.history_prev(),
        KeyCode::Down => app.history_next(),
        KeyCode::PageUp => app.scroll_up(10),
        KeyCode::PageDown => app.scroll_down(10),
        KeyCode::Char(c) => app.edit(c),
        _ => {}
    }
}

async fn cancel(app: &mut App, client: &Client, id: &str) {
    if let Err(error) = client.call("session.cancel", json!({"id": id})).await {
        app.entries.push(Entry::Error(format!(
            "annulation refusée: {}",
            error.message
        )));
    }
}

fn draw(frame: &mut Frame, app: &App) {
    let approval_height = if app.approval().is_some() { 7 } else { 0 };
    let areas = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(approval_height),
        Constraint::Length(3),
        Constraint::Length(1),
    ])
    .split(frame.area());

    transcript(frame, app, areas[0]);
    if approval_height > 0 {
        approval(frame, app, areas[1]);
    }
    input(frame, app, areas[2]);
    status(frame, app, areas[3]);
}

fn transcript(frame: &mut Frame, app: &App, area: Rect) {
    let width = area.width.saturating_sub(2) as usize;
    let lines = transcript_lines(app, width);
    let height = area.height.saturating_sub(2) as usize;
    let start = lines
        .len()
        .saturating_sub(height)
        .saturating_sub(app.scroll.min(lines.len()));
    let visible = lines
        .into_iter()
        .skip(start)
        .take(height)
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(visible).block(Block::bordered().title(" Chat ")),
        area,
    );
}

fn transcript_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for entry in &app.entries {
        match entry {
            Entry::User(text) => push(&mut lines, "› ", Color::Cyan, text, width),
            Entry::Agent(text) => push(&mut lines, "", Color::Reset, text, width),
            Entry::Tool { name, view } => {
                let line = format!("{name} {view}");
                push(&mut lines, "● ", Color::Yellow, &line, width);
            }
            Entry::ToolEnd {
                name,
                ok,
                summary,
                reduced,
            } => {
                let mark = if *ok { "✓ " } else { "✗ " };
                let color = if *ok { Color::Green } else { Color::Red };
                let suffix = if *reduced { " (réduit)" } else { "" };
                let line = format!("{name}: {summary}{suffix}");
                push(&mut lines, mark, color, &line, width);
            }
            Entry::Info(text) => push(&mut lines, "· ", Color::DarkGray, text, width),
            Entry::Error(text) => push(&mut lines, "! ", Color::Red, text, width),
        }
        lines.push(Line::from(""));
    }
    if !app.streaming.is_empty() {
        push(&mut lines, "", Color::Reset, &app.streaming, width);
    }
    lines
}

/// One entry, prefixed on its first line and indented on the wrapped ones.
fn push(lines: &mut Vec<Line<'static>>, mark: &str, color: Color, text: &str, width: usize) {
    let width = width.saturating_sub(mark.chars().count()).max(1);
    for (index, chunk) in state::wrap(text, width).into_iter().enumerate() {
        let prefix = if index == 0 { mark } else { "" };
        lines.push(Line::from(vec![
            Span::styled(prefix.to_string(), Style::default().fg(color)),
            Span::raw(chunk),
        ]));
    }
}

fn approval(frame: &mut Frame, app: &App, area: Rect) {
    let Some(approval) = app.approval() else {
        return;
    };
    let width = area.width.saturating_sub(2) as usize;
    let mut lines = vec![Line::from(vec![
        Span::styled(
            format!("{} {}", approval.tool, approval.kind),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  ({})", approval.id),
            Style::default().fg(Color::DarkGray),
        ),
    ])];
    for chunk in state::wrap(&approval.preview, width) {
        lines.push(Line::from(chunk));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "[y] autoriser · [a] toujours · [n] refuser",
        Style::default().fg(Color::Yellow),
    )));
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .title(" permission ")
                .border_style(Style::default().fg(Color::Yellow)),
        ),
        area,
    );
}

fn input(frame: &mut Frame, app: &App, area: Rect) {
    let title = if app.leased {
        " prompt "
    } else {
        " prompt (lecture seule) "
    };
    let text = if app.running {
        "… tour en cours · Esc pour annuler".to_string()
    } else {
        app.input.clone()
    };
    let style = if app.leased && !app.running {
        Style::default()
    } else {
        Style::default().fg(Color::DarkGray)
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::raw("› "), Span::styled(text, style)]))
            .block(Block::bordered().title(title)),
        area,
    );
}

fn status(frame: &mut Frame, app: &App, area: Rect) {
    let short = app
        .session
        .get(app.session.len().saturating_sub(8)..)
        .unwrap_or(&app.session);
    let lease = if app.leased {
        "pilotage"
    } else {
        "lecture seule"
    };
    let hints = "Entrée envoyer · ↑↓ historique · Esc annuler · Ctrl-C quitter · PgUp/PgDn défiler";
    let line = Line::from(vec![
        Span::styled(short.to_string(), Style::default().fg(Color::Cyan)),
        Span::styled(
            format!(
                " · {lease} · {} étapes · {} in / {} out · ",
                app.steps, app.tokens_in, app.tokens_out
            ),
            Style::default().fg(Color::Gray),
        ),
        Span::styled(hints, Style::default().fg(Color::DarkGray)),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

#[cfg(test)]
mod tests {
    use aplix_proto::Usage;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;

    fn render(app: &App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).expect("backend");
        terminal.draw(|frame| draw(frame, app)).expect("draw");
        let buffer = terminal.backend().buffer().clone();
        buffer.content().iter().map(|cell| cell.symbol()).collect()
    }

    #[test]
    fn a_turn_renders_its_text_and_its_tool_line() {
        let mut app = App::new("s", true);
        app.apply(aplix_engine::Event::Delta {
            text: "je corrige le test".into(),
        });
        app.apply(aplix_engine::Event::ToolStart {
            call_id: "c".into(),
            name: "bash".into(),
            args_view: "cargo test".into(),
        });
        app.apply(aplix_engine::Event::TurnEnd {
            reason: "end_turn".into(),
            usage: Usage {
                input: 1200,
                output: 40,
                cached: 0,
            },
            steps: 1,
        });
        let screen = render(&app);
        assert!(screen.contains("je corrige le test"), "{screen}");
        assert!(screen.contains("cargo test"), "{screen}");
        assert!(screen.contains("1 étapes"), "{screen}");
    }

    #[test]
    fn the_approval_prompt_shows_its_preview_and_keys() {
        let mut app = App::new("s", true);
        app.apply(aplix_engine::Event::ApprovalRequest {
            approval_id: "a1".into(),
            tool: "write".into(),
            kind: "write".into(),
            preview: "+++ src/lib.rs".into(),
        });
        let screen = render(&app);
        assert!(screen.contains("permission"), "{screen}");
        assert!(screen.contains("+++ src/lib.rs"), "{screen}");
        assert!(screen.contains("[a] toujours"), "{screen}");
    }

    #[test]
    fn a_read_only_session_says_so_and_locks_the_prompt() {
        let mut app = App::new("s", false);
        app.input = "coucou".into();
        let screen = render(&app);
        assert!(screen.contains("lecture seule"), "{screen}");
        assert!(screen.contains("coucou"), "{screen}");
    }
}
