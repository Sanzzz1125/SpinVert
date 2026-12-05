//! Only files the user actually dropped (or pasted) may be converted. The
//! webview can ask for any path, so Rust records drops from the native event
//! and refuses everything else.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Plenty for real use; bounded so a long session cannot grow forever.
const MAX_GRANTS: usize = 50_000;

#[derive(Default)]
pub struct Grants(Mutex<HashSet<PathBuf>>);

impl Grants {
    pub fn add<'a>(&self, paths: impl IntoIterator<Item = &'a PathBuf>) {
        let mut set = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if set.len() > MAX_GRANTS {
            set.clear();
        }
        for p in paths {
            set.insert(normalize(p));
        }
    }

    pub fn allows(&self, path: &Path) -> bool {
        let set = self.0.lock().unwrap_or_else(|e| e.into_inner());
        set.contains(&normalize(path))
    }
}

/// Canonical form when the file exists (resolves symlinks and `..`), so the
/// same file is recognised however its path is spelled.
fn normalize(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grants_only_dropped_paths() {
        let dir = std::env::temp_dir().join(format!("spinvert-grants-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        std::fs::write(&a, b"x").unwrap();
        let grants = Grants::default();
        assert!(!grants.allows(&a));
        grants.add([&a]);
        assert!(grants.allows(&a));
        assert!(grants.allows(&dir.join("..").join(dir.file_name().unwrap()).join("a.png")));
        assert!(!grants.allows(&dir.join("b.png")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
