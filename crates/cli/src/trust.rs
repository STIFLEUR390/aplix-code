use anyhow::Context;

/// Trust the current repository by fingerprint.
pub fn run() -> anyhow::Result<u8> {
    let workspace = std::env::current_dir().context("cannot read the current directory")?;
    let fingerprint =
        aplix_store::trust::trust(&workspace).context("cannot write the trust store")?;
    println!("{} {}", fingerprint, workspace.display());
    eprintln!("dépôt approuvé ; `.aplix/` et les hooks sont maintenant actifs");
    Ok(0)
}
