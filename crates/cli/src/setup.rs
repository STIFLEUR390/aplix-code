use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::args::Args;

pub struct Setup {
    pub engine: aplix_engine::Engine,
}

pub fn build(args: &Args) -> anyhow::Result<Setup> {
    let workspace = std::env::current_dir().context("cannot read the current directory")?;
    let mode = aplix_engine::Mode::parse(&args.mode)
        .with_context(|| format!("unknown mode `{}` (ask, auto-edit, plan, yolo)", args.mode))?;
    let harness = aplix_engine::Harness::from_name(&args.harness).with_context(|| {
        format!(
            "unknown harness `{}` ({})",
            args.harness,
            aplix_engine::Harness::all().join(", ")
        )
    })?;
    let compact_at = aplix_engine::CompactAt::parse(&args.compact_at)
        .with_context(|| format!("invalid --compact-at `{}` (ex: 85%, 100k)", args.compact_at))?;

    let session = match (&args.resume, &args.fork, args.continue_) {
        (Some(id), _, _) => aplix_store::SessionStore::open_in(
            &aplix_store::sessions_root(),
            &workspace,
            id.trim_end_matches(".jsonl"),
        )
        .with_context(|| format!("cannot resume session `{id}`"))?,
        (_, Some(id), _) => {
            let source = aplix_store::SessionStore::open_in(
                &aplix_store::sessions_root(),
                &workspace,
                id.trim_end_matches(".jsonl"),
            )
            .with_context(|| format!("cannot fork session `{id}`"))?;
            aplix_store::SessionStore::fork(&source).context("cannot fork session")?
        }
        (_, _, true) => {
            match aplix_store::SessionStore::last(&workspace).context("cannot read sessions")? {
                Some(session) => session,
                None => aplix_store::SessionStore::create(&workspace)
                    .context("cannot create session")?,
            }
        }
        _ => aplix_store::SessionStore::create(&workspace).context("cannot create session")?,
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

    let provider: aplix_proto::SharedProvider = match args.provider.as_str() {
        "mock" => {
            let path = std::env::var("APLIX_MOCK_SCRIPT")
                .context("--provider mock needs APLIX_MOCK_SCRIPT=/path/to/script.json")?;
            let script = aplix_proto::MockProvider::from_file(std::path::Path::new(&path))
                .map_err(anyhow::Error::msg)?;
            std::sync::Arc::new(script)
        }
        "fixture" => {
            let path = std::env::var("APLIX_FIXTURE")
                .context("--provider fixture needs APLIX_FIXTURE=/path/to/fixture.json")?;
            std::sync::Arc::new(
                aplix_proto::FixtureProvider::from_file(std::path::Path::new(&path))
                    .map_err(anyhow::Error::msg)?,
            )
        }
        other => {
            let protocol = aplix_proto::Protocol::parse(other).with_context(|| {
                format!(
                    "unknown provider `{other}` (openai, openai-resp, anthropic, gemini, ollama, mock, fixture)"
                )
            })?;
            let provider = aplix_proto::GenaiProvider::from_env(
                protocol,
                model.clone(),
                args.base_url.clone(),
            )
            .map_err(anyhow::Error::msg)?;
            let provider = if std::env::var_os("APLIX_NO_CACHE").is_some() {
                provider.without_cache()
            } else {
                provider
            };
            std::sync::Arc::new(provider)
        }
    };

    let provider: aplix_proto::SharedProvider =
        if std::env::var_os("APLIX_ESTIMATE_TOKENS").is_some() {
            std::sync::Arc::new(aplix_proto::EstimatingProvider::new(provider))
        } else {
            provider
        };

    let provider: aplix_proto::SharedProvider = match std::env::var("APLIX_RECORD_FIXTURE") {
        Ok(path) if !path.trim().is_empty() => {
            std::sync::Arc::new(aplix_proto::RecordingProvider::new(
                provider,
                PathBuf::from(path),
                args.provider.clone(),
            ))
        }
        _ => provider,
    };

    let registry = if std::env::var_os("APLIX_NO_REDUCE").is_some() {
        aplix_tools::Registry::without_reducers()
    } else {
        aplix_tools::Registry::new()
    };
    let mut engine = aplix_engine::Engine::new(
        provider,
        registry,
        aplix_engine::Policy::for_workspace(mode, &workspace),
        session,
        workspace,
        aplix_proto::ModelRef {
            provider: args.provider.clone(),
            model,
        },
    )?;
    engine.harness = harness;
    engine.compact_at = compact_at;

    eprintln!("[session {session_id}]");
    Ok(Setup { engine })
}

/// Session file for `--resume`-style commands, without opening an engine.
pub fn session_path(workspace: &Path, id: &str) -> PathBuf {
    aplix_store::sessions_root()
        .join(aplix_store::project_hash(workspace))
        .join(format!("{id}.jsonl"))
}
