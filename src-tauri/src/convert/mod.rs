//! The conversion pipeline. `convert_batch` validates grants, then converts
//! every file on a worker pool off the main thread, streaming progress.
//!
//! Dispatch order in `convert_one` (later phases slot in where marked):
//! transcribe -> compress -> video/audio -> office -> data/docs -> tools ->
//! image encode (PDF input -> one image per page).

pub mod compress;
pub mod data;
pub mod docs;
pub mod image;
pub mod kind;
pub mod media;
pub mod office;
pub mod output;
pub mod pdf;
pub mod pool;
pub mod process;
pub mod temp;

use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use serde::Serialize;
use tauri::{State, ipc::Channel};

use crate::state::grants::Grants;
use kind::Kind;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: u32,
    pub total: u32,
    /// "file", "page" or "percent".
    pub unit: &'static str,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchResult {
    pub outputs: Vec<String>,
    pub errors: Vec<FileError>,
    pub pages: u32,
    pub bytes_before: u64,
    pub bytes_after: u64,
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct FileError {
    pub path: String,
    pub message: String,
}

/// What one conversion produced.
pub struct Produced {
    pub outputs: Vec<PathBuf>,
    pub pages: u32,
    pub note: Option<String>,
}

impl Produced {
    pub fn one(path: PathBuf) -> Self {
        Self {
            outputs: vec![path],
            pages: 0,
            note: None,
        }
    }
}

/// Progress callback: (done, total, unit).
pub type ProgressFn<'a> = &'a (dyn Fn(u32, u32, &'static str) + Sync);

#[tauri::command]
pub async fn convert_batch(
    grants: State<'_, Grants>,
    paths: Vec<String>,
    format: String,
    on_progress: Channel<Progress>,
) -> Result<BatchResult, String> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    if paths.is_empty() {
        return Err("No files to convert".into());
    }
    if let Some(p) = paths.iter().find(|p| !grants.allows(p)) {
        return Err(format!(
            "Spinvert only converts files you drop on it ({})",
            display_name(p)
        ));
    }
    tauri::async_runtime::spawn_blocking(move || {
        run_batch(&paths, &format, &|p| {
            let _ = on_progress.send(p);
        })
    })
    .await
    .map_err(|e| format!("Conversion stopped unexpectedly: {e}"))
}

/// Live size estimates for the compress ring, streamed per level.
#[tauri::command]
pub async fn compress_estimate(
    grants: State<'_, Grants>,
    paths: Vec<String>,
    token: u64,
    on_estimate: Channel<compress::Estimate>,
) -> Result<(), String> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    if paths.iter().any(|p| !grants.allows_reading(p)) {
        return Err("not allowed".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        compress::estimate(&paths, token, &|e| {
            let _ = on_estimate.send(e);
        })
    })
    .await
    .map_err(|e| e.to_string())
}

/// Sends at most ~30 progress events per second, plus always the last one.
struct Reporter<'a> {
    send: &'a (dyn Fn(Progress) + Sync),
    last: Mutex<Option<Instant>>,
}

impl Reporter<'_> {
    const MIN_GAP: Duration = Duration::from_millis(33);

    fn report(&self, done: u32, total: u32, unit: &'static str) {
        let now = Instant::now();
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if done < total && last.is_some_and(|t| now - t < Self::MIN_GAP) {
            return;
        }
        *last = Some(now);
        drop(last);
        (self.send)(Progress { done, total, unit });
    }
}

pub fn run_batch(paths: &[PathBuf], format: &str, send: &(dyn Fn(Progress) + Sync)) -> BatchResult {
    let reporter = Reporter {
        send,
        last: Mutex::new(None),
    };
    let mut result = BatchResult {
        bytes_before: paths.iter().map(|p| image::file_size(p)).sum(),
        ..Default::default()
    };

    let outcomes: Vec<(PathBuf, Result<Produced>)> =
        if format == "pdf" && paths.len() > 1 && paths.iter().all(|p| kind::of(p) == Kind::Image) {
            // Several photos dropped on PDF -> ONE merged document.
            let report = |d, t, u| reporter.report(d, t, u);
            let merged = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                pdf::from_images(paths, &report)
            }))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("internal error while making the PDF")));
            vec![(paths[0].clone(), merged)]
        } else {
            let single = paths.len() == 1;
            let total = paths.len() as u32;
            let done = AtomicU32::new(0);
            // ffmpeg is multi-threaded already: two at a time keeps the Mac responsive.
            let media = paths
                .iter()
                .any(|p| matches!(kind::of(p), Kind::Video | Kind::Audio));
            let workers = if media {
                pool::workers(paths.len()).min(2)
            } else {
                pool::workers(paths.len())
            };
            let results = pool::par_map(paths, workers, |path| {
                let inner = |d, t, u| {
                    if single {
                        reporter.report(d, t, u);
                    }
                };
                let r = convert_one(path, format, &inner);
                if !single {
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    reporter.report(n, total, "file");
                }
                r
            });
            paths.iter().cloned().zip(results).collect()
        };

    for (path, outcome) in outcomes {
        match outcome {
            Ok(made) => {
                result.pages += made.pages;
                if result.note.is_none() {
                    result.note = made.note;
                }
                result.outputs.extend(
                    made.outputs
                        .into_iter()
                        .map(|p| p.to_string_lossy().into_owned()),
                );
            }
            Err(e) => result.errors.push(FileError {
                path: path.to_string_lossy().into_owned(),
                message: format!("{}: {}", display_name(&path), first_line(&e)),
            }),
        }
    }
    result.bytes_after = result
        .outputs
        .iter()
        .map(|p| image::file_size(Path::new(p)))
        .sum();
    result
}

/// Convert one file to `target`.
pub fn convert_one(input: &Path, target: &str, progress: ProgressFn) -> Result<Produced> {
    if !input.is_file() {
        bail!("not a file (folders are not supported yet)");
    }
    let kind = kind::of(input);
    let spreadsheet = is_spreadsheet(input);
    let table_target = matches!(
        target,
        "csv" | "tsv" | "json" | "yaml" | "xml" | "sql" | "xlsx"
    );
    let one = |suffix: &str, ext: &str, f: &dyn Fn(&output::Output) -> Result<()>| {
        let out = output::reserve(input, None, suffix, ext)?;
        f(&out)?;
        Ok(Produced::one(out.keep()))
    };

    // Compress levels come first: they apply to every kind.
    if let Some(level) = compress::Level::parse(target) {
        return compress::run(input, level, progress);
    }

    match (kind, target) {
        // ---- video and audio (ffmpeg)
        (Kind::Video | Kind::Audio, t) if media::is_target(t) => media::convert(input, t, progress),
        // ---- photos
        (Kind::Image, t) if image::is_target(t) => {
            let img = image::open(input)?;
            one("_converted", image::ext_for(t), &|out| {
                image::encode(&img, t, out)
            })
        }
        (Kind::Image, "pdf") => pdf::from_images(&[input.to_path_buf()], progress),
        // ---- PDF -> one image per page, or its text / an editable document
        (Kind::Pdf, t) if image::is_target(t) => pdf::to_images(input, t, progress),
        (Kind::Pdf, t) if docs::is_target(t) && t != "pdf" => {
            one("_converted", t, &|out| docs::convert(input, t, out))
        }
        // ---- spreadsheets: tables natively; xlsx/pdf with LibreOffice when present
        (Kind::Office, "xlsx") if spreadsheet && office::find().is_some() => {
            one("_converted", "xlsx", &|out| {
                office::convert(input, "xlsx", out)
            })
        }
        (Kind::Office, t)
            if spreadsheet && (table_target || matches!(t, "md" | "html" | "txt")) =>
        {
            one("_converted", t, &|out| data::convert(input, t, out))
        }
        // ---- Word / PowerPoint / ODF -> documents
        (Kind::Office, t) if docs::is_target(t) => {
            one("_converted", t, &|out| docs::convert(input, t, out))
        }
        // ---- data files
        (Kind::Data, t) if data::TARGETS.contains(&t) => {
            one("_converted", t, &|out| data::convert(input, t, out))
        }
        (Kind::Data, t) if office::supports(t) => {
            one("_converted", t, &|out| table_document(input, t, out))
        }
        // ---- Markdown tables are data too
        (Kind::Doc, t) if table_target && data::reads(input) => {
            one("_converted", t, &|out| data::convert(input, t, out))
        }
        (Kind::Doc, t) if docs::is_target(t) => {
            one("_converted", t, &|out| docs::convert(input, t, out))
        }
        _ => bail!(unsupported(input, target)),
    }
}

fn is_spreadsheet(path: &Path) -> bool {
    matches!(
        kind::ext(path).as_str(),
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" | "numbers"
    )
}

/// Data file -> PDF/Word/...: render the table as HTML, then LibreOffice.
fn table_document(input: &Path, target: &str, out: &output::Output) -> Result<()> {
    let table = data::read(input)?;
    let dir = temp::TempDir::new("table")?;
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "table".into());
    let html = dir.join(format!("{stem}.html"));
    let staged = output::reserve_named(dir.path(), &stem, "html")?;
    data::write(&table, "html", &stem, &staged)?;
    temp::move_file(&staged.keep(), &html)?;
    office::convert(&html, target, out)
}

fn unsupported(input: &Path, target: &str) -> String {
    let ext = kind::ext(input);
    let from = if ext.is_empty() {
        "this file".to_string()
    } else {
        format!(".{ext} files")
    };
    format!("can't turn {from} into {}", target.to_uppercase())
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// The outermost error with its first cause, kept short for the UI.
fn first_line(e: &anyhow::Error) -> String {
    let mut chain = e.chain();
    let head = chain.next().map(|c| c.to_string()).unwrap_or_default();
    match chain.next() {
        Some(cause) if !head.contains(&cause.to_string()) => format!("{head} ({cause})"),
        _ => head,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("spinvert-batch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn batch_converts_good_files_and_reports_bad_ones() {
        let d = dir("mixed");
        let good = d.join("good.png");
        ::image::RgbImage::from_pixel(20, 10, ::image::Rgb([1, 2, 3]))
            .save(&good)
            .unwrap();
        let bad = d.join("bad.png");
        std::fs::write(&bad, b"definitely not a png").unwrap();
        let song = d.join("song.mp3");
        std::fs::write(&song, b"id3").unwrap();

        let events = Mutex::new(Vec::new());
        let r = run_batch(&[good.clone(), bad, song], "webp", &|p| {
            events.lock().unwrap().push(p)
        });
        assert_eq!(r.outputs.len(), 1);
        assert!(r.outputs[0].ends_with("good_converted.webp"));
        assert_eq!(r.errors.len(), 2);
        assert!(
            r.errors
                .iter()
                .any(|e| e.message.starts_with("song.mp3: can't turn .mp3"))
        );
        assert!(r.bytes_after > 0);
        let last = events.lock().unwrap().last().cloned().unwrap();
        assert_eq!((last.done, last.total, last.unit), (3, 3, "file"));
        assert_eq!(
            std::fs::read_dir(&d).unwrap().count(),
            4,
            "bad files leave no output"
        );
        std::fs::remove_dir_all(d).unwrap();
    }

    fn noop(_: u32, _: u32, _: &'static str) {}

    #[test]
    fn data_chain_csv_to_excel_to_json() {
        let d = dir("data-chain");
        let csv = d.join("people.csv");
        std::fs::write(&csv, "name,age\nAnn,31\nBo,7\n").unwrap();
        let xlsx = convert_one(&csv, "xlsx", &noop).unwrap().outputs.remove(0);
        let json = convert_one(&xlsx, "json", &noop).unwrap().outputs.remove(0);
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(json).unwrap()).unwrap();
        assert_eq!(v[1]["name"], "Bo");
        assert_eq!(v[1]["age"], 7);
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Markdown -> Word -> PDF -> text, through LibreOffice when installed.
    #[test]
    fn document_chain_when_libreoffice_is_installed() {
        if office::find().is_none() {
            eprintln!("LibreOffice not installed; skipping");
            return;
        }
        let d = dir("doc-chain");
        let md = d.join("notes.md");
        std::fs::write(&md, "# Spinvert\n\nOffline **file** conversion.\n").unwrap();
        let docx = convert_one(&md, "docx", &noop).unwrap().outputs.remove(0);
        assert!(docx.ends_with("notes_converted.docx"));
        let pdf = convert_one(&docx, "pdf", &noop).unwrap().outputs.remove(0);
        let txt = convert_one(&pdf, "txt", &noop).unwrap().outputs.remove(0);
        let text = std::fs::read_to_string(txt).unwrap();
        assert!(text.contains("Offline file conversion"), "{text}");
        let back_md = convert_one(&docx, "md", &noop).unwrap().outputs.remove(0);
        assert!(
            std::fs::read_to_string(back_md)
                .unwrap()
                .contains("Spinvert")
        );
        std::fs::remove_dir_all(d).unwrap();
    }
}
