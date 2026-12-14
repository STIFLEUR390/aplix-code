use std::path::{Path, PathBuf};

use anyhow::Context;

/// Verify the local hash chain of one session, the last one, or every session.
pub fn run(session: Option<String>, all: bool) -> anyhow::Result<u8> {
    let workspace = std::env::current_dir().context("cannot read the current directory")?;
    let targets = if all {
        all_sessions()?
    } else if let Some(id) = session {
        vec![crate::setup::session_path(
            &workspace,
            id.trim_end_matches(".jsonl"),
        )]
    } else {
        let last = aplix_store::SessionStore::last(&workspace)
            .context("cannot read sessions")?
            .context("no session for this project")?;
        vec![last.path().to_path_buf()]
    };

    let mut bad = 0;
    for path in targets {
        let report = aplix_store::session::verify(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("session");
        if report.chained {
            match report.first_broken {
                None => println!("ok    {name} ({} événements chaînés)", report.events),
                Some(seq) => {
                    println!("cassé {name} (à partir de l'événement {seq})");
                    bad += 1;
                }
            }
        } else {
            println!("sans  {name} (session sans chaîne de hash)");
        }
    }
    Ok(if bad == 0 { 0 } else { 1 })
}

fn all_sessions() -> anyhow::Result<Vec<PathBuf>> {
    let root = aplix_store::sessions_root();
    let mut paths = Vec::new();
    collect(&root, &mut paths)?;
    paths.sort();
    Ok(paths)
}

fn collect(dir: &Path, paths: &mut Vec<PathBuf>) -> anyhow::Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, paths)?;
        } else if path.extension().is_some_and(|ext| ext == "jsonl") {
            paths.push(path);
        }
    }
    Ok(())
}
