//! Single place that turns CLI env/config into a provider, so the CLI and the
//! daemon cannot drift apart.

use std::path::PathBuf;
use std::sync::Arc;

use crate::estimate::EstimatingProvider;
use crate::fixture::{FixtureProvider, RecordingProvider};
use crate::genai::{GenaiProvider, Protocol};
use crate::mock::MockProvider;
use crate::provider::SharedProvider;

#[derive(Debug, Clone)]
pub struct ProviderSettings {
    pub name: String,
    pub model: String,
    pub base_url: Option<String>,
    pub mock_script: Option<PathBuf>,
    pub fixture: Option<PathBuf>,
}

impl ProviderSettings {
    pub fn from_env(provider: &str, model: &str, base_url: Option<String>) -> Self {
        Self {
            name: provider.to_string(),
            model: model.to_string(),
            base_url,
            mock_script: std::env::var("APLIX_MOCK_SCRIPT").ok().map(PathBuf::from),
            fixture: std::env::var("APLIX_FIXTURE").ok().map(PathBuf::from),
        }
    }
}

pub fn build(settings: &ProviderSettings) -> Result<SharedProvider, String> {
    let provider: SharedProvider = match settings.name.as_str() {
        "mock" => {
            let script = settings
                .mock_script
                .as_ref()
                .ok_or("provider `mock` needs APLIX_MOCK_SCRIPT=/path/script.json")?;
            Arc::new(MockProvider::from_file(script)?)
        }
        "fixture" => {
            let fixture = settings
                .fixture
                .as_ref()
                .ok_or("provider `fixture` needs APLIX_FIXTURE=/path/fixture.json")?;
            Arc::new(FixtureProvider::from_file(fixture)?)
        }
        other => {
            let protocol = Protocol::parse(other).ok_or_else(|| {
                format!("unknown provider `{other}` (openai, openai-resp, anthropic, gemini, ollama, mock, fixture)")
            })?;
            let provider = GenaiProvider::from_env(
                protocol,
                settings.model.clone(),
                settings.base_url.clone(),
            )
            .map_err(|error| error.to_string())?;
            let provider = if std::env::var_os("APLIX_NO_CACHE").is_some() {
                provider.without_cache()
            } else {
                provider
            };
            Arc::new(provider)
        }
    };

    let provider: SharedProvider = if std::env::var_os("APLIX_ESTIMATE_TOKENS").is_some() {
        Arc::new(EstimatingProvider::new(provider))
    } else {
        provider
    };

    Ok(match std::env::var("APLIX_RECORD_FIXTURE") {
        Ok(path) if !path.trim().is_empty() => Arc::new(RecordingProvider::new(
            provider,
            PathBuf::from(path),
            settings.name.clone(),
        )),
        _ => provider,
    })
}
