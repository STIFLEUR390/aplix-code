use clap::Parser;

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

    /// openai | mock
    #[arg(long, default_value = "openai")]
    pub provider: String,

    /// Base URL OpenAI-compatible (défaut : $APLIX_BASE_URL).
    #[arg(long)]
    pub base_url: Option<String>,
}
