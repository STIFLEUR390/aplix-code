use std::sync::Arc;

use anyhow::{Context, bail};
use aplix_engine::{Engine, Mode, Policy};
use aplix_proto::{MockProvider, ModelRef, OpenAiProvider, SharedProvider};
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

    let provider: SharedProvider = match args.provider.as_str() {
        "mock" => {
            let path = std::env::var("APLIX_MOCK_SCRIPT")
                .context("--provider mock needs APLIX_MOCK_SCRIPT=/path/to/script.json")?;
            let script =
                MockProvider::from_file(std::path::Path::new(&path)).map_err(anyhow::Error::msg)?;
            Arc::new(script)
        }
        "openai" => Arc::new(
            OpenAiProvider::from_env(args.base_url.clone())
                .context("APLIX_API_KEY is required for the openai provider")?,
        ),
        other => bail!("unknown provider `{other}` (openai, mock)"),
    };

    let model = args
        .model
        .clone()
        .or_else(|| std::env::var("APLIX_MODEL").ok())
        .unwrap_or_else(|| {
            if args.provider == "mock" {
                "mock".into()
            } else {
                "gpt-4o-mini".into()
            }
        });

    let engine = Engine::new(
        provider,
        Registry::new(),
        Policy::load(mode),
        session,
        workspace.clone(),
        ModelRef {
            provider: args.provider.clone(),
            model,
        },
    )?;

    eprintln!("[session {session_id}]");
    Ok(Setup { engine })
}
