use anyhow::Context;

pub async fn run() -> anyhow::Result<u8> {
    let config = aplix_daemon::Config::from_env().context("cannot configure the daemon")?;
    let handle = aplix_daemon::serve(config)
        .await
        .context("cannot bind the daemon socket")?;
    eprintln!(
        "daemon prêt : {}\ntoken : {}",
        handle.socket.display(),
        handle.token
    );
    tokio::signal::ctrl_c().await?;
    handle.shutdown().await;
    Ok(0)
}
