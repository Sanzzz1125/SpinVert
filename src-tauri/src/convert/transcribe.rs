//! Speech to text, fully offline: ffmpeg decodes any audio/video to 16 kHz
//! mono, whisper.cpp (Metal on Apple silicon) transcribes with its built-in
//! Silero voice detection skipping silence and music, language auto-detected.
//! Output: SRT/VTT subtitles or TXT/MD transcripts with [mm:ss] stamps.

use std::{
    fmt::Write as _,
    path::Path,
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI32, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use super::{Produced, ProgressFn, media, output, process, temp::TempDir};
use crate::state::models;

pub const TARGETS: &[&str] = &[
    "transcribe:srt",
    "transcribe:vtt",
    "transcribe:txt",
    "transcribe:md",
];

/// Subtitle rules: at most 2 lines of 42 characters, at most 7 seconds.
const LINE: usize = 42;
const CUE_CHARS: usize = LINE * 2;
const CUE_SECONDS: f64 = 7.0;
/// Transcript paragraphs break on pauses longer than this, or when long.
const PARAGRAPH_GAP: f64 = 2.0;
const PARAGRAPH_SECONDS: f64 = 45.0;

pub fn is_target(t: &str) -> bool {
    TARGETS.contains(&t)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

pub fn run(input: &Path, target: &str, progress: ProgressFn) -> Result<Produced> {
    for m in models::required_for(target) {
        if !models::installed(m) {
            bail!("the speech model isn't downloaded yet");
        }
    }
    let samples = decode(input)?;
    progress(50, 1000, "percent");
    let segments = recognize(&samples, &|p| progress(50 + p * 95 / 10, 1000, "percent"))?;
    if segments.is_empty() {
        bail!("no speech found");
    }

    let format = target.trim_start_matches("transcribe:");
    let title = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (text, suffix) = match format {
        "srt" => (srt(&cues(&segments)), ""),
        "vtt" => (vtt(&cues(&segments)), ""),
        "txt" => (transcript(&segments, None), "_transcript"),
        "md" => (transcript(&segments, Some(&title)), "_transcript"),
        other => bail!("unknown transcript format {other}"),
    };
    // Subtitles are named after the video so players pick them up.
    let out = output::reserve(input, None, suffix, format)?;
    std::fs::write(out.path(), text)?;
    progress(1000, 1000, "percent");
    Ok(Produced::one(out.keep()))
}

/// Any audio/video -> 16 kHz mono f32 samples, via the bundled ffmpeg.
fn decode(input: &Path) -> Result<Vec<f32>> {
    let dir = TempDir::new("audio")?;
    let raw = dir.join("audio.f32");
    let mut cmd = Command::new(media::ffmpeg()?);
    cmd.args(["-hide_banner", "-nostdin", "-y", "-i"])
        .arg(input)
        .args(["-vn", "-ac", "1", "-ar", "16000", "-f", "f32le"])
        .arg(&raw);
    process::run(&mut cmd, Duration::from_secs(3600), "ffmpeg")
        .context("could not read the audio")?;
    let bytes = std::fs::read(&raw)?;
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect())
}

/// The Whisper model stays loaded after first use; one transcription at a time.
/// The loaded model and which one it is; swapped if the user changes the
/// Standard/Accurate setting, otherwise kept warm between files.
static CTX: Mutex<Option<(&'static str, WhisperContext)>> = Mutex::new(None);

/// Free the speech model before the app exits: Metal (Apple GPU) aborts at
/// process exit if a model is still loaded.
pub fn unload() {
    *CTX.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn with_context<R>(f: impl FnOnce(&WhisperContext) -> Result<R>) -> Result<R> {
    let model = models::speech_model();
    let mut guard = CTX.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_none_or(|(id, _)| *id != model.id) {
        let path = models::path(model);
        let ctx = WhisperContext::new_with_params(
            path.to_str()
                .ok_or_else(|| anyhow!("model path is not UTF-8"))?,
            WhisperContextParameters::default(),
        )
        .map_err(|e| anyhow!("could not load the speech model ({e})"))?;
        *guard = Some((model.id, ctx));
    }
    let (_, ctx) = guard.as_ref().expect("just loaded");
    f(ctx)
}

/// `progress` gets 0..=100.
fn recognize(samples: &[f32], progress: &(dyn Fn(u32) + Sync)) -> Result<Vec<Segment>> {
    with_context(|ctx| recognize_with(ctx, samples, progress))
}

fn recognize_with(
    ctx: &WhisperContext,
    samples: &[f32],
    progress: &(dyn Fn(u32) + Sync),
) -> Result<Vec<Segment>> {
    let mut state = ctx.create_state().map_err(|e| anyhow!("{e}"))?;

    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_language(Some("auto"));
    params.set_n_threads(
        std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .min(8) as i32,
    );
    params.set_translate(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_special(false);
    params.set_print_timestamps(false);
    params.set_suppress_blank(true);
    // Short, word-aligned segments make good subtitle cues.
    params.set_token_timestamps(true);
    params.set_max_len(CUE_CHARS as i32);
    params.set_split_on_word(true);
    let vad = models::path(&models::VAD);
    if let Some(vad) = vad.to_str() {
        // Order matters: whisper-rs requires the model path before enabling VAD.
        params.set_vad_model_path(Some(vad));
        params.enable_vad(true);
    }
    // whisper.cpp reports progress from its own thread; a scoped poller
    // forwards it, so no borrowed callback has to outlive this function.
    let pct = Arc::new(AtomicI32::new(0));
    let sink = pct.clone();
    params.set_progress_callback_safe(move |p: i32| sink.store(p, Ordering::Relaxed));
    let finished = AtomicBool::new(false);
    let result = std::thread::scope(|s| {
        s.spawn(|| {
            let mut last = -1;
            while !finished.load(Ordering::Relaxed) {
                let p = pct.load(Ordering::Relaxed);
                if p != last {
                    last = p;
                    progress(p.clamp(0, 100) as u32);
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        });
        let r = state.full(params, samples);
        finished.store(true, Ordering::Relaxed);
        r
    });
    result.map_err(|e| anyhow!("transcription failed ({e})"))?;

    let mut out = Vec::new();
    for seg in state.as_iter() {
        let text = seg
            .to_str_lossy()
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if text.is_empty() || is_noise(&text) {
            continue;
        }
        out.push(Segment {
            start: seg.start_timestamp() as f64 / 100.0,
            end: seg.end_timestamp() as f64 / 100.0,
            text,
        });
    }
    Ok(out)
}

/// Whisper marks non-speech like "[Music]" or "(applause)".
fn is_noise(text: &str) -> bool {
    let t = text.trim();
    (t.starts_with('[') && t.ends_with(']')) || (t.starts_with('(') && t.ends_with(')'))
}

// ---------------------------------------------------------------- subtitles

/// Merge fragments into sentences, then split anything over 2x42 chars or
/// 7 s (preferring a break after a comma), timing parts by character share.
pub fn cues(segments: &[Segment]) -> Vec<Segment> {
    // 1. Merge into sentences where they still fit one cue.
    let mut merged: Vec<Segment> = Vec::new();
    for s in segments {
        if let Some(last) = merged.last_mut() {
            let ends_sentence = last.text.ends_with(['.', '!', '?', '…']);
            let fits = last.text.len() + 1 + s.text.len() <= CUE_CHARS
                && s.end - last.start <= CUE_SECONDS;
            if !ends_sentence && fits && s.start - last.end < 1.0 {
                last.text.push(' ');
                last.text.push_str(&s.text);
                last.end = s.end;
                continue;
            }
        }
        merged.push(s.clone());
    }

    // 2. Split what is too long.
    let mut out = Vec::new();
    for s in merged {
        let dur = (s.end - s.start).max(0.01);
        let parts = (s.text.len().div_ceil(CUE_CHARS))
            .max((dur / CUE_SECONDS).ceil() as usize)
            .max(1);
        if parts == 1 {
            out.push(s);
            continue;
        }
        let words: Vec<&str> = s.text.split_whitespace().collect();
        let target = s.text.len() / parts;
        let mut chunks: Vec<String> = Vec::new();
        let mut cur = String::new();
        for (i, w) in words.iter().enumerate() {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(w);
            let remaining_chunks = parts - chunks.len() - 1;
            let at_comma = w.ends_with([',', ';', ':']) && cur.len() * 10 >= target * 6;
            // Run a little past the target to reach punctuation, never past a cue.
            let next = words.get(i + 1).map_or(0, |n| n.len() + 1);
            let full = cur.len() >= target + 12 || cur.len() + next > CUE_CHARS;
            if remaining_chunks > 0 && (at_comma || full) {
                chunks.push(std::mem::take(&mut cur));
            }
        }
        if !cur.is_empty() {
            chunks.push(cur);
        }
        let total: usize = chunks.iter().map(String::len).sum::<usize>().max(1);
        let mut t = s.start;
        for c in chunks {
            let len = dur * c.len() as f64 / total as f64;
            out.push(Segment {
                start: t,
                end: t + len,
                text: c,
            });
            t += len;
        }
    }
    out
}

/// Two balanced lines when longer than one line.
pub fn wrap(text: &str) -> String {
    if text.len() <= LINE {
        return text.to_string();
    }
    let mid = text.len() / 2;
    let split = text
        .match_indices(' ')
        .map(|(i, _)| i)
        .min_by_key(|&i| i.abs_diff(mid))
        .unwrap_or(mid);
    format!("{}\n{}", text[..split].trim(), text[split..].trim())
}

fn clock(t: f64, sep: char) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}{sep}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

pub fn srt(cues: &[Segment]) -> String {
    let mut s = String::new();
    for (i, c) in cues.iter().enumerate() {
        let _ = write!(
            s,
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            clock(c.start, ','),
            clock(c.end, ','),
            wrap(&c.text)
        );
    }
    s
}

pub fn vtt(cues: &[Segment]) -> String {
    let mut s = String::from("WEBVTT\n\n");
    for c in cues {
        let _ = write!(
            s,
            "{} --> {}\n{}\n\n",
            clock(c.start, '.'),
            clock(c.end, '.'),
            wrap(&c.text)
        );
    }
    s
}

fn stamp(t: f64) -> String {
    let s = t.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Paragraphs with [mm:ss] stamps. Markdown gets a title and bold stamps.
pub fn transcript(segments: &[Segment], md_title: Option<&str>) -> String {
    let mut paragraphs: Vec<(f64, String)> = Vec::new();
    let mut last_end = f64::NEG_INFINITY;
    for s in segments {
        let new_para = paragraphs.last().is_none_or(|(start, _)| {
            s.start - last_end > PARAGRAPH_GAP || s.end - start > PARAGRAPH_SECONDS
        });
        if new_para {
            paragraphs.push((s.start, s.text.clone()));
        } else if let Some((_, text)) = paragraphs.last_mut() {
            text.push(' ');
            text.push_str(&s.text);
        }
        last_end = s.end;
    }
    let mut out = String::new();
    if let Some(title) = md_title {
        let _ = write!(out, "# {title}\n\n");
    }
    for (start, text) in paragraphs {
        if md_title.is_some() {
            let _ = write!(out, "**[{}]** {text}\n\n", stamp(start));
        } else {
            let _ = write!(out, "[{}] {text}\n\n", stamp(start));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start: f64, end: f64, text: &str) -> Segment {
        Segment {
            start,
            end,
            text: text.into(),
        }
    }

    #[test]
    fn merges_fragments_into_sentences() {
        let c = cues(&[
            seg(0.0, 1.0, "Hello there"),
            seg(1.0, 2.0, "my friend."),
            seg(2.5, 3.0, "Next."),
        ]);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].text, "Hello there my friend.");
    }

    #[test]
    fn splits_long_cues_by_length_and_time() {
        let long = "This sentence is far too long for a single subtitle cue, so it must be split into parts that read well.";
        let c = cues(&[seg(0.0, 12.0, long)]);
        assert!(c.len() >= 2);
        for cue in &c {
            assert!(cue.text.len() <= CUE_CHARS, "{}", cue.text);
            assert!(cue.end - cue.start <= CUE_SECONDS + 1e-9);
        }
        assert!(c[0].text.ends_with(','), "prefers the comma: {}", c[0].text);
        assert!((c.last().unwrap().end - 12.0).abs() < 1e-9);
    }

    #[test]
    fn wraps_into_two_balanced_lines() {
        let w = wrap("one two three four five six seven eight nine ten");
        let lines: Vec<_> = w.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l.len() <= LINE));
    }

    #[test]
    fn formats_srt_and_vtt() {
        let c = [seg(61.5, 63.25, "Hi.")];
        assert_eq!(srt(&c), "1\n00:01:01,500 --> 00:01:03,250\nHi.\n\n");
        assert!(vtt(&c).starts_with("WEBVTT\n\n00:01:01.500 --> 00:01:03.250\nHi."));
    }

    #[test]
    fn transcript_breaks_paragraphs_on_pauses() {
        let t = transcript(
            &[
                seg(0.0, 2.0, "A."),
                seg(2.2, 3.0, "B."),
                seg(10.0, 11.0, "C."),
            ],
            None,
        );
        assert_eq!(t, "[00:00] A. B.\n\n[00:10] C.\n\n");
        let md = transcript(&[seg(3700.0, 3701.0, "Late.")], Some("talk"));
        assert_eq!(md, "# talk\n\n**[1:01:40]** Late.\n\n");
    }

    #[test]
    fn drops_noise_markers() {
        assert!(is_noise("[Music]"));
        assert!(is_noise("(applause)"));
        assert!(!is_noise("Thanks (really)."));
    }

    /// SPINVERT_WAV=<16 kHz mono f32 wav> SPINVERT_MODELS=<models dir>:
    /// runs Whisper + VAD without ffmpeg and prints the segments.
    #[test]
    #[ignore = "needs downloaded models and a sample"]
    fn recognizes_sample_wav() {
        let (Ok(wav), Ok(dir)) = (
            std::env::var("SPINVERT_WAV"),
            std::env::var("SPINVERT_MODELS"),
        ) else {
            return;
        };
        models::set_dir(dir.into());
        let bytes = std::fs::read(wav).unwrap();
        let data = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
        let samples: Vec<f32> = bytes[data..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let segs = recognize(&samples, &|_| {}).unwrap();
        for s in &segs {
            println!("[{:.1}-{:.1}] {}", s.start, s.end, s.text);
        }
        unload();
        assert!(!segs.is_empty());
    }
}
