//! Word, Excel, PowerPoint, ODF and RTF through LibreOffice in headless mode
//! (free, installed separately). Runs one conversion at a time with a private
//! profile so it never touches the user's own LibreOffice settings.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};

use super::{output::Output, process, temp::TempDir};

pub const INSTALL_HINT: &str =
    "this needs LibreOffice (free). Install it from libreoffice.org, then try again";
const TIMEOUT: Duration = Duration::from_secs(240);

/// LibreOffice allows one headless instance per profile.
static LOCK: Mutex<()> = Mutex::new(());

/// The soffice binary, if LibreOffice is installed.
pub fn find() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND.get_or_init(locate).as_deref()
}

fn locate() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        candidates.push("/Applications/LibreOffice.app/Contents/MacOS/soffice".into());
        if let Some(home) = std::env::var_os("HOME") {
            candidates
                .push(Path::new(&home).join("Applications/LibreOffice.app/Contents/MacOS/soffice"));
        }
    }
    #[cfg(windows)]
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(dir) = std::env::var_os(var) {
            candidates.push(Path::new(&dir).join(r"LibreOffice\program\soffice.exe"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        candidates.extend(
            [
                "/usr/bin/soffice",
                "/usr/bin/libreoffice",
                "/usr/local/bin/soffice",
                "/snap/bin/libreoffice",
                "/opt/libreoffice/program/soffice",
            ]
            .map(PathBuf::from),
        );
    }
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    // Finally anything named soffice/libreoffice on PATH.
    let exe = if cfg!(windows) {
        "soffice.exe"
    } else {
        "soffice"
    };
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .flat_map(|d| [d.join(exe), d.join("libreoffice")])
            .find(|p| p.is_file())
    })
}

/// LibreOffice's `--convert-to` argument for a Spinvert target.
fn filter_for(target: &str) -> Option<&'static str> {
    Some(match target {
        "pdf" => "pdf",
        "docx" => "docx:MS Word 2007 XML",
        "xlsx" => "xlsx:Calc MS Excel 2007 XML",
        "pptx" => "pptx:Impress MS PowerPoint 2007 XML",
        "odt" => "odt",
        "rtf" => "rtf",
        "epub" => "epub",
        "html" => "html:XHTML Writer File:UTF8",
        "txt" => "txt:Text (encoded):UTF8",
        _ => return None,
    })
}

pub fn supports(target: &str) -> bool {
    filter_for(target).is_some()
}

/// Convert `input` with LibreOffice and write the result to `out`.
pub fn convert(input: &Path, target: &str, out: &Output) -> Result<()> {
    let produced = convert_to_temp(input, target)?;
    super::temp::move_file(&produced.1, out.path()).context("could not save the result")?;
    Ok(())
}

/// Convert into a scratch directory; returns it (keep it alive) and the file.
pub fn convert_to_temp(input: &Path, target: &str) -> Result<(TempDir, PathBuf)> {
    let soffice = find().ok_or_else(|| anyhow!(INSTALL_HINT))?;
    let filter = filter_for(target).ok_or_else(|| anyhow!("LibreOffice can't make {target}"))?;
    let work = TempDir::new("lo")?;

    let mut cmd = Command::new(soffice);
    cmd.arg(format!(
        "-env:UserInstallation={}",
        file_url(&profile_dir())
    ))
    .args([
        "--headless",
        "--invisible",
        "--norestore",
        "--nolockcheck",
        "--nodefault",
        "--nofirststartwizard",
    ]);
    // PDF -> Word: import into Writer (editable text) instead of Draw.
    if super::kind::ext(input) == "pdf" && target != "pdf" {
        cmd.arg("--infilter=writer_pdf_import");
    }
    cmd.arg("--convert-to")
        .arg(filter)
        .arg("--outdir")
        .arg(work.path())
        .arg(input);

    {
        let _one_at_a_time = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        process::run(&mut cmd, TIMEOUT, "LibreOffice")?;
    }

    let produced = std::fs::read_dir(work.path())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.is_file())
        .ok_or_else(|| anyhow!("LibreOffice could not convert this file"))?;
    if std::fs::metadata(&produced).map_or(0, |m| m.len()) == 0 {
        bail!("LibreOffice produced an empty file");
    }
    Ok((work, produced))
}

/// Spinvert's own LibreOffice profile: first run creates it (slow), later
/// runs reuse it. Kept in the user's cache folder, never in a shared /tmp
/// where another account could plant settings or macros.
fn profile_dir() -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Caches"))
    } else if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
    };
    base.unwrap_or_else(std::env::temp_dir)
        .join("app.spinvert.desktop")
        .join("libreoffice-profile")
}

fn file_url(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let s = s.replace(' ', "%20");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_file_urls() {
        assert_eq!(file_url(Path::new("/tmp/a b")), "file:///tmp/a%20b");
        assert_eq!(file_url(Path::new(r"C:\Temp\x")), "file:///C:/Temp/x");
    }

    /// Runs only where LibreOffice is installed.
    #[test]
    fn converts_html_to_pdf_and_docx_when_available() {
        if find().is_none() {
            eprintln!("LibreOffice not installed; skipping");
            return;
        }
        let dir = TempDir::new("lo-test").unwrap();
        let html = dir.join("doc.html");
        std::fs::write(&html, "<h1>Hello</h1><p>Spinvert test</p>").unwrap();
        for target in ["pdf", "docx", "odt"] {
            let (_work, out) = convert_to_temp(&html, target).unwrap();
            assert_eq!(super::super::kind::ext(&out), target);
        }
    }
}
