//! Project trust by fingerprint.
//!
//! Nothing executable from a repository (project rules, hooks, plugin config)
//! is used before an explicit `aplix trust`. The trust is stored per
//! fingerprint, not per path: moving a checkout asks again.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::paths;

/// Files whose content can change how the agent behaves.
const WATCHED: &[&str] = &[
    ".aplix/permissions.json",
    ".aplix/mcp.json",
    ".aplix/plugins.json",
    ".aplix/hooks.json",
];

pub fn fingerprint(workspace: &Path) -> String {
    let mut hasher = Sha256::new();
    let mut files = Vec::new();
    for relative in WATCHED {
        files.push(workspace.join(relative));
    }
    for directory in [".aplix/hooks", ".aplix/plugins", ".git/hooks"] {
        let dir = workspace.join(directory);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && !path.to_string_lossy().ends_with(".sample") {
                files.push(path);
            }
        }
    }
    files.sort();
    for path in files {
        let Ok(content) = std::fs::read(&path) else {
            continue;
        };
        hasher.update(path.to_string_lossy().as_bytes());
        hasher.update([0]);
        hasher.update(&content);
        hasher.update([0]);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn store_path() -> PathBuf {
    paths::config_dir().join("trust.json")
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Default)]
struct TrustFile {
    #[serde(default)]
    projects: Vec<Trusted>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Trusted {
    fingerprint: String,
    path: String,
    trusted_at: i64,
}

fn read_store() -> TrustFile {
    std::fs::read_to_string(store_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Record the current fingerprint as trusted.
pub fn trust(workspace: &Path) -> Result<String, std::io::Error> {
    let fingerprint = fingerprint(workspace);
    let mut store = read_store();
    store
        .projects
        .retain(|entry| entry.path != workspace.to_string_lossy());
    store.projects.push(Trusted {
        fingerprint: fingerprint.clone(),
        path: workspace.to_string_lossy().to_string(),
        trusted_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
    });
    if let Some(parent) = store_path().parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(&store)?;
    std::fs::write(store_path(), text)?;
    Ok(fingerprint)
}

/// True only when the repository's current fingerprint is the trusted one.
pub fn is_trusted(workspace: &Path) -> bool {
    let fingerprint = fingerprint(workspace);
    read_store()
        .projects
        .iter()
        .any(|entry| entry.fingerprint == fingerprint && entry.path == workspace.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(temp.path().join(".aplix")).expect("aplix dir");
        temp
    }

    #[test]
    fn the_fingerprint_changes_when_a_watched_file_changes() {
        let temp = workspace();
        let first = fingerprint(temp.path());
        std::fs::write(temp.path().join(".aplix/permissions.json"), "{}").expect("write");
        let second = fingerprint(temp.path());
        assert_ne!(first, second);
        std::fs::write(temp.path().join(".aplix/permissions.json"), "{\"deny\":[]}")
            .expect("write");
        assert_ne!(second, fingerprint(temp.path()));
    }

    #[test]
    fn trust_is_per_fingerprint_and_state_is_isolated() {
        let temp = workspace();
        let _guard =
            crate::test_support::EnvGuard::set("APLIX_CONFIG_DIR", temp.path().join("config"));
        let project = temp.path().join("project");
        std::fs::create_dir_all(project.join(".aplix")).expect("project");
        std::fs::write(project.join(".aplix/permissions.json"), "{}").expect("rules");

        assert!(!is_trusted(&project));
        let trusted = trust(&project).expect("trust");
        assert_eq!(trusted, fingerprint(&project));
        assert!(is_trusted(&project));

        // Changing the rules changes the fingerprint: trust must be asked again.
        std::fs::write(
            project.join(".aplix/permissions.json"),
            "{\"deny\":[\"bash(*)\"]}",
        )
        .expect("rules");
        assert!(!is_trusted(&project));
    }
}
