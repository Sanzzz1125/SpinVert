//! AI models are not bundled (that would make the installer ~300 MB). Each is
//! downloaded the first time a feature needs it, after the user agrees in the
//! UI, then verified by SHA-256. This is Spinvert's only network access
//! besides the updater.

use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::ipc::Channel;

use crate::convert::Progress;

#[derive(Debug)]
pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

pub const WHISPER: Model = Model {
    id: "whisper-small",
    label: "Speech recognition (Whisper small)",
    file: "ggml-small-q5_1.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin",
    sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
    bytes: 190_085_487,
};

/// Optional, more accurate speech model (Settings > Transcription > Accurate).
pub const WHISPER_TURBO: Model = Model {
    id: "whisper-large-v3-turbo",
    label: "Speech recognition, accurate (Whisper large-v3-turbo)",
    file: "ggml-large-v3-turbo-q5_0.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
    sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
    bytes: 574_041_195,
};

/// The speech model the user picked in the tray.
pub fn speech_model() -> &'static Model {
    if super::settings::get().accurate_speech {
        &WHISPER_TURBO
    } else {
        &WHISPER
    }
}

pub const VAD: Model = Model {
    id: "silero-vad",
    label: "Voice detection (Silero VAD)",
    file: "ggml-silero-v6.2.0.bin",
    url: "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v6.2.0.bin",
    sha256: "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
    bytes: 885_098,
};

pub const REALESR: Model = Model {
    id: "realesr-general-x4v3",
    label: "Upscaler (Real-ESRGAN General)",
    file: "realesr-general-x4v3.onnx",
    url: "https://huggingface.co/tamnvcc/Real-ESRGAN-General-x4v3_float/resolve/main/onnx/model.onnx",
    sha256: "83adcbbe5f96dc323c839abef6ca540e719bbdbd4c1bc91ffc7526f83073bedf",
    bytes: 4_876_654,
};

/// Background removal for Windows/Linux (macOS uses Apple Vision).
pub const ISNET: Model = Model {
    id: "isnet-general-use",
    label: "Background remover (ISNet)",
    file: "isnet-general-use.onnx",
    url: "https://huggingface.co/x-Liola-x/isnet-general-use-onnx/resolve/main/isnet-general-use.onnx",
    sha256: "4c56bbc21588459dda11efba5a4a8ee163969da109ae170fb1988c1c2ea4a90a",
    bytes: 176_213_804,
};

#[cfg(test)]
pub const ALL: &[&Model] = &[&WHISPER, &WHISPER_TURBO, &VAD, &REALESR, &ISNET];

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Models live in the app's data folder (set once at startup).
pub fn set_dir(dir: PathBuf) {
    let _ = DIR.set(dir);
}

pub fn path(m: &Model) -> PathBuf {
    DIR.get()
        .cloned()
        .unwrap_or_else(|| std::env::temp_dir().join("spinvert-models"))
        .join(m.file)
}

pub fn installed(m: &Model) -> bool {
    std::fs::metadata(path(m)).is_ok_and(|md| md.len() == m.bytes)
}

/// Models a target needs.
pub fn required_for(target: &str) -> Vec<&'static Model> {
    match target {
        t if t.starts_with("transcribe:") => vec![speech_model(), &VAD],
        "upscale-2x" | "upscale-4x" => vec![&REALESR],
        t if t.starts_with("remove-bg") && !cfg!(target_os = "macos") => vec![&ISNET],
        _ => Vec::new(),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Missing {
    pub id: &'static str,
    pub label: &'static str,
    pub bytes: u64,
}

/// What still has to be downloaded before `format` can run.
#[tauri::command]
pub fn missing_models(format: String) -> Vec<Missing> {
    required_for(&format)
        .into_iter()
        .filter(|m| !installed(m))
        .map(|m| Missing {
            id: m.id,
            label: m.label,
            bytes: m.bytes,
        })
        .collect()
}

/// Download everything `format` needs. Called only after the user agreed.
#[tauri::command]
pub async fn download_models(format: String, on_progress: Channel<Progress>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let todo: Vec<&Model> = required_for(&format)
            .into_iter()
            .filter(|m| !installed(m))
            .collect();
        let total: u64 = todo.iter().map(|m| m.bytes).sum();
        let mut done_before = 0u64;
        for m in todo {
            download(m, &|got| {
                let done = done_before + got;
                // Report in KB so the numbers fit in u32.
                let _ = on_progress.send(Progress {
                    done: (done / 1024) as u32,
                    total: (total / 1024) as u32,
                    unit: "percent",
                });
            })?;
            done_before += m.bytes;
        }
        Ok::<(), anyhow::Error>(())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("Download failed: {e}"))
}

/// One download at a time; a second caller waits and then finds it installed.
static DOWNLOADING: Mutex<()> = Mutex::new(());

pub fn download(m: &Model, progress: &dyn Fn(u64)) -> Result<()> {
    let _one = DOWNLOADING.lock().unwrap_or_else(|e| e.into_inner());
    if installed(m) {
        return Ok(());
    }
    let dest = path(m);
    std::fs::create_dir_all(dest.parent().ok_or_else(|| anyhow!("bad model path"))?)?;
    let part = dest.with_extension("part");

    let mut response = ureq::get(m.url)
        .call()
        .with_context(|| format!("could not reach {}", host(m.url)))?;
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(m.bytes + 1)
        .reader();
    let mut file = std::fs::File::create(&part)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut got = 0u64;
    let mut last_report = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .context("the download was interrupted")?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n])?;
        got += n as u64;
        if got - last_report >= 512 * 1024 {
            last_report = got;
            progress(got);
        }
    }
    file.sync_all()?;
    drop(file);
    progress(got);

    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if digest != m.sha256 || got != m.bytes {
        let _ = std::fs::remove_file(&part);
        bail!("the downloaded {} was damaged, please try again", m.label);
    }
    std::fs::rename(&part, &dest)?;
    Ok(())
}

fn host(url: &str) -> &str {
    url.split('/').nth(2).unwrap_or(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcription_needs_whisper_and_vad() {
        let ids: Vec<_> = required_for("transcribe:srt")
            .iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, ["whisper-small", "silero-vad"]);
        assert!(required_for("png").is_empty());
    }

    #[test]
    fn hashes_are_well_formed() {
        for m in ALL {
            assert_eq!(m.sha256.len(), 64, "{}", m.id);
            assert!(m.url.starts_with("https://"), "{}", m.id);
        }
    }
}
