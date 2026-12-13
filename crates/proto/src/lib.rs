//! IR, providers and the wire mapping. The only crate allowed to know a
//! vendor protocol.

pub mod ir;
pub mod mock;
pub mod openai;
pub mod provider;

pub use ir::{
    Block, ChatOptions, Effect, ModelRef, Request, Role, StopReason, ToolSpec, Turn, Usage,
};
pub use mock::{MockProvider, MockScript, MockStep, MockToolCall};
pub use openai::OpenAiProvider;
pub use provider::{Provider, ProviderError, ProviderEvent, SharedProvider};

/// System prompt shared by every client. Kept in `proto` for now: harnesses are
/// a phase 2 feature.
pub const SYSTEM_PROMPT: &str = "\
Tu es un agent de code dans le dépôt de l'utilisateur. Tu modifies des fichiers avec les outils fournis.

Règles :
- Lis avant d'écrire. Ne suppose pas le contenu d'un fichier.
- Utilise `edit` pour changer un fichier existant, `write` pour en créer un.
- Les chemins sont relatifs au dépôt. Les chemins absolus et `..` sont refusés.
- Une commande non reconnue comme lecture seule demande une permission.
- Termine par une phrase qui résume ce que tu as fait, sans répéter le diff.
";
