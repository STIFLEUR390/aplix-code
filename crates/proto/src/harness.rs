//! Harnesses: what the model sees and how it is asked to call tools.
//!
//! A harness is independent from the wire protocol: an Ollama model can use
//! `xml` on top of Chat Completions.

use crate::ir::ToolSpec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallFormat {
    Native,
    XmlTags,
    FencedJson,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Harness {
    pub name: &'static str,
    pub tool_call_format: CallFormat,
    pub parallel_tools: bool,
}

const NATIVE_PROMPT: &str = "\
Tu es un agent de code dans le dépôt de l'utilisateur. Tu modifies des fichiers avec les outils fournis.

Règles :
- Lis avant d'écrire. Ne suppose pas le contenu d'un fichier.
- Utilise `edit` pour changer un fichier existant, `write` pour en créer un.
- Les chemins sont relatifs au dépôt. Les chemins absolus et `..` sont refusés.
- Une commande non reconnue comme lecture seule demande une permission.
- Termine par une phrase qui résume ce que tu as fait, sans répéter le diff.
";

const MINIMAL_PROMPT: &str = "\
Tu es un agent de code. Lis avant d'écrire, utilise les outils fournis, chemins relatifs au dépôt.
Termine par un résumé court.
";

const XML_PROMPT: &str = "\
Tu es un agent de code dans le dépôt de l'utilisateur.
Pour appeler un outil, réponds UNIQUEMENT avec un bloc :
<tool_call>{\"name\": \"nom_outil\", \"args\": {...}}</tool_call>
Tu peux appeler plusieurs outils avec plusieurs blocs. Attends le résultat avant de conclure.
Les chemins sont relatifs au dépôt ; les chemins absolus et `..` sont refusés.
";

const FENCED_PROMPT: &str = "\
Tu es un agent de code dans le dépôt de l'utilisateur.
Pour appeler un outil, réponds avec un bloc de code JSON :
```json
{\"name\": \"nom_outil\", \"args\": {...}}
```
Tu peux appeler plusieurs outils avec plusieurs blocs. Attends le résultat avant de conclure.
Les chemins sont relatifs au dépôt ; les chemins absolus et `..` sont refusés.
";

impl Harness {
    pub const fn native() -> Self {
        Self {
            name: "native",
            tool_call_format: CallFormat::Native,
            parallel_tools: true,
        }
    }

    pub const fn minimal() -> Self {
        Self {
            name: "minimal",
            tool_call_format: CallFormat::Native,
            parallel_tools: true,
        }
    }

    pub const fn xml() -> Self {
        Self {
            name: "xml",
            tool_call_format: CallFormat::XmlTags,
            parallel_tools: true,
        }
    }

    pub const fn fenced() -> Self {
        Self {
            name: "fenced",
            tool_call_format: CallFormat::FencedJson,
            parallel_tools: false,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "native" => Some(Self::native()),
            "minimal" => Some(Self::minimal()),
            "xml" => Some(Self::xml()),
            "fenced" => Some(Self::fenced()),
            _ => None,
        }
    }

    pub fn all() -> [&'static str; 4] {
        ["native", "minimal", "xml", "fenced"]
    }

    pub fn is_native(self) -> bool {
        self.tool_call_format == CallFormat::Native
    }

    /// System prompt, with the tool list appended for non-native formats.
    pub fn system_prompt(self, tools: &[ToolSpec]) -> String {
        let base = match self.name {
            "minimal" => MINIMAL_PROMPT,
            "xml" => XML_PROMPT,
            "fenced" => FENCED_PROMPT,
            _ => NATIVE_PROMPT,
        };
        if self.is_native() {
            return base.to_string();
        }
        let mut prompt = String::from(base);
        prompt.push_str("\nOutils disponibles :\n");
        for tool in tools {
            prompt.push_str(&format!(
                "- `{}` ({:?}) : {}\n  schéma : {}\n",
                tool.name,
                tool.effect,
                tool.description,
                serde_json::to_string(&tool.schema).unwrap_or_else(|_| "{}".into())
            ));
        }
        prompt
    }

    /// Extract tool calls from assistant text for non-native harnesses.
    /// Returns the remaining text and `(name, args)` pairs.
    pub fn parse_calls(self, text: &str) -> (String, Vec<(String, serde_json::Value)>) {
        match self.tool_call_format {
            CallFormat::Native => (text.to_string(), Vec::new()),
            CallFormat::XmlTags => extract_blocks(text, "<tool_call>", "</tool_call>"),
            CallFormat::FencedJson => extract_blocks(text, "```json", "```"),
        }
    }

    /// Tool result as the model sees it when there is no native tool protocol.
    pub fn format_result(self, call_id: &str, content: &str, is_error: bool) -> String {
        format!("<tool_result call=\"{call_id}\" error=\"{is_error}\">\n{content}\n</tool_result>")
    }
}

fn extract_blocks(
    text: &str,
    open: &str,
    close: &str,
) -> (String, Vec<(String, serde_json::Value)>) {
    let mut rest = String::new();
    let mut calls = Vec::new();
    let mut cursor = 0;
    while let Some(start) = text[cursor..].find(open) {
        let start = cursor + start;
        let body_start = start + open.len();
        let Some(relative_end) = text[body_start..].find(close) else {
            break;
        };
        let body_end = body_start + relative_end;
        rest.push_str(&text[cursor..start]);
        let body = text[body_start..body_end].trim();
        if let Some(call) = parse_call(body) {
            calls.push(call);
        }
        cursor = body_end + close.len();
    }
    rest.push_str(&text[cursor..]);
    (rest.trim().to_string(), calls)
}

fn parse_call(body: &str) -> Option<(String, serde_json::Value)> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let name = value
        .get("name")
        .or_else(|| value.get("tool"))
        .or_else(|| value.get("tool_name"))?
        .as_str()?
        .to_string();
    let args = value
        .get("args")
        .or_else(|| value.get("arguments"))
        .or_else(|| value.get("parameters"))
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    Some((name, args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::Effect;
    use serde_json::json;

    fn tool() -> ToolSpec {
        ToolSpec {
            name: "read".into(),
            description: "lit un fichier".into(),
            schema: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
            effect: Effect::Read,
        }
    }

    #[test]
    fn every_harness_has_a_name_and_a_prompt() {
        for name in Harness::all() {
            let harness = Harness::from_name(name).expect("harness");
            assert_eq!(harness.name, name);
            assert!(!harness.system_prompt(&[tool()]).is_empty());
        }
        assert!(Harness::from_name("nope").is_none());
    }

    #[test]
    fn non_native_prompts_list_the_tools() {
        let prompt = Harness::xml().system_prompt(&[tool()]);
        assert!(prompt.contains("read"));
        assert!(prompt.contains("<tool_call>"));
    }

    #[test]
    fn parses_xml_tool_calls_and_keeps_the_rest() {
        let text =
            "je lis\n<tool_call>{\"name\":\"read\",\"args\":{\"path\":\"a\"}}</tool_call>\nfin";
        let (rest, calls) = Harness::xml().parse_calls(text);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "read");
        assert_eq!(calls[0].1["path"], "a");
        assert!(!rest.contains("<tool_call>"));
        assert!(rest.contains("je lis"));
    }

    #[test]
    fn parses_fenced_json_tool_calls() {
        let text = "```json\n{\"tool\":\"write\",\"arguments\":{\"path\":\"b\"}}\n```";
        let (_, calls) = Harness::fenced().parse_calls(text);
        assert_eq!(calls[0].0, "write");
        assert_eq!(calls[0].1["path"], "b");
    }

    #[test]
    fn ignores_incomplete_or_invalid_blocks() {
        let (rest, calls) =
            Harness::xml().parse_calls("<tool_call>{oops}</tool_call> et <tool_call>tronqué");
        assert!(calls.is_empty());
        assert!(rest.contains("<tool_call>tronqué"));
    }

    #[test]
    fn native_harness_never_parses_text_calls() {
        let (rest, calls) =
            Harness::native().parse_calls("<tool_call>{\"name\":\"read\",\"args\":{}}</tool_call>");
        assert!(calls.is_empty());
        assert!(rest.contains("<tool_call>"));
    }
}
