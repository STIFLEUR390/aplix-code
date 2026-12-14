use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "aplix",
    version,
    about = "Agent de code natif : un moteur, deux clients",
    long_about = None
)]
pub struct Args {
    /// Prompt one-shot (mode headless, pas de TUI).
    #[arg(short = 'p', long = "print", value_name = "PROMPT")]
    pub prompt: Option<String>,

    /// Sortie JSONL (un événement par ligne) au lieu du texte.
    #[arg(long)]
    pub json: bool,

    /// Reprend la dernière session du projet.
    #[arg(long = "continue")]
    pub continue_: bool,

    /// Reprend une session par son identifiant.
    #[arg(long, value_name = "ID")]
    pub resume: Option<String>,

    /// Crée une branche d'une session existante.
    #[arg(long, value_name = "ID")]
    pub fork: Option<String>,

    /// ask | auto-edit | plan | yolo
    #[arg(long, default_value = "ask")]
    pub mode: String,

    /// Modèle (défaut : $APLIX_MODEL, sinon gpt-4o-mini).
    #[arg(long)]
    pub model: Option<String>,

    /// openai | openai-resp | anthropic | gemini | ollama | mock | fixture
    #[arg(long, default_value = "openai")]
    pub provider: String,

    /// native | minimal | xml | fenced
    #[arg(long, default_value = "native")]
    pub harness: String,

    /// Seuil de compaction : 85%, 100k, 40000.
    #[arg(long = "compact-at", default_value = "85%")]
    pub compact_at: String,

    /// Base URL OpenAI-compatible (défaut : $APLIX_BASE_URL).
    #[arg(long)]
    pub base_url: Option<String>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Lance le daemon sur la socket locale (premier plan).
    Serve,
    /// S'attache à une session vivante du daemon.
    Attach {
        /// Session à piloter (défaut : la plus récente).
        #[arg(long)]
        session: Option<String>,
    },
    /// Fait confiance au dépôt courant par empreinte.
    Trust,
    /// Vérifie la chaîne de hash d'une session.
    Verify {
        /// Identifiant de session (défaut : la dernière du projet).
        session: Option<String>,
        /// Vérifie toutes les sessions de tous les projets.
        #[arg(long)]
        all: bool,
    },
}
