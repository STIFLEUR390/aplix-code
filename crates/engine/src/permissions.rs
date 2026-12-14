//! Permission matrix and user rules (`deny > ask > allow > mode default`).

use std::collections::HashSet;
use std::path::Path;

use aplix_proto::Effect;
use globset::{Glob, GlobMatcher};
use serde::Deserialize;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Ask,
    AutoEdit,
    Plan,
    Yolo,
}

impl Mode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ask" => Some(Mode::Ask),
            "auto-edit" | "auto_edit" | "edit" => Some(Mode::AutoEdit),
            "plan" => Some(Mode::Plan),
            "yolo" => Some(Mode::Yolo),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Ask => "ask",
            Mode::AutoEdit => "auto-edit",
            Mode::Plan => "plan",
            Mode::Yolo => "yolo",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Asks once unless the tool was remembered for the session.
    Ask,
    /// Always asks, even in `yolo`; never remembered.
    Confirm,
    Deny(String),
}

#[derive(Debug, Deserialize, Default)]
pub struct RulesFile {
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub ask: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
}

#[derive(Debug, Clone)]
struct Rule {
    tool: String,
    subject: Option<GlobMatcher>,
}

impl Rule {
    fn parse(pattern: &str) -> Option<Self> {
        let pattern = pattern.trim();
        if pattern.is_empty() {
            return None;
        }
        let (tool, subject) = match (pattern.find('('), pattern.ends_with(')')) {
            (Some(open), true) => {
                let tool = pattern[..open].trim();
                let subject = pattern[open + 1..pattern.len() - 1].trim();
                (tool, Some(subject))
            }
            _ => (pattern, None),
        };
        let matcher = match subject {
            Some("") => None,
            Some(subject) => Some(Glob::new(subject).ok()?.compile_matcher()),
            None => None,
        };
        Some(Self {
            tool: tool.to_string(),
            subject: matcher,
        })
    }

    fn matches(&self, tool: &str, subject: &str) -> bool {
        if self.tool != "*" && self.tool != tool {
            return false;
        }
        match &self.subject {
            None => true,
            Some(matcher) => matcher.is_match(subject),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Policy {
    pub mode: Mode,
    allow: Vec<Rule>,
    ask: Vec<Rule>,
    deny: Vec<Rule>,
    always: HashSet<String>,
}

impl Policy {
    pub fn new(mode: Mode) -> Self {
        let defaults = RulesFile {
            allow: Vec::new(),
            ask: Vec::new(),
            // Reading `.env`/keys is denied out of the box (docs/08).
            deny: vec![
                "read(.env*)".into(),
                "read(**/.env*)".into(),
                "read(**/*.pem)".into(),
                "read(**/*.key)".into(),
                "write(.git/**)".into(),
            ],
        };
        Self {
            mode,
            allow: compile(&defaults.allow),
            ask: compile(&defaults.ask),
            deny: compile(&defaults.deny),
            always: HashSet::new(),
        }
    }

    pub fn with_rules(mut self, rules: RulesFile) -> Self {
        self.allow.extend(compile(&rules.allow));
        self.ask.extend(compile(&rules.ask));
        self.deny.extend(compile(&rules.deny));
        self
    }

    /// Global rules only. Project rules wait for project trust (phase 3).
    pub fn load(mode: Mode) -> Self {
        let path = aplix_store::config_dir().join("permissions.json");
        Self::load_from(mode, &path)
    }

    pub fn load_from(mode: Mode, path: &Path) -> Self {
        Self::new(mode).merge_file(path)
    }

    /// Global rules plus the project rules, only when the project is trusted.
    pub fn for_workspace(mode: Mode, workspace: &Path) -> Self {
        let policy = Self::load(mode);
        let project = workspace.join(".aplix/permissions.json");
        if !project.exists() {
            return policy;
        }
        if aplix_store::trust::is_trusted(workspace) {
            policy.merge_file(&project)
        } else {
            tracing::warn!(
                "ignoring {} until `aplix trust` is run in this repository",
                project.display()
            );
            policy
        }
    }

    fn merge_file(self, path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return self;
        };
        match serde_json::from_str::<RulesFile>(&text) {
            Ok(rules) => self.with_rules(rules),
            Err(error) => {
                tracing::warn!("ignoring invalid {}: {error}", path.display());
                self
            }
        }
    }

    pub fn remember(&mut self, tool: &str) {
        self.always.insert(tool.to_string());
    }

    pub fn decide(
        &self,
        tool: &str,
        effect: Effect,
        subject: &str,
        must_confirm: bool,
    ) -> Decision {
        if let Some(rule) = self.deny.iter().find(|rule| rule.matches(tool, subject)) {
            return Decision::Deny(format!("denied by rule for {}", rule.tool));
        }
        if must_confirm {
            return Decision::Confirm;
        }
        if self.ask.iter().any(|rule| rule.matches(tool, subject)) {
            return Decision::Ask;
        }
        if self.always.contains(tool) || self.allow.iter().any(|rule| rule.matches(tool, subject)) {
            return Decision::Allow;
        }
        match (self.mode, effect) {
            (_, Effect::Read) => Decision::Allow,
            (Mode::AutoEdit | Mode::Yolo, Effect::Write) => Decision::Allow,
            (Mode::Plan, Effect::Write | Effect::Destructive) => {
                Decision::Deny("plan mode never writes".into())
            }
            (Mode::Yolo, Effect::Destructive) => Decision::Confirm,
            (Mode::Ask | Mode::AutoEdit, Effect::Write | Effect::Destructive) => Decision::Ask,
        }
    }
}

fn compile(patterns: &[String]) -> Vec<Rule> {
    patterns
        .iter()
        .filter_map(|pattern| Rule::parse(pattern))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(mode: Mode) -> Policy {
        Policy::new(mode)
    }

    #[test]
    fn matrix_matches_the_spec() {
        // ask: read allow, write/destructive ask
        assert_eq!(
            policy(Mode::Ask).decide("read", Effect::Read, "a", false),
            Decision::Allow
        );
        assert_eq!(
            policy(Mode::Ask).decide("write", Effect::Write, "a", false),
            Decision::Ask
        );
        assert_eq!(
            policy(Mode::Ask).decide("bash", Effect::Destructive, "x", false),
            Decision::Ask
        );
        // auto-edit: writes allowed, destructive still asks
        assert_eq!(
            policy(Mode::AutoEdit).decide("write", Effect::Write, "a", false),
            Decision::Allow
        );
        assert_eq!(
            policy(Mode::AutoEdit).decide("bash", Effect::Destructive, "x", false),
            Decision::Ask
        );
        // plan: writes and destructive denied
        assert_eq!(
            policy(Mode::Plan).decide("read", Effect::Read, "a", false),
            Decision::Allow
        );
        assert!(matches!(
            policy(Mode::Plan).decide("write", Effect::Write, "a", false),
            Decision::Deny(_)
        ));
        assert!(matches!(
            policy(Mode::Plan).decide("bash", Effect::Destructive, "x", false),
            Decision::Deny(_)
        ));
        // yolo: destructive still confirms
        assert_eq!(
            policy(Mode::Yolo).decide("write", Effect::Write, "a", false),
            Decision::Allow
        );
        assert_eq!(
            policy(Mode::Yolo).decide("bash", Effect::Destructive, "x", false),
            Decision::Confirm
        );
    }

    #[test]
    fn rules_win_in_deny_ask_allow_order() {
        let policy = Policy::new(Mode::Yolo).with_rules(RulesFile {
            allow: vec!["bash(git status)".into(), "bash(cargo test *)".into()],
            ask: vec!["bash(git push *)".into()],
            deny: vec!["bash(rm -rf *)".into()],
        });
        assert_eq!(
            policy.decide("bash", Effect::Destructive, "git status", false),
            Decision::Allow
        );
        assert_eq!(
            policy.decide("bash", Effect::Destructive, "cargo test --all", false),
            Decision::Allow
        );
        assert_eq!(
            policy.decide("bash", Effect::Destructive, "git push origin main", false),
            Decision::Ask
        );
        // deny beats the allow rule and yolo
        assert!(matches!(
            policy.decide("bash", Effect::Destructive, "rm -rf build", false),
            Decision::Deny(_)
        ));
    }

    #[test]
    fn default_deny_protects_env_files() {
        let decision = policy(Mode::Yolo).decide("read", Effect::Read, ".env", false);
        assert!(matches!(decision, Decision::Deny(_)));
        assert_eq!(
            policy(Mode::Yolo).decide("read", Effect::Read, "src/main.rs", false),
            Decision::Allow
        );
    }

    #[test]
    fn confirm_is_not_memorizable() {
        let mut policy = policy(Mode::Yolo);
        policy.remember("bash");
        assert_eq!(
            policy.decide("bash", Effect::Write, "ls", false),
            Decision::Allow
        );
        assert_eq!(
            policy.decide("bash", Effect::Destructive, "sudo ls", true),
            Decision::Confirm
        );
    }
}
