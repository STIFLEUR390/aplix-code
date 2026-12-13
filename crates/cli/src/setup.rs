use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use aplix_engine::{CompactAt, Engine, Harness, Mode, Policy};
use aplix_proto::{
    FixtureProvider, GenaiProvider, MockProvider, ModelRef, Protocol, RecordingProvider,
    SharedProvider,
};
use aplix_store::SessionStore;
use aplix_tools::Registry;

use crate::args::Args;

pub struct Setup {
    pub engine: Engine,
}

pub fn build(args: &Args) -> anyhow::Result<Setup> {
    let workspace = std::env::current_dir().context("cannot read the current directory")?;
    let mode = Mode::parse(&args.mode)
        .with_context(|| format!("unknown mode `{}` (ask, auto-edit, plan, yolo)", args.mode))?;
    let harness = Harness::from_name(&args.harness).with_context(|| {
        format!(
            "unknown harness `{}` ({})",
            args.harness,
            Harness::all().join(", ")
        )
    })?;
    let compact_at = CompactAt::parse(&args.compact_at)
        .with_context(|| format!("invalid --compact-at `{}` (ex: 85%, 100k)", args.compact_at))?;

    let session = match (&args.resume, &args.fork, args.continue_) {
        (Some(id), _, _) => SessionStore::open_in(
            &aplix_store::sessions_root(),
            &workspace,
            id.trim_end_matches(".jsonl"),
        )
        .with_context(|| format!("cannot resume session `{id}`"))?,
        (_, Some(id), _) => {
            let source = SessionStore::open_in(
                &aplix_store::sessions_root(),
                &workspace,
                id.trim_end_matches(".jsonl"),
            )
            .with_context(|| format!("cannot fork session `{id}`"))?;
            SessionStore::fork(&source).context("cannot fork session")?
        }
        (_, _, true) => match SessionStore::last(&workspace).context("cannot read sessions")? {
            Some(session) => session,
            None => SessionStore::create(&workspace).context("cannot create session")?,
        },
        _ => SessionStore::create(&workspace).context("cannot create session")?,
    };
    let session_id = session.id().to_string();

    let model = args
        .model
        .clone()
        .or_else(|| std::env::var("APLIX_MODEL").ok())
        .unwrap_or_else(|| {
            if args.provider == "mock" || args.provider == "fixture" {
                "mock".into()
            } else {
                "gpt-4o-mini".into()
            }
        });

    let provider: SharedProvider = match args.provider.as_str() {
        "mock" => {
            let path = std::env::var("APLIX_MOCK_SCRIPT")
                .context("--provider mock needs APLIX_MOCK_SCRIPT=/path/to/script.json")?;
            let script =
                MockProvider::from_file(std::path::Path::new(&path)).map_err(anyhow::Error::msg)?;
            Arc::new(script)
        }
        "fixture" => {
            let path = std::env::var("APLIX_FIXTURE")
                .context("--provider fixture needs APLIX_FIXTURE=/path/to/fixture.json")?;
            Arc::new(
                FixtureProvider::from_file(std::path::Path::new(&path))
                    .map_err(anyhow::Error::msg)?,
            )
        }
        other => {
            let protocol = Protocol::parse(other)
                .with_context(|| format!("unknown provider `{other}` (openai, openai-resp, anthropic, gemini, ollama, mock, fixture)"))?;
            let provider = GenaiProvider::from_env(protocol, model.clone(), args.base_url.clone())
                .map_err(anyhow::Error::msg)?;
            let provider = if std::env::var_os("APLIX_NO_CACHE").is_some() {
                provider.without_cache()
            } else {
                provider
            };
            Arc::new(provider)
        }
    };

    // APLIX_ESTIMATE_TOKENS=1 reports the request size as usage (measurement).
    let provider: SharedProvider = if std::env::var_os("APLIX_ESTIMATE_TOKENS").is_some() {
        Arc::new(aplix_proto::EstimatingProvider::new(provider))
    } else {
        provider
    };

    // APLIX_RECORD_FIXTURE=/path/fixture.json records the provider stream once.
    let provider: SharedProvider = match std::env::var("APLIX_RECORD_FIXTURE") {
        Ok(path) if !path.trim().is_empty() => Arc::new(RecordingProvider::new(
            provider,
            PathBuf::from(path),
            args.provider.clone(),
        )),
        _ => provider,
    };

    let registry = if std::env::var_os("APLIX_NO_REDUCE").is_some() {
        Registry::without_reducers()
    } else {
        Registry::new()
    };
    let mut engine = Engine::new(
        provider,
        registry,
        Policy::load(mode),
        session,
        workspace,
        ModelRef {
            provider: args.provider.clone(),
            model,
        },
    )?;
    engine.harness = harness;
    engine.compact_at = compact_at;

    eprintln!("[session {session_id}]");
    Ok(Setup { engine })
}
