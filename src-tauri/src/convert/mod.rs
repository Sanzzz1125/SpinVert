//! The conversion pipeline. `convert_batch` validates grants, then converts
//! every file on a worker pool off the main thread, streaming progress.
//!
//! Dispatch order in `convert_one` (later phases slot in where marked):
//! transcribe -> compress -> video/audio -> office -> data/docs -> tools ->
//! image encode (PDF input -> one image per page).

pub mod image;
pub mod kind;
pub mod output;
pub mod pdf;
pub mod pool;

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
            let results = pool::par_map(paths, pool::workers(paths.len()), |path| {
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
    match (kind, target) {
        // Image encode.
        (Kind::Image, t) if image::is_target(t) => {
            let img = image::open(input)?;
            let out = output::reserve(input, None, "_converted", image::ext_for(t))?;
            image::encode(&img, t, &out)?;
            Ok(Produced::one(out.keep()))
        }
        (Kind::Image, "pdf") => pdf::from_images(&[input.to_path_buf()], progress),
        // PDF input -> one image per page.
        (Kind::Pdf, t) if image::is_target(t) => pdf::to_images(input, t, progress),
        _ => bail!(unsupported(input, target)),
    }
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
}
