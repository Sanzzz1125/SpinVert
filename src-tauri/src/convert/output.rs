//! Output naming. Originals are never touched: results go next to them as
//! `name_converted.ext`, then `name_converted 2.ext`, ... never overwriting.

use std::{
    fs::{File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::RwLock,
};

/// Settings > Save to Downloads. None = next to the original.
static DEFAULT_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

pub fn set_default_dir(dir: Option<PathBuf>) {
    *DEFAULT_DIR.write().unwrap_or_else(|e| e.into_inner()) = dir;
}

/// A reserved output file. Created empty and exclusively, so parallel workers
/// can never pick the same name. Deleted on drop unless `keep()` is called.
pub struct Output {
    path: PathBuf,
    keep: bool,
}

impl Output {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The conversion succeeded: keep the file and return its path.
    pub fn keep(mut self) -> PathBuf {
        self.keep = true;
        std::mem::take(&mut self.path)
    }

    /// Open for writing (truncates the reserved empty file).
    pub fn create(&self) -> io::Result<File> {
        File::create(&self.path)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if !self.keep && !self.path.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Reserve `<dir>/<stem><suffix>.<ext>`, or `<stem><suffix> N.<ext>` if taken.
/// `dir` defaults to the input's folder.
pub fn reserve(input: &Path, dir: Option<&Path>, suffix: &str, ext: &str) -> io::Result<Output> {
    let dir = dir
        .map(Path::to_path_buf)
        .or_else(|| {
            DEFAULT_DIR
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        })
        .or_else(|| input.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    reserve_named(&dir, &format!("{stem}{suffix}"), ext)
}

/// Reserve `<dir>/<base>.<ext>`, or `<base> N.<ext>` if taken.
pub fn reserve_named(dir: &Path, base: &str, ext: &str) -> io::Result<Output> {
    for n in 1..10_000 {
        let name = if n == 1 {
            format!("{base}.{ext}")
        } else {
            format!("{base} {n}.{ext}")
        };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(Output { path, keep: false }),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("too many files with the same name"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("spinvert-out-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn numbers_names_and_never_overwrites() {
        let dir = tmp("names");
        let input = dir.join("photo.heic");
        std::fs::write(&input, b"original").unwrap();
        let a = reserve(&input, None, "_converted", "jpg").unwrap().keep();
        let b = reserve(&input, None, "_converted", "jpg").unwrap().keep();
        assert_eq!(a.file_name().unwrap(), "photo_converted.jpg");
        assert_eq!(b.file_name().unwrap(), "photo_converted 2.jpg");
        assert_eq!(std::fs::read(&input).unwrap(), b"original");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unkept_outputs_are_removed() {
        let dir = tmp("drop");
        let input = dir.join("a.png");
        let path = {
            let out = reserve(&input, None, "_converted", "jpg").unwrap();
            out.path().to_path_buf()
        };
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
