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
pub struct Grants {
    dropped: Mutex<HashSet<PathBuf>>,
    /// Files currently being dragged over the window: readable for size
    /// estimates only, never convertible until they are dropped.
    hovering: Mutex<HashSet<PathBuf>>,
}

impl Grants {
    pub fn set_hovering<'a>(&self, paths: impl IntoIterator<Item = &'a PathBuf>) {
        let mut set = self.hovering.lock().unwrap_or_else(|e| e.into_inner());
        set.clear();
        set.extend(paths.into_iter().map(|p| normalize(p)));
    }

    /// May Spinvert read this file to estimate sizes?
    pub fn allows_reading(&self, path: &Path) -> bool {
        let p = normalize(path);
        self.hovering
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&p)
            || self.allows(path)
    }

    pub fn add<'a>(&self, paths: impl IntoIterator<Item = &'a PathBuf>) {
        let mut set = self.dropped.lock().unwrap_or_else(|e| e.into_inner());
        if set.len() > MAX_GRANTS {
            set.clear();
        }
        for p in paths {
            set.insert(normalize(p));
        }
    }

    pub fn allows(&self, path: &Path) -> bool {
        let set = self.dropped.lock().unwrap_or_else(|e| e.into_inner());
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
        let c = dir.join("c.png");
        grants.set_hovering([&c]);
        assert!(grants.allows_reading(&c) && !grants.allows(&c));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
