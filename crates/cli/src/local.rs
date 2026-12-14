use anyhow::{Context, bail};
use aplix_daemon::{Client, ServerHandle};
use serde_json::json;

use crate::args::Args;
use crate::{attach, headless};

/// Default path for `aplix` and `aplix -p`: the daemon is the only entry point.
/// If none is running, one is started in-process, so a second client can attach
/// while the run is live.
pub async fn run(args: &Args) -> anyhow::Result<u8> {
    let (client, _server) = ensure_daemon().await?;
    let cwd = std::env::current_dir().context("cannot read the current directory")?;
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

    let created = client
        .call(
            "session.create",
            json!({
                "cwd": cwd,
                "mode": args.mode,
                "provider": args.provider,
                "model": model,
                "base_url": args.base_url,
                "harness": args.harness,
                "compact_at": args.compact_at,
                "resume": args.resume,
                "fork": args.fork,
                "continue": args.continue_,
            }),
        )
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?;
    let id = created["id"]
        .as_str()
        .context("the daemon did not return a session id")?
        .to_string();
    eprintln!("[session {id}]");

    let attached = client
        .call("session.attach", json!({ "id": id }))
        .await
        .map_err(|error| anyhow::anyhow!(error.message))?;
    if !attached["lease"].as_bool().unwrap_or(false) {
        bail!("session {id} is already driven by another client (use `aplix attach`)");
    }

    match &args.prompt {
        Some(prompt) => headless::run(&client, args.json, &id, prompt).await,
        None => attach::run_with(client, id).await,
    }
}

async fn ensure_daemon() -> anyhow::Result<(Client, Option<ServerHandle>)> {
    let socket = aplix_store::data_dir().join("daemon.sock");
    if let Ok(client) = Client::connect(&socket).await {
        return Ok((client, None));
    }
    let config = aplix_daemon::Config::from_env().context("cannot configure the daemon")?;
    // Losing the race to another daemon is fine: connect to it instead.
    let server = aplix_daemon::serve(config).await.ok();
    let client = Client::connect(&socket).await.with_context(|| {
        format!(
            "cannot connect to the daemon at {} (start `aplix serve`)",
            socket.display()
        )
    })?;
    Ok((client, server))
}
