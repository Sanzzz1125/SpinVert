//! Small JSON files in the app data folder.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use serde::{Serialize, de::DeserializeOwned};

static DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn set_dir(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let _ = DIR.set(dir);
}

fn path(name: &str) -> Option<PathBuf> {
    DIR.get().map(|d| d.join(name))
}

pub fn load<T: DeserializeOwned + Default>(name: &str) -> T {
    path(name)
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Write atomically (temp file + rename) so a crash never leaves half a file.
pub fn save<T: Serialize>(name: &str, value: &T) {
    let Some(p) = path(name) else { return };
    let tmp = p.with_extension("tmp");
    if let Ok(bytes) = serde_json::to_vec_pretty(value)
        && std::fs::write(&tmp, bytes).is_ok()
    {
        let _ = std::fs::rename(&tmp, &p);
    }
}

pub fn exists(p: &Path) -> bool {
    p.exists()
}
