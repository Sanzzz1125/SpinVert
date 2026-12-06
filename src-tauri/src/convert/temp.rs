//! Private scratch directories, removed when dropped.

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub struct TempDir(PathBuf);

impl TempDir {
    /// A fresh private folder. Created exclusively with an unpredictable
    /// name, so a folder someone else pre-created in a shared /tmp is never
    /// reused; on Unix only the current user can open it.
    pub fn new(tag: &str) -> std::io::Result<Self> {
        static N: AtomicU64 = AtomicU64::new(0);
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        for attempt in 0..100u64 {
            let n = N.fetch_add(1, Ordering::Relaxed);
            let salt = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(n ^ attempt.rotate_left(17));
            let dir = std::env::temp_dir()
                .join(format!("spinvert-{tag}-{}-{salt:016x}", std::process::id()));
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            match builder.create(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(std::io::Error::other(
            "could not create a private temporary folder",
        ))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Move `from` to `to`, copying when they are on different volumes.
pub fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    std::fs::remove_file(from)
}

/// Largest single entry Spinvert will unpack from a document (DOCX, EPUB...).
/// Real documents are far smaller; this stops "zip bombs" (a tiny file that
/// inflates to many GB) from exhausting memory.
pub const MAX_ENTRY: u64 = 512 << 20;

/// Read at most `MAX_ENTRY` bytes, failing cleanly beyond that.
pub fn read_capped(r: impl std::io::Read) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    r.take(MAX_ENTRY + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_ENTRY {
        return Err(std::io::Error::other(
            "a part of this document is unreasonably large",
        ));
    }
    Ok(buf)
}
