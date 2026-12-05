//! Video and audio through the bundled ffmpeg sidecar. Progress comes from
//! `-progress pipe:1` against the duration ffmpeg itself reports (no ffprobe,
//! which would double the download size).

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
    time::Duration,
};

use anyhow::{Result, anyhow, bail};

use super::{Produced, ProgressFn, kind, output, process};

pub const VIDEO_TARGETS: &[&str] = &["mp4", "mov", "webm", "mkv", "avi", "gif"];
pub const AUDIO_TARGETS: &[&str] = &["mp3", "wav", "m4a", "flac", "ogg", "opus", "aiff"];
pub const VIDEO_TOOLS: &[&str] = &["mute", "extract-audio", "1080p", "720p"];

/// GIF clips are capped so a long video can't become a gigabyte GIF.
const GIF_MAX_SECONDS: f64 = 30.0;

// ---------------------------------------------------------------- locating ffmpeg

static FFMPEG: OnceLock<Option<PathBuf>> = OnceLock::new();

/// The bundled sidecar (next to the app binary), the dev copy in
/// src-tauri/binaries, or ffmpeg on PATH.
pub fn ffmpeg() -> Result<&'static Path> {
    FFMPEG
        .get_or_init(|| {
            let exe = if cfg!(windows) {
                "ffmpeg.exe"
            } else {
                "ffmpeg"
            };
            let mut candidates = Vec::new();
            if let Some(dir) = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf))
            {
                candidates.push(dir.join(exe));
            }
            // Dev builds only: the copy fetched into src-tauri/binaries.
            #[cfg(debug_assertions)]
            {
                let triple = env!("TARGET_TRIPLE");
                let suffix = if cfg!(windows) { ".exe" } else { "" };
                candidates.push(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("binaries")
                        .join(format!("ffmpeg-{triple}{suffix}")),
                );
            }
            if let Some(paths) = std::env::var_os("PATH") {
                candidates.extend(std::env::split_paths(&paths).map(|d| d.join(exe)));
            }
            candidates.into_iter().find(|p| p.is_file())
        })
        .as_deref()
        .ok_or_else(|| anyhow!("the video engine (ffmpeg) is missing from this install"))
}

/// Encoders this ffmpeg build offers, so we can fall back gracefully.
fn encoders() -> &'static HashSet<String> {
    static ENC: OnceLock<HashSet<String>> = OnceLock::new();
    ENC.get_or_init(|| {
        let Ok(bin) = ffmpeg() else {
            return HashSet::new();
        };
        let mut cmd = Command::new(bin);
        cmd.args(["-hide_banner", "-encoders"]);
        process::run(&mut cmd, Duration::from_secs(20), "ffmpeg")
            .map(|f| {
                f.stdout
                    .lines()
                    .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// Filters this ffmpeg build offers (zscale/tonemap are optional in static builds).
fn filters() -> &'static HashSet<String> {
    static F: OnceLock<HashSet<String>> = OnceLock::new();
    F.get_or_init(|| {
        let Ok(bin) = ffmpeg() else {
            return HashSet::new();
        };
        let mut cmd = Command::new(bin);
        cmd.args(["-hide_banner", "-filters"]);
        process::run(&mut cmd, Duration::from_secs(20), "ffmpeg")
            .map(|f| {
                f.stdout
                    .lines()
                    .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// HDR -> SDR so iPhone videos don't look washed out after re-encoding.
fn tonemap(p: &Probe) -> Option<&'static str> {
    (p.hdr && filters().contains("zscale") && filters().contains("tonemap")).then_some(
        "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p",
    )
}

/// Tone-mapping (if needed) followed by `extra`, as one -vf chain.
fn video_filter(p: &Probe, extra: Option<String>) -> Option<String> {
    match (tonemap(p), extra) {
        (Some(t), Some(e)) => Some(format!("{t},{e}")),
        (Some(t), None) => Some(t.to_string()),
        (None, e) => e,
    }
}

/// Re-wrap without re-encoding when the streams already fit the container:
/// seconds instead of minutes, no quality loss, HDR kept.
pub fn copy_plan(input: &Path, target: &str, p: &Probe) -> Option<Vec<String>> {
    if !p.has_video || kind::ext(input) == target {
        return None;
    }
    let audio_ok = !p.has_audio || matches!(p.audio_codec.as_str(), "aac" | "mp3" | "alac");
    match target {
        "mp4" | "mov" if matches!(p.video_codec.as_str(), "h264" | "hevc") && audio_ok => {
            let mut a = s(&[
                "-map",
                "0:v:0",
                "-map",
                "0:a?",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
            ]);
            if p.video_codec == "hevc" {
                // Apple players need the hvc1 tag for HEVC.
                a.extend(s(&["-tag:v", "hvc1"]));
            }
            Some(a)
        }
        "mkv"
            if matches!(
                p.video_codec.as_str(),
                "h264" | "hevc" | "vp9" | "av1" | "mpeg4"
            ) =>
        {
            Some(s(&["-map", "0:v", "-map", "0:a?", "-c", "copy"]))
        }
        _ => None,
    }
}

fn has(encoder: &str) -> bool {
    encoders().contains(encoder)
}

fn first_available<'a>(options: &[&'a str]) -> &'a str {
    options
        .iter()
        .copied()
        .find(|e| has(e))
        .unwrap_or(options[options.len() - 1])
}

// ---------------------------------------------------------------- probing

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Probe {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub has_video: bool,
    pub has_audio: bool,
    pub audio_codec: String,
    /// Album art embedded in an audio file.
    pub has_cover: bool,
    /// First video codec, e.g. "h264", "hevc".
    pub video_codec: String,
    /// HDR (PQ or HLG) video, as iPhones record by default.
    pub hdr: bool,
    /// Bits per second of the whole file, when ffmpeg reports it.
    pub bitrate: u64,
}

pub fn probe(input: &Path) -> Result<Probe> {
    let mut cmd = Command::new(ffmpeg()?);
    cmd.arg("-hide_banner")
        .arg("-i")
        .arg(input)
        .args(["-t", "0", "-f", "null", "-"]);
    let out = process::run(&mut cmd, Duration::from_secs(60), "ffmpeg")?;
    let p = parse_probe(&out.stderr);
    if !p.has_video && !p.has_audio {
        bail!("no audio or video found in this file");
    }
    Ok(p)
}

/// Parse the stream summary ffmpeg prints for its input.
pub fn parse_probe(stderr: &str) -> Probe {
    let mut p = Probe::default();
    let mut rotated = false;
    for line in stderr.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("Duration: ") {
            let t = rest.split(',').next().unwrap_or("");
            p.duration = parse_clock(t).unwrap_or(0.0);
            if let Some(br) = rest.split("bitrate: ").nth(1) {
                p.bitrate = br
                    .trim_end_matches(" kb/s")
                    .trim()
                    .parse::<u64>()
                    .unwrap_or(0)
                    * 1000;
            }
        } else if l.starts_with("Stream #0") && l.contains(": Video: ") && !p.has_video {
            // Cover art in audio files is reported as a video stream too.
            if l.contains("attached pic") {
                p.has_cover = true;
                continue;
            }
            p.has_video = true;
            p.video_codec = l
                .split(": Video: ")
                .nth(1)
                .and_then(|r| r.split([' ', ',']).next())
                .unwrap_or("")
                .to_string();
            p.hdr = l.contains("smpte2084") || l.contains("arib-std-b67");
            for part in l.split([',', ' ']) {
                if let Some((w, h)) = part.split_once('x')
                    && let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>())
                    && w > 0
                    && h > 0
                {
                    p.width = w;
                    p.height = h;
                    break;
                }
            }
        } else if l.starts_with("Stream #0") && l.contains(": Audio: ") && !p.has_audio {
            p.has_audio = true;
            p.audio_codec = l
                .split(": Audio: ")
                .nth(1)
                .and_then(|r| r.split([' ', ',']).next())
                .unwrap_or("")
                .to_string();
        } else if l.contains("rotation of -90") || l.contains("rotation of 90") {
            rotated = true;
        }
    }
    if rotated {
        std::mem::swap(&mut p.width, &mut p.height);
    }
    p
}

fn parse_clock(t: &str) -> Option<f64> {
    let mut parts = t.trim().split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + s)
}

// ---------------------------------------------------------------- running

/// Run ffmpeg writing to `out`, streaming progress as a percentage.
pub fn run_ffmpeg(
    input: &Path,
    args: &[String],
    out: &Path,
    duration: f64,
    progress: ProgressFn,
) -> Result<()> {
    let mut cmd = Command::new(ffmpeg()?);
    cmd.args(["-hide_banner", "-nostdin", "-y", "-i"])
        .arg(input)
        .args(args)
        .args(["-progress", "pipe:1", "-nostats"])
        .arg(out);
    // Generous: slow machines and long files. Never less than 10 minutes.
    let timeout = Duration::from_secs_f64((duration * 20.0).max(600.0));
    let total = 1000u32;
    process::run_streaming(&mut cmd, timeout, "ffmpeg", |line| {
        if let Some(us) = line
            .strip_prefix("out_time_us=")
            .or_else(|| line.strip_prefix("out_time_ms="))
            && let Ok(us) = us.trim().parse::<f64>()
            && duration > 0.0
        {
            let done = ((us / 1e6 / duration) * f64::from(total)).clamp(0.0, 999.0) as u32;
            progress(done, total, "percent");
        }
    })?;
    progress(total, total, "percent");
    Ok(())
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn h264_args(crf: u8) -> Vec<String> {
    match first_available(&["libx264", "h264_videotoolbox", "h264_mf", "mpeg4"]) {
        "libx264" => s(&[
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            &crf.to_string(),
            "-pix_fmt",
            "yuv420p",
        ]),
        // Hardware encoders take a quality/bitrate instead of CRF.
        "h264_videotoolbox" => s(&[
            "-c:v",
            "h264_videotoolbox",
            "-q:v",
            &(100 - u32::from(crf) * 2).to_string(),
            "-pix_fmt",
            "yuv420p",
        ]),
        "h264_mf" => s(&["-c:v", "h264_mf", "-quality", "70", "-pix_fmt", "yuv420p"]),
        _ => s(&["-c:v", "mpeg4", "-q:v", "4"]),
    }
}

fn aac_args(kbps: u32) -> Vec<String> {
    s(&["-c:a", "aac", "-b:a", &format!("{kbps}k")])
}

/// Scale so the SHORT side is at most `short` px: portrait stays portrait,
/// never upscales, dimensions stay even.
pub fn scale_filter(p: &Probe, short: u32) -> Option<String> {
    let (w, h) = (p.width, p.height);
    if w == 0 || h == 0 || w.min(h) <= short {
        return None;
    }
    Some(if w >= h {
        format!("scale=-2:{short}:flags=lanczos")
    } else {
        format!("scale={short}:-2:flags=lanczos")
    })
}

/// Arguments for a target (format or video tool), and the output extension.
pub fn plan(input: &Path, target: &str, p: &Probe) -> Result<(Vec<String>, String, &'static str)> {
    let in_ext = kind::ext(input);
    let video = p.has_video;
    let mut a: Vec<String> = Vec::new();
    let (ext, suffix): (String, &'static str) = match target {
        "mp4" | "mov" if video => {
            if let Some(f) = video_filter(p, None) {
                a.extend(s(&["-vf", &f]));
            }
            a.extend(h264_args(23));
            a.extend(aac_args(160));
            a.extend(s(&["-movflags", "+faststart"]));
            (target.into(), "_converted")
        }
        "webm" if video => {
            if has("libvpx-vp9") {
                a.extend(s(&[
                    "-c:v",
                    "libvpx-vp9",
                    "-crf",
                    "33",
                    "-b:v",
                    "0",
                    "-row-mt",
                    "1",
                    "-deadline",
                    "good",
                    "-cpu-used",
                    "4",
                ]));
            } else {
                a.extend(s(&["-c:v", "libvpx", "-crf", "10", "-b:v", "2M"]));
            }
            a.extend(s(&[
                "-c:a",
                first_available(&["libopus", "libvorbis"]),
                "-b:a",
                "128k",
            ]));
            ("webm".into(), "_converted")
        }
        "mkv" if video => {
            if let Some(f) = video_filter(p, None) {
                a.extend(s(&["-vf", &f]));
            }
            a.extend(h264_args(23));
            a.extend(aac_args(160));
            ("mkv".into(), "_converted")
        }
        "avi" if video => {
            a.extend(s(&["-c:v", "mpeg4", "-q:v", "4", "-vtag", "xvid"]));
            a.extend(s(&[
                "-c:a",
                first_available(&["libmp3lame", "aac"]),
                "-q:a",
                "4",
            ]));
            ("avi".into(), "_converted")
        }
        "gif" if video => {
            a.extend(s(&[
                "-t",
                &GIF_MAX_SECONDS.to_string(),
                "-vf",
                "fps=12,scale=480:-2:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4",
                "-loop",
                "0",
                "-an",
            ]));
            ("gif".into(), "_converted")
        }
        "mute" if video => {
            a.extend(s(&["-map", "0:v", "-c", "copy", "-an"]));
            (in_ext.clone(), "_muted")
        }
        "1080p" | "720p" if video => {
            let short = if target == "1080p" { 1080 } else { 720 };
            if let Some(f) = video_filter(p, scale_filter(p, short)) {
                a.extend(s(&["-vf", &f]));
            }
            a.extend(h264_args(23));
            if p.has_audio {
                a.extend(aac_args(160));
            }
            a.extend(s(&["-movflags", "+faststart"]));
            ("mp4".into(), if short == 1080 { "_1080p" } else { "_720p" })
        }
        "extract-audio" if p.has_audio => {
            a.push("-vn".into());
            // AAC tracks (most phone videos) copy straight into M4A: instant, lossless.
            if p.audio_codec == "aac" {
                a.extend(s(&["-c:a", "copy"]));
                ("m4a".into(), "_audio")
            } else {
                a.extend(s(&[
                    "-c:a",
                    first_available(&["libmp3lame", "aac"]),
                    "-q:a",
                    "2",
                ]));
                ("mp3".into(), "_audio")
            }
        }
        t if AUDIO_TARGETS.contains(&t) && p.has_audio => {
            // Keep song tags, and album art where the format can hold it.
            if p.has_cover && matches!(t, "mp3" | "m4a" | "flac") {
                a.extend(s(&[
                    "-map",
                    "0:a:0",
                    "-map",
                    "0:v:0",
                    "-c:v",
                    "copy",
                    "-disposition:v:0",
                    "attached_pic",
                ]));
            } else {
                a.push("-vn".into());
            }
            a.extend(s(&["-map_metadata", "0"]));
            if t == "mp3" {
                a.extend(s(&["-id3v2_version", "3"]));
            }
            match t {
                "mp3" => a.extend(s(&["-c:a", first_available(&["libmp3lame"]), "-q:a", "2"])),
                "wav" => a.extend(s(&["-c:a", "pcm_s16le"])),
                "aiff" => a.extend(s(&["-c:a", "pcm_s16be"])),
                "flac" => a.extend(s(&["-c:a", "flac"])),
                "m4a" => a.extend(aac_args(192)),
                "opus" => a.extend(s(&["-c:a", "libopus", "-b:a", "128k"])),
                "ogg" if has("libvorbis") => a.extend(s(&["-c:a", "libvorbis", "-q:a", "5"])),
                "ogg" => a.extend(s(&["-c:a", "libopus", "-b:a", "128k"])),
                _ => unreachable!(),
            }
            (t.into(), "_converted")
        }
        "extract-audio" => bail!("this video has no sound"),
        t if VIDEO_TARGETS.contains(&t) || VIDEO_TOOLS.contains(&t) => {
            bail!("this file has no video")
        }
        t => bail!("can't make {} from .{in_ext} files", t.to_uppercase()),
    };
    Ok((a, ext, suffix))
}

/// Convert a video or audio file.
pub fn convert(input: &Path, target: &str, progress: ProgressFn) -> Result<Produced> {
    let p = probe(input)?;
    let (args, ext, suffix) = plan(input, target, &p)?;
    let out = output::reserve(input, None, suffix, &ext)?;
    let clip = if target == "gif" {
        p.duration.min(GIF_MAX_SECONDS)
    } else {
        p.duration
    };
    // Try a lossless re-wrap first; re-encode only if that fails.
    let copied = copy_plan(input, target, &p)
        .is_some_and(|copy| run_ffmpeg(input, &copy, out.path(), clip, progress).is_ok());
    if !copied {
        run_ffmpeg(input, &args, out.path(), clip, progress)?;
    }
    let note = (target == "gif" && p.duration > GIF_MAX_SECONDS)
        .then(|| format!("GIF of the first {GIF_MAX_SECONDS:.0} s"));
    Ok(Produced {
        outputs: vec![out.keep()],
        pages: 0,
        note,
    })
}

pub fn is_target(t: &str) -> bool {
    VIDEO_TARGETS.contains(&t) || AUDIO_TARGETS.contains(&t) || VIDEO_TOOLS.contains(&t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'clip.mov':
  Duration: 00:01:02.50, start: 0.000000, bitrate: 8123 kb/s
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709), 1920x1080, 7990 kb/s, 29.97 fps
      Side data:
        displaymatrix: rotation of -90.00 degrees
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 44100 Hz, stereo, fltp, 128 kb/s";

    #[test]
    fn parses_ffmpeg_stream_summary() {
        let p = parse_probe(SAMPLE);
        assert!((p.duration - 62.5).abs() < 1e-9);
        assert_eq!(
            (p.width, p.height),
            (1080, 1920),
            "rotation swaps to portrait"
        );
        assert!(p.has_video && p.has_audio);
        assert_eq!(p.audio_codec, "aac");
        assert_eq!(p.bitrate, 8_123_000);
        assert_eq!(p.video_codec, "h264");
        assert!(!p.hdr);
        let hdr = parse_probe(
            "  Stream #0:0: Video: hevc (Main 10) (hvc1 / 0x31637668), yuv420p10le(tv, bt2020nc/bt2020/arib-std-b67), 3840x2160",
        );
        assert!(hdr.hdr && hdr.video_codec == "hevc");
        // MOV (H.264 + AAC) -> MP4 is a lossless re-wrap; MP4 -> MP4 is not.
        assert!(copy_plan(Path::new("/x/a.mov"), "mp4", &p).is_some());
        assert!(copy_plan(Path::new("/x/a.mp4"), "mp4", &p).is_none());
        assert!(copy_plan(Path::new("/x/a.mov"), "webm", &p).is_none());
        let tagged = copy_plan(
            Path::new("/x/a.mov"),
            "mp4",
            &Probe {
                video_codec: "hevc".into(),
                ..p.clone()
            },
        )
        .unwrap();
        assert!(tagged.contains(&"hvc1".to_string()));
    }

    #[test]
    fn ignores_cover_art_as_video() {
        let p = parse_probe(
            "  Duration: 00:03:00.00, start: 0.0, bitrate: 320 kb/s\n  Stream #0:0: Audio: mp3, 44100 Hz, stereo, fltp, 320 kb/s\n  Stream #0:1: Video: mjpeg (Baseline), yuvj420p, 600x600, 90k tbr (attached pic)",
        );
        assert!(p.has_audio && !p.has_video && p.has_cover);
        let (args, _, _) = plan(Path::new("/x/song.flac"), "mp3", &p).unwrap();
        assert!(
            args.windows(2)
                .any(|w| w == ["-disposition:v:0", "attached_pic"]),
            "keeps cover: {args:?}"
        );
        let (args, _, _) = plan(Path::new("/x/song.flac"), "ogg", &p).unwrap();
        assert!(args.contains(&"-vn".to_string()));
    }

    #[test]
    fn scaling_keeps_orientation_and_never_upscales() {
        let land = Probe {
            width: 3840,
            height: 2160,
            ..Default::default()
        };
        let port = Probe {
            width: 1080,
            height: 1920,
            ..Default::default()
        };
        let small = Probe {
            width: 640,
            height: 360,
            ..Default::default()
        };
        assert_eq!(
            scale_filter(&land, 1080).unwrap(),
            "scale=-2:1080:flags=lanczos"
        );
        assert_eq!(
            scale_filter(&port, 720).unwrap(),
            "scale=720:-2:flags=lanczos"
        );
        assert_eq!(scale_filter(&port, 1080), None);
        assert_eq!(scale_filter(&small, 720), None);
    }

    #[test]
    fn plans_names_and_extensions() {
        let v = Probe {
            duration: 10.0,
            width: 1920,
            height: 1080,
            has_video: true,
            has_audio: true,
            audio_codec: "aac".into(),
            has_cover: false,
            bitrate: 0,
            ..Default::default()
        };
        let input = Path::new("/x/clip.mov");
        assert_eq!(plan(input, "mute", &v).unwrap().1, "mov");
        let (_, ext, suffix) = plan(input, "extract-audio", &v).unwrap();
        assert_eq!((ext.as_str(), suffix), ("m4a", "_audio"));
        assert_eq!(plan(input, "720p", &v).unwrap().2, "_720p");
        let audio_only = Probe {
            has_audio: true,
            audio_codec: "mp3".into(),
            ..Default::default()
        };
        assert!(plan(Path::new("/x/a.mp3"), "mp4", &audio_only).is_err());
        assert_eq!(
            plan(Path::new("/x/a.mp3"), "flac", &audio_only).unwrap().1,
            "flac"
        );
    }

    /// Needs the real ffmpeg. Run with `cargo test -- --ignored`.
    #[test]
    #[ignore = "runs the bundled ffmpeg"]
    fn encodes_a_generated_clip_to_every_format() {
        let dir = super::super::temp::TempDir::new("media-test").unwrap();
        let src = dir.join("clip.mp4");
        let mut cmd = Command::new(ffmpeg().unwrap());
        cmd.args([
            "-hide_banner",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=15:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-shortest",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
        ])
        .arg(&src);
        process::run(&mut cmd, Duration::from_secs(60), "ffmpeg").unwrap();
        let noop = |_: u32, _: u32, _: &'static str| {};
        for t in VIDEO_TARGETS.iter().chain(AUDIO_TARGETS).chain(VIDEO_TOOLS) {
            let made = convert(&src, t, &noop).unwrap_or_else(|e| panic!("{t}: {e}"));
            assert!(made.outputs[0].metadata().unwrap().len() > 0, "{t}");
        }
    }
}
