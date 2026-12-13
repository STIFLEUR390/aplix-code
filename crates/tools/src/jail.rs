//! Path jail. Every file operation goes through here.
//!
//! This is a component-wise check on canonical paths, not a string prefix test:
//! symlinks and `..` must be resolved before comparing.

use std::path::{Component, Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum JailError {
    #[error("empty path")]
    Empty,
    #[error("absolute paths are not allowed: {0}")]
    Absolute(String),
    #[error("windows separators are not allowed: {0}")]
    WindowsSeparator(String),
    #[error("path escapes the workspace: {0}")]
    Escape(String),
    #[error("writing inside .git is not allowed: {0}")]
    GitWrite(String),
    #[error("path not found: {0}")]
    NotFound(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub struct Jail {
    root: PathBuf,
}

impl Jail {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, JailError> {
        let root = root.as_ref().canonicalize()?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve (`write == false`) or prepare a write (`write == true`).
    pub fn resolve(&self, user: &str, write: bool) -> Result<PathBuf, JailError> {
        if user.trim().is_empty() {
            return Err(JailError::Empty);
        }
        if user.contains('\\') {
            return Err(JailError::WindowsSeparator(user.to_string()));
        }
        let candidate = Path::new(user);
        if candidate.is_absolute() {
            return Err(JailError::Absolute(user.to_string()));
        }
        // `..` is rejected outright: joining then canonicalizing is not enough,
        // because a missing intermediate directory cannot be canonicalized and
        // `..` would survive as a literal component.
        if candidate.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err(JailError::Escape(user.to_string()));
        }
        let joined = self.root.join(candidate);

        let resolved = if joined.exists() {
            joined.canonicalize()?
        } else if write {
            // Canonicalize the nearest ancestor that actually exists, then
            // append the remaining components. `sub/../../x` has a missing
            // parent, so existence alone is not enough.
            let mut ancestor = joined.as_path();
            let mut tail = Vec::new();
            loop {
                if let Ok(mut resolved) = ancestor.canonicalize() {
                    for part in tail.into_iter().rev() {
                        resolved.push(part);
                    }
                    break resolved;
                }
                match ancestor.parent() {
                    Some(parent) => {
                        if let Some(name) = ancestor.file_name() {
                            tail.push(name.to_os_string());
                        }
                        ancestor = parent;
                    }
                    None => return Err(JailError::NotFound(user.to_string())),
                }
            }
        } else {
            return Err(JailError::NotFound(user.to_string()));
        };

        self.verify(&resolved, user)?;
        if write && has_git_component(&resolved) {
            return Err(JailError::GitWrite(user.to_string()));
        }
        Ok(resolved)
    }

    /// Re-check after creation: a symlink could have appeared between resolve
    /// and open (TOCTOU).
    pub fn verify(&self, resolved: &Path, user: &str) -> Result<(), JailError> {
        if resolved
            .components()
            .any(|component| matches!(component, Component::ParentDir))
            || !(resolved == self.root || resolved.starts_with(&self.root))
        {
            return Err(JailError::Escape(user.to_string()));
        }
        Ok(())
    }
}

fn has_git_component(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::Normal(name) if name == ".git"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jail() -> (tempfile::TempDir, Jail) {
        let temp = tempfile::tempdir().expect("tempdir");
        let jail = Jail::new(temp.path()).expect("jail");
        (temp, jail)
    }

    #[test]
    fn accepts_a_relative_path_inside() {
        let (temp, jail) = jail();
        std::fs::write(temp.path().join("a.txt"), "x").expect("write");
        let resolved = jail.resolve("a.txt", false).expect("resolve");
        assert_eq!(
            resolved,
            temp.path().canonicalize().expect("canonical").join("a.txt")
        );
    }

    #[test]
    fn rejects_parent_traversal() {
        let (_temp, jail) = jail();
        // A missing target is reported as not found, an existing outside target
        // as an escape; both are rejections.
        assert!(jail.resolve("../x", false).is_err());
        assert!(matches!(
            jail.resolve("sub/../../x", true),
            Err(JailError::Escape(_))
        ));
    }

    #[test]
    fn rejects_absolute_paths() {
        let (_temp, jail) = jail();
        assert!(matches!(
            jail.resolve("/etc/passwd", false),
            Err(JailError::Absolute(_))
        ));
    }

    #[test]
    fn rejects_windows_separators() {
        let (_temp, jail) = jail();
        assert!(matches!(
            jail.resolve("..\\..\\etc\\passwd", false),
            Err(JailError::WindowsSeparator(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escaping_the_workspace() {
        let (temp, jail) = jail();
        let outside = tempfile::tempdir().expect("outside");
        std::fs::write(outside.path().join("secret"), "s").expect("write");
        std::os::unix::fs::symlink(outside.path(), temp.path().join("link")).expect("symlink");
        assert!(matches!(
            jail.resolve("link/secret", false),
            Err(JailError::Escape(_))
        ));
    }

    #[test]
    fn allows_new_nested_files_but_not_in_git() {
        let (temp, jail) = jail();
        let resolved = jail.resolve("src/deep/new.rs", true).expect("resolve");
        assert!(resolved.starts_with(temp.path().canonicalize().expect("canonical")));
        assert!(matches!(
            jail.resolve(".git/hooks/pre-commit", true),
            Err(JailError::GitWrite(_))
        ));
    }
}
