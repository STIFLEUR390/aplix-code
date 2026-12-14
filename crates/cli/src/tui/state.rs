//! TUI state: widgets-free, so everything here is testable without a terminal.
//!
//! The daemon is the product; this is a client of the same event stream as the
//! desktop app. Nothing in this file talks to the network, the terminal or the
//! clock.

use std::collections::VecDeque;

use aplix_engine::Event;

/// One transcript entry. Kept structured so rendering decides the styling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    User(String),
    Agent(String),
    Tool {
        name: String,
        view: String,
    },
    ToolEnd {
        name: String,
        ok: bool,
        summary: String,
        reduced: bool,
    },
    Info(String),
    Error(String),
}

/// A permission request waiting for the user. The daemon blocks the turn until
/// `approval.respond`, so an unanswered approval must never be dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub id: String,
    pub tool: String,
    pub kind: String,
    pub preview: String,
}

#[derive(Debug)]
pub struct App {
    pub session: String,
    /// False in `attach` when another client drives the session.
    pub leased: bool,
    pub entries: Vec<Entry>,
    /// Text streamed since the last tool call or turn end.
    pub streaming: String,
    pub input: String,
    history: Vec<String>,
    history_pos: Option<usize>,
    pub approvals: VecDeque<Approval>,
    /// A turn is in flight: the input is locked, Esc cancels.
    pub running: bool,
    pub steps: u32,
    pub tokens_in: u64,
    pub tokens_out: u64,
    /// Lines scrolled up from the bottom; 0 follows the stream.
    pub scroll: usize,
    pub quit: bool,
}

impl App {
    pub fn new(session: &str, leased: bool) -> Self {
        Self {
            session: session.to_string(),
            leased,
            entries: Vec::new(),
            streaming: String::new(),
            input: String::new(),
            history: Vec::new(),
            history_pos: None,
            approvals: VecDeque::new(),
            running: false,
            steps: 0,
            tokens_in: 0,
            tokens_out: 0,
            scroll: 0,
            quit: false,
        }
    }

    /// Apply one daemon event. The caller filters by session id.
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::Delta { text } => {
                self.streaming.push_str(&text);
                self.scroll = 0;
            }
            // Reasoning is not shown: it is noise for a reader scrolling back.
            Event::Reasoning { .. } => {}
            Event::ToolStart {
                name, args_view, ..
            } => {
                self.flush_stream();
                self.entries.push(Entry::Tool {
                    name,
                    view: args_view,
                });
                self.scroll = 0;
            }
            Event::ToolEnd {
                name,
                ok,
                reduced,
                summary,
                ..
            } => {
                self.entries.push(Entry::ToolEnd {
                    name,
                    ok,
                    summary,
                    reduced,
                });
                self.scroll = 0;
            }
            Event::ApprovalRequest {
                approval_id,
                tool,
                kind,
                preview,
            } => self.approvals.push_back(Approval {
                id: approval_id,
                tool,
                kind,
                preview,
            }),
            Event::Compacted { removed_turns } => {
                self.entries.push(Entry::Info(format!(
                    "historique compacté : {removed_turns} tours"
                )));
            }
            Event::TurnEnd { usage, steps, .. } => {
                self.flush_stream();
                self.running = false;
                self.steps = self.steps.saturating_add(steps);
                self.tokens_in = self.tokens_in.saturating_add(usage.input);
                self.tokens_out = self.tokens_out.saturating_add(usage.output);
                self.scroll = 0;
            }
            Event::Error { message, .. } => {
                self.flush_stream();
                self.entries.push(Entry::Error(message));
                self.running = false;
                self.scroll = 0;
            }
        }
    }

    /// Text streamed so far becomes one transcript entry.
    pub fn flush_stream(&mut self) {
        let text = std::mem::take(&mut self.streaming);
        if !text.trim().is_empty() {
            self.entries.push(Entry::Agent(text));
        }
    }

    /// Take the input line as a prompt. `None` when there is nothing to send or
    /// when the session is read-only.
    pub fn submit(&mut self) -> Option<String> {
        let text = self.input.trim().to_string();
        self.input.clear();
        self.history_pos = None;
        if text.is_empty() || self.running || !self.leased {
            return None;
        }
        if text == "/exit" || text == "/quit" {
            self.quit = true;
            return None;
        }
        self.history.push(text.clone());
        self.entries.push(Entry::User(text.clone()));
        self.running = true;
        self.scroll = 0;
        Some(text)
    }

    pub fn edit(&mut self, c: char) {
        if self.running {
            return;
        }
        self.input.push(c);
    }

    pub fn backspace(&mut self) {
        self.input.pop();
    }

    pub fn clear_input(&mut self) {
        self.input.clear();
        self.history_pos = None;
    }

    /// Previous prompt, most recent first.
    pub fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let next = match self.history_pos {
            None => self.history.len() - 1,
            Some(index) => index.saturating_sub(1),
        };
        self.history_pos = Some(next);
        self.input = self.history[next].clone();
    }

    pub fn history_next(&mut self) {
        let Some(index) = self.history_pos else {
            return;
        };
        if index + 1 >= self.history.len() {
            self.history_pos = None;
            self.input.clear();
            return;
        }
        self.history_pos = Some(index + 1);
        self.input = self.history[index + 1].clone();
    }

    pub fn approval(&self) -> Option<&Approval> {
        self.approvals.front()
    }

    /// Answer the pending approval. The decision string is what the daemon
    /// accepts: `allow`, `always`, `deny`.
    pub fn answer(&mut self, decision: &str) -> Option<(String, String)> {
        let approval = self.approvals.pop_front()?;
        self.scroll = 0;
        Some((approval.id, decision.to_string()))
    }

    pub fn scroll_up(&mut self, lines: usize) {
        self.scroll = self.scroll.saturating_add(lines);
    }

    pub fn scroll_down(&mut self, lines: usize) {
        self.scroll = self.scroll.saturating_sub(lines);
    }
}

/// Character wrap. Deliberately not word-aware: a code line keeps its shape and
/// the height of the transcript stays exact, which is what scrolling needs.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    for line in text.split('\n') {
        let mut current = String::new();
        let mut used = 0;
        for c in line.chars() {
            if used == width {
                lines.push(std::mem::take(&mut current));
                used = 0;
            }
            current.push(c);
            used += 1;
        }
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use aplix_engine::Event;
    use aplix_proto::Usage;

    use super::*;

    fn turn_end() -> Event {
        Event::TurnEnd {
            reason: "end_turn".into(),
            usage: Usage {
                input: 10,
                output: 5,
                cached: 0,
            },
            steps: 2,
        }
    }

    #[test]
    fn streaming_text_is_committed_once_at_turn_end() {
        let mut app = App::new("s", true);
        app.apply(Event::Delta { text: "bon".into() });
        app.apply(Event::Delta {
            text: "jour".into(),
        });
        assert!(!app.running);
        app.apply(turn_end());
        assert_eq!(app.entries, vec![Entry::Agent("bonjour".into())]);
        assert_eq!((app.tokens_in, app.tokens_out, app.steps), (10, 5, 2));
    }

    #[test]
    fn a_tool_call_flushes_the_text_before_it() {
        let mut app = App::new("s", true);
        app.apply(Event::Delta {
            text: "je regarde".into(),
        });
        app.apply(Event::ToolStart {
            call_id: "c".into(),
            name: "bash".into(),
            args_view: "cargo test".into(),
        });
        assert_eq!(
            app.entries,
            vec![
                Entry::Agent("je regarde".into()),
                Entry::Tool {
                    name: "bash".into(),
                    view: "cargo test".into()
                }
            ]
        );
        assert!(app.streaming.is_empty());
    }

    #[test]
    fn approvals_are_answered_in_order() {
        let mut app = App::new("s", true);
        for id in ["a", "b"] {
            app.apply(Event::ApprovalRequest {
                approval_id: id.into(),
                tool: "write".into(),
                kind: "write".into(),
                preview: "x".into(),
            });
        }
        assert_eq!(app.approval().map(|a| a.id.as_str()), Some("a"));
        assert_eq!(app.answer("allow"), Some(("a".into(), "allow".into())));
        assert_eq!(app.answer("deny"), Some(("b".into(), "deny".into())));
        assert!(app.answer("allow").is_none());
    }

    #[test]
    fn a_read_only_session_sends_nothing() {
        let mut app = App::new("s", false);
        app.input = "coucou".into();
        assert!(app.submit().is_none());
        assert!(app.entries.is_empty());
    }

    #[test]
    fn submitting_records_history_and_locks_the_input() {
        let mut app = App::new("s", true);
        app.input = "  corrige le test ".into();
        assert_eq!(app.submit().as_deref(), Some("corrige le test"));
        assert!(app.running);
        app.edit('x');
        assert!(app.input.is_empty(), "input is locked during a turn");
        app.apply(turn_end());
        app.history_prev();
        assert_eq!(app.input, "corrige le test");
        app.history_next();
        assert!(app.input.is_empty());
    }

    #[test]
    fn slash_exit_quits_without_sending() {
        let mut app = App::new("s", true);
        app.input = "/exit".into();
        assert!(app.submit().is_none());
        assert!(app.quit);
        assert!(!app.running);
    }

    #[test]
    fn wrap_keeps_every_character() {
        let lines = wrap("abcdefgh", 3);
        assert_eq!(lines, vec!["abc", "def", "gh"]);
        let lines = wrap("a\nb", 10);
        assert_eq!(lines, vec!["a", "b"]);
        assert_eq!(wrap("", 4), vec![""]);
    }
}
