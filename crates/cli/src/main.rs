mod args;
mod attach;
mod headless;
mod serve;
mod setup;
mod trust;
mod tui;
mod verify;

use std::process::ExitCode;

use args::{Args, Command};
use clap::Parser;

#[tokio::main]
async fn main() -> ExitCode {
    let args = Args::parse();
    init_tracing();
    match run(args).await {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("aplix: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> anyhow::Result<u8> {
    match args.command {
        Some(Command::Serve) => serve::run().await,
        Some(Command::Attach { session }) => attach::run(session).await,
        Some(Command::Trust) => trust::run(),
        Some(Command::Verify { session, all }) => verify::run(session, all),
        None => {
            let mut setup = setup::build(&args)?;
            match args.prompt.clone() {
                Some(prompt) => headless::run(&mut setup.engine, args.json, &prompt).await,
                None => tui::run(&mut setup.engine).await,
            }
        }
    }
}

fn init_tracing() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}
