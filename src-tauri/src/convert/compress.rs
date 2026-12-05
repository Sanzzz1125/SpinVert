//! Compression levels for photos, PDFs, video, audio and Office documents,
//! plus fast size estimates shown on the ring before anything is written.
//! Rule: never hand back a bigger file. If it can't shrink, the original is
//! copied and the note says "Already compact".

use std::{
    io::Write,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::{Context, Result, anyhow, bail};
use image::{DynamicImage, RgbaImage};
use lopdf::{Document, Object};
use serde::Serialize;

use super::{
    Produced, ProgressFn, image as img,
    kind::{self, Kind},
    media, output,
};
use crate::platform::codec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Light,
    Balanced,
    Strong,
    Extreme,
    Half,
    P1080,
    P720,
    Lossless,
}

impl Level {
    pub const ALL: [Level; 8] = [
        Level::Light,
        Level::Balanced,
        Level::Strong,
        Level::Extreme,
        Level::Half,
        Level::P1080,
        Level::P720,
        Level::Lossless,
    ];

    /// "compress" alone (Photo/Video tools) means Balanced.
    pub fn parse(target: &str) -> Option<Level> {
        Some(match target.strip_prefix("compress")? {
            "" | ":balanced" => Level::Balanced,
            ":light" => Level::Light,
            ":strong" => Level::Strong,
            ":extreme" => Level::Extreme,
            ":50" => Level::Half,
            ":1080" => Level::P1080,
            ":720" => Level::P720,
            ":lossless" => Level::Lossless,
            _ => return None,
        })
    }

    pub fn id(self) -> &'static str {
        match self {
            Level::Light => "compress:light",
            Level::Balanced => "compress:balanced",
            Level::Strong => "compress:strong",
            Level::Extreme => "compress:extreme",
            Level::Half => "compress:50",
            Level::P1080 => "compress:1080",
            Level::P720 => "compress:720",
            Level::Lossless => "compress:lossless",
        }
    }

    fn photo_quality(self) -> u8 {
        match self {
            Level::Light => 90,
            Level::Balanced | Level::Half | Level::P720 => 80,
            Level::P1080 => 82,
            Level::Strong => 70,
            Level::Extreme => 55,
            Level::Lossless => 100,
        }
    }

    /// Target pixel size for a photo of `w`x`h`, or None to keep it.
    fn photo_size(self, w: u32, h: u32) -> Option<(u32, u32)> {
        let fit = |max_w: u32, max_h: u32| {
            let (bw, bh) = if w >= h {
                (max_w, max_h)
            } else {
                (max_h, max_w)
            };
            let s = (f64::from(bw) / f64::from(w)).min(f64::from(bh) / f64::from(h));
            (s < 1.0).then(|| {
                (
                    ((f64::from(w) * s).round() as u32).max(1),
                    ((f64::from(h) * s).round() as u32).max(1),
                )
            })
        };
        match self {
            Level::Strong => fit(1920, 1920),
            Level::Extreme => fit(1280, 1280),
            Level::Half => Some(((w / 2).max(1), (h / 2).max(1))),
            Level::P1080 => fit(1920, 1080),
            Level::P720 => fit(1280, 720),
            _ => None,
        }
    }

    /// PDF/Office embedded images: max pixels on the long side, JPEG quality.
    fn embedded(self) -> Option<(u32, u8)> {
        // Long side of a page at the level's DPI (11 inches).
        self.dpi().map(|(dpi, q)| (dpi * 11, q))
    }

    /// Target resolution for embedded photos, and JPEG quality.
    fn dpi(self) -> Option<(u32, u8)> {
        match self {
            Level::Light => Some((200, 85)),
            Level::Balanced | Level::Half | Level::P1080 => Some((150, 75)),
            Level::Strong | Level::P720 => Some((110, 65)),
            Level::Extreme => Some((72, 50)),
            Level::Lossless => None,
        }
    }

    /// Video: CRF and max short side.
    fn video(self) -> Option<(u8, VideoScale)> {
        Some(match self {
            Level::Light => (23, VideoScale::Keep),
            Level::Balanced => (26, VideoScale::Keep),
            Level::Strong => (28, VideoScale::Short(720)),
            Level::Extreme => (32, VideoScale::Short(480)),
            Level::Half => (26, VideoScale::Half),
            Level::P1080 => (24, VideoScale::Short(1080)),
            Level::P720 => (26, VideoScale::Short(720)),
            Level::Lossless => return None,
        })
    }

    /// Audio: kbps and whether to downmix to mono.
    fn audio(self) -> Option<(u32, bool)> {
        Some(match self {
            Level::Light => (160, false),
            Level::Balanced | Level::Half | Level::P1080 | Level::P720 => (128, false),
            Level::Strong => (96, false),
            Level::Extreme => (48, true),
            Level::Lossless => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum VideoScale {
    Keep,
    Half,
    Short(u32),
}

// ---------------------------------------------------------------- compress

pub fn run(input: &Path, level: Level, progress: ProgressFn) -> Result<Produced> {
    let before = img::file_size(input);
    let ext = kind::ext(input);
    let (out_ext, mut note) = output_ext(input)?;
    let out = output::reserve(input, None, "_compressed", &out_ext)?;

    match kind::of(input) {
        Kind::Video | Kind::Audio => compress_media(input, level, out.path(), progress)?,
        _ => {
            let bytes = compress_to_vec(input, level)?;
            std::fs::write(out.path(), bytes)?;
        }
    }

    if img::file_size(out.path()) >= before && out_ext == ext {
        // Never larger: keep the original bytes.
        std::fs::copy(input, out.path())?;
        note = Some("Already compact".into());
    }
    Ok(Produced {
        outputs: vec![out.keep()],
        pages: 0,
        note,
    })
}

/// Output extension, and a note when the format has to change.
fn output_ext(input: &Path) -> Result<(String, Option<String>)> {
    let ext = kind::ext(input);
    Ok(match (kind::of(input), ext.as_str()) {
        (Kind::Image, "jpeg" | "jfif") => ("jpg".into(), None),
        (Kind::Image, "jpg" | "png" | "webp" | "avif" | "heic") => (ext.clone(), None),
        (Kind::Image, "heif") => ("heic".into(), None),
        (Kind::Image, "gif") => bail!("GIF compression isn't supported yet"),
        // Uncompressed or camera formats become JPEG.
        (Kind::Image, _) => ("jpg".into(), Some("Saved as JPG".into())),
        (Kind::Pdf, _) => ("pdf".into(), None),
        (Kind::Video, "mov") => ("mov".into(), None),
        (Kind::Video, _) => ("mp4".into(), (ext != "mp4").then(|| "Saved as MP4".into())),
        (Kind::Audio, "mp3") => ("mp3".into(), None),
        (Kind::Audio, "ogg" | "opus") => (
            "opus".into(),
            (ext != "opus").then(|| "Saved as OPUS".into()),
        ),
        (Kind::Audio, "m4a") => ("m4a".into(), None),
        (Kind::Audio, _) => ("m4a".into(), Some("Saved as M4A".into())),
        (Kind::Office, "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp") => (ext.clone(), None),
        (Kind::Doc, "epub") => ("epub".into(), None),
        _ => bail!(".{ext} files can't be compressed"),
    })
}

/// Compress everything that isn't audio/video into memory.
fn compress_to_vec(input: &Path, level: Level) -> Result<Vec<u8>> {
    match kind::of(input) {
        Kind::Image => compress_photo(input, level),
        Kind::Pdf => compress_pdf(&std::fs::read(input)?, level),
        Kind::Office | Kind::Doc => compress_zip(input, level),
        _ => bail!("can't compress this file"),
    }
}

// ---------------------------------------------------------------- photos

fn compress_photo(input: &Path, level: Level) -> Result<Vec<u8>> {
    let (ext, _) = output_ext(input)?;
    let image = img::open(input)?;
    let image = resize_for(&image, level);
    encode_photo(&image, &ext, level)
}

fn resize_for(image: &DynamicImage, level: Level) -> DynamicImage {
    match level.photo_size(image.width(), image.height()) {
        Some((w, h)) => {
            let resized = img::resize_rgba(&image.to_rgba8(), w, h);
            if image.color().has_alpha() {
                DynamicImage::ImageRgba8(resized)
            } else {
                DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(resized).to_rgb8())
            }
        }
        None => image.clone(),
    }
}

fn encode_photo(image: &DynamicImage, ext: &str, level: Level) -> Result<Vec<u8>> {
    let q = level.photo_quality();
    match ext {
        "png" => {
            // Strong levels quantize to a 256-colour palette (huge savings on
            // screenshots); all levels then get a lossless oxipng pass.
            let source = if matches!(
                level,
                Level::Strong | Level::Extreme | Level::Half | Level::P720
            ) {
                DynamicImage::ImageRgba8(quantize(&image.to_rgba8()))
            } else {
                image.clone()
            };
            let png = img::encode_to_vec(&source, "png")?;
            Ok(oxipng::optimize_from_memory(&png, &oxipng::Options::from_preset(2)).unwrap_or(png))
        }
        "heic" => {
            let dir = super::temp::TempDir::new("heic")?;
            let path = dir.join("out.heic");
            codec::encode_heic_q(image, &path, q)?;
            Ok(std::fs::read(path)?)
        }
        "jpg" | "webp" | "avif" => {
            let q = if level == Level::Lossless { 95 } else { q };
            img::encode_to_vec_q(image, ext, Some(q))
        }
        other => bail!("can't compress {other}"),
    }
}

/// Reduce to at most 256 colours (NeuQuant), keeping alpha.
fn quantize(rgba: &RgbaImage) -> RgbaImage {
    let nq = color_quant::NeuQuant::new(10, 256, rgba.as_raw());
    let map = nq.color_map_rgba();
    let mut out = rgba.clone();
    for px in out.pixels_mut() {
        let i = nq.index_of(&px.0) * 4;
        px.0.copy_from_slice(&map[i..i + 4]);
    }
    out
}

// ---------------------------------------------------------------- PDF

/// Re-encode embedded photos at the level's resolution; text and vector
/// content are untouched.
fn compress_pdf(bytes: &[u8], level: Level) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(bytes).map_err(|e| anyhow!("could not read the PDF ({e})"))?;
    if doc.is_encrypted() {
        bail!("this PDF is password-protected");
    }
    if let (Some((max_px, quality)), Some((dpi, _))) = (level.embedded(), level.dpi()) {
        // How big each photo is actually drawn, so a small logo isn't kept
        // at full-page resolution (and a full-bleed photo keeps its detail).
        let shown = displayed_sizes(&doc);
        // Pass 1: colour channels of every image, resolving ICC profiles
        // (most real PDFs tag photos with one).
        let channels: std::collections::HashMap<lopdf::ObjectId, usize> = doc
            .objects
            .iter()
            .filter_map(|(id, obj)| {
                let Object::Stream(st) = obj else { return None };
                let cs = st.dict.get(b"ColorSpace").ok()?;
                image_channels(&doc, cs).map(|n| (*id, n))
            })
            .collect();
        // Pass 2: recompress the photos.
        for (id, obj) in doc.objects.iter_mut() {
            if let (Object::Stream(stream), Some(&n)) = (obj, channels.get(id)) {
                let target = shown.get(id).map_or(max_px, |pts| {
                    ((pts / 72.0) * dpi as f32).ceil().max(64.0) as u32
                });
                let _ = recompress_pdf_image(stream, n, target, quality);
            }
        }
    }
    doc.compress();
    let mut out = Vec::with_capacity(bytes.len());
    doc.save_modern(&mut out)
        .or_else(|_| {
            out.clear();
            doc.save_to(&mut out)
        })
        .context("could not write the PDF")?;
    Ok(out)
}

/// Longest drawn side, in points, of every image placed directly on a page
/// (largest placement wins). Follows q/Q and cm to know each image's size.
fn displayed_sizes(doc: &Document) -> std::collections::HashMap<lopdf::ObjectId, f32> {
    use lopdf::content::Content;
    type M = [f32; 6];
    let mul = |m: &M, n: &M| -> M {
        [
            m[0] * n[0] + m[1] * n[2],
            m[0] * n[1] + m[1] * n[3],
            m[2] * n[0] + m[3] * n[2],
            m[2] * n[1] + m[3] * n[3],
            m[4] * n[0] + m[5] * n[2] + n[4],
            m[4] * n[1] + m[5] * n[3] + n[5],
        ]
    };
    let mut out: std::collections::HashMap<lopdf::ObjectId, f32> = Default::default();
    for (_, page) in doc.get_pages() {
        // Name -> image object for this page's XObjects.
        let mut names: std::collections::HashMap<Vec<u8>, lopdf::ObjectId> = Default::default();
        if let Ok((direct, ids)) = doc.get_page_resources(page) {
            let mut dicts: Vec<&lopdf::Dictionary> = direct.into_iter().collect();
            dicts.extend(ids.iter().filter_map(|id| doc.get_dictionary(*id).ok()));
            for res in dicts {
                let xo = match res.get(b"XObject") {
                    Ok(Object::Dictionary(d)) => Some(d),
                    Ok(Object::Reference(r)) => doc.get_dictionary(*r).ok(),
                    _ => None,
                };
                for (name, obj) in xo.into_iter().flat_map(|d| d.iter()) {
                    if let Object::Reference(id) = obj {
                        names.insert(name.clone(), *id);
                    }
                }
            }
        }
        let Ok(content) = Content::decode(&doc.get_page_content(page)) else {
            continue;
        };
        let mut ctm: M = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let mut stack: Vec<M> = Vec::new();
        for op in content.operations {
            match op.operator.as_str() {
                "q" => stack.push(ctm),
                "Q" => ctm = stack.pop().unwrap_or(ctm),
                "cm" if op.operands.len() == 6 => {
                    let v: Vec<f32> = op
                        .operands
                        .iter()
                        .map(|o| o.as_float().unwrap_or(0.0))
                        .collect();
                    ctm = mul(&[v[0], v[1], v[2], v[3], v[4], v[5]], &ctm);
                }
                "Do" => {
                    if let Some(id) = op
                        .operands
                        .first()
                        .and_then(|o| o.as_name().ok())
                        .and_then(|n| names.get(n))
                    {
                        let w = ctm[0].hypot(ctm[1]);
                        let h = ctm[2].hypot(ctm[3]);
                        let long = w.max(h);
                        let e = out.entry(*id).or_insert(0.0);
                        *e = e.max(long);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// 3 for RGB, 1 for gray (device or ICC-based), None for anything else
/// (CMYK, indexed, separations) which is left untouched.
fn image_channels(doc: &Document, cs: &Object) -> Option<usize> {
    let resolve = |o: &Object| -> Option<Object> {
        match o {
            Object::Reference(r) => doc.get_object(*r).ok().cloned(),
            other => Some(other.clone()),
        }
    };
    match resolve(cs)? {
        Object::Name(n) if n == b"DeviceRGB" || n == b"CalRGB" => Some(3),
        Object::Name(n) if n == b"DeviceGray" || n == b"CalGray" => Some(1),
        Object::Array(a) if a.len() == 2 && a[0].as_name().is_ok_and(|n| n == b"ICCBased") => {
            let Object::Stream(icc) = resolve(&a[1])? else {
                return None;
            };
            match icc.dict.get(b"N").and_then(Object::as_i64).ok()? {
                3 => Some(3),
                1 => Some(1),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Returns Ok(true) if the stream was replaced with a smaller JPEG.
fn recompress_pdf_image(
    stream: &mut lopdf::Stream,
    channels: usize,
    max_px: u32,
    quality: u8,
) -> Result<bool> {
    let d = &stream.dict;
    let is_image = d
        .get(b"Subtype")
        .and_then(Object::as_name)
        .is_ok_and(|n| n == b"Image");
    if !is_image || d.has(b"ImageMask") || d.has(b"Decode") {
        return Ok(false);
    }
    let width = d.get(b"Width").and_then(Object::as_i64)? as u32;
    let height = d.get(b"Height").and_then(Object::as_i64)? as u32;
    let bpc = d
        .get(b"BitsPerComponent")
        .and_then(Object::as_i64)
        .unwrap_or(8);
    // The colour space (and its ICC profile) stays as it is; a JPEG with
    // the same channel count is valid under it.
    let filter = match d.get(b"Filter") {
        Ok(Object::Name(n)) => n.clone(),
        Ok(Object::Array(a)) if a.len() == 1 => {
            a[0].as_name().map(<[u8]>::to_vec).unwrap_or_default()
        }
        Ok(_) => return Ok(false),
        Err(_) => Vec::new(),
    };
    if width < 64 || height < 64 || bpc != 8 {
        return Ok(false);
    }

    let image = match filter.as_slice() {
        b"DCTDecode" => {
            image::load_from_memory_with_format(&stream.content, image::ImageFormat::Jpeg)?
        }
        b"FlateDecode" | b"" => {
            let raw = stream
                .decompressed_content()
                .unwrap_or_else(|_| stream.content.clone());
            let need = (width * height) as usize * channels;
            if raw.len() < need {
                return Ok(false);
            }
            if channels == 3 {
                DynamicImage::ImageRgb8(
                    image::RgbImage::from_raw(width, height, raw[..need].to_vec())
                        .ok_or_else(|| anyhow!("bad size"))?,
                )
            } else {
                DynamicImage::ImageLuma8(
                    image::GrayImage::from_raw(width, height, raw[..need].to_vec())
                        .ok_or_else(|| anyhow!("bad size"))?,
                )
            }
        }
        _ => return Ok(false),
    };

    let image = img::fit_within(&image, max_px);
    let gray = channels == 1;
    let jpeg = if gray {
        let mut buf = Vec::new();
        let luma = image.to_luma8();
        let enc = jpeg_encoder::Encoder::new(&mut buf, quality);
        enc.encode(
            luma.as_raw(),
            luma.width() as u16,
            luma.height() as u16,
            jpeg_encoder::ColorType::Luma,
        )?;
        buf
    } else {
        img::encode_to_vec_q(&image, "jpg", Some(quality))?
    };
    if jpeg.len() >= stream.content.len() {
        return Ok(false);
    }
    stream.dict.set("Width", i64::from(image.width()));
    stream.dict.set("Height", i64::from(image.height()));
    stream.dict.set("Filter", "DCTDecode");
    stream.dict.set("BitsPerComponent", 8);
    stream.dict.remove(b"DecodeParms");
    stream.set_content(jpeg);
    stream.allows_compression = false;
    Ok(true)
}

// ---------------------------------------------------------------- Office / EPUB

/// DOCX/XLSX/PPTX/ODF/EPUB are zip files: shrink the pictures inside.
fn compress_zip(input: &Path, level: Level) -> Result<Vec<u8>> {
    use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

    let mut archive =
        ZipArchive::new(std::fs::File::open(input)?).context("not a valid document")?;
    if archive
        .file_names()
        .flatten()
        .any(|n| n.starts_with("_xmlsignatures/") || n.starts_with("META-INF/documentsignatures"))
    {
        bail!("this document is digitally signed; compressing it would break the signature");
    }
    let mut out = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name()?.to_string();
        let lower = name.to_ascii_lowercase();
        let is_picture = (lower.contains("media/")
            || lower.starts_with("pictures/")
            || lower.contains("images/"))
            && (lower.ends_with(".jpg") || lower.ends_with(".jpeg") || lower.ends_with(".png"));

        if is_picture && level != Level::Lossless {
            let data = super::temp::read_capped(&mut entry)?;
            let smaller =
                shrink_embedded_picture(&data, &lower, level).filter(|n| n.len() < data.len());
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            out.start_file(name, opts)?;
            out.write_all(smaller.as_deref().unwrap_or(&data))?;
        } else if name == "mimetype" {
            // ODF/EPUB: must stay first and uncompressed.
            out.raw_copy_file(entry)?;
        } else if entry.compression() == CompressionMethod::Stored && !entry.is_dir() {
            let data = super::temp::read_capped(&mut entry)?;
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            out.start_file(name, opts)?;
            out.write_all(&data)?;
        } else {
            out.raw_copy_file(entry)?;
        }
    }
    Ok(out.finish()?.into_inner())
}

fn shrink_embedded_picture(data: &[u8], name: &str, level: Level) -> Option<Vec<u8>> {
    let (max_px, quality) = level.embedded()?;
    let image = image::load_from_memory(data).ok()?;
    let image = img::fit_within(&image, max_px);
    if name.ends_with(".png") {
        let png = if image.color().has_alpha() || matches!(level, Level::Strong | Level::Extreme) {
            img::encode_to_vec(
                &DynamicImage::ImageRgba8(quantize(&image.to_rgba8())),
                "png",
            )
            .ok()?
        } else {
            img::encode_to_vec(&image, "png").ok()?
        };
        Some(oxipng::optimize_from_memory(&png, &oxipng::Options::from_preset(2)).unwrap_or(png))
    } else {
        img::encode_to_vec_q(&image, "jpg", Some(quality)).ok()
    }
}

// ---------------------------------------------------------------- video / audio

fn compress_media(input: &Path, level: Level, out: &Path, progress: ProgressFn) -> Result<()> {
    let p = media::probe(input)?;
    let mut args: Vec<String> = Vec::new();
    let push = |a: &mut Vec<String>, v: &[&str]| a.extend(v.iter().map(|s| s.to_string()));

    if p.has_video {
        match level.video() {
            None => push(&mut args, &["-c", "copy", "-movflags", "+faststart"]),
            Some((crf, scale)) => {
                let filter = match scale {
                    VideoScale::Keep => None,
                    VideoScale::Half => {
                        Some("scale=trunc(iw/4)*2:trunc(ih/4)*2:flags=lanczos".to_string())
                    }
                    VideoScale::Short(s) => media::scale_filter(&p, s),
                };
                if let Some(f) = filter {
                    push(&mut args, &["-vf", &f]);
                }
                push(
                    &mut args,
                    &[
                        "-c:v",
                        "libx264",
                        "-preset",
                        "veryfast",
                        "-crf",
                        &crf.to_string(),
                        "-pix_fmt",
                        "yuv420p",
                    ],
                );
                let (kbps, mono) = level.audio().unwrap_or((128, false));
                push(&mut args, &["-c:a", "aac", "-b:a", &format!("{kbps}k")]);
                if mono {
                    push(&mut args, &["-ac", "1"]);
                }
                push(&mut args, &["-movflags", "+faststart"]);
            }
        }
    } else {
        push(&mut args, &["-vn"]);
        let ext = kind::ext(out);
        match level.audio() {
            None if ext == kind::ext(input) => push(&mut args, &["-c:a", "copy"]),
            None => push(&mut args, &["-c:a", "aac", "-b:a", "192k"]),
            Some((kbps, mono)) => {
                let codec = match ext.as_str() {
                    "mp3" => "libmp3lame",
                    "opus" => "libopus",
                    _ => "aac",
                };
                push(&mut args, &["-c:a", codec, "-b:a", &format!("{kbps}k")]);
                if mono {
                    push(&mut args, &["-ac", "1"]);
                }
            }
        }
    }
    media::run_ffmpeg(input, &args, out, p.duration, progress)
}

// ---------------------------------------------------------------- estimates

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    pub token: u64,
    pub level: &'static str,
    /// Estimated total output size, or None if this level can't be estimated.
    pub bytes: Option<u64>,
    pub bytes_before: u64,
}

/// The estimate run that is still wanted; older runs stop early.
static CURRENT: AtomicU64 = AtomicU64::new(0);

/// Photos measured exactly per batch; the rest are scaled by their ratio.
const PHOTO_SAMPLES: usize = 3;

/// Estimate every level for `paths`, calling `send` when ready.
pub fn estimate(paths: &[std::path::PathBuf], token: u64, send: &(dyn Fn(Estimate) + Sync)) {
    CURRENT.store(token, Ordering::SeqCst);
    let live = || CURRENT.load(Ordering::SeqCst) == token;
    let before: u64 = paths.iter().map(|p| img::file_size(p)).sum();

    // Photos: measure a few, scale the others by the measured ratio.
    let photos: Vec<&std::path::PathBuf> = paths
        .iter()
        .filter(|p| kind::of(p) == Kind::Image)
        .collect();
    let mut photo_ratio: [Option<f64>; 8] = [None; 8];
    let mut sampled: Vec<(&std::path::PathBuf, [Option<u64>; 8])> = Vec::new();
    for p in photos.iter().take(PHOTO_SAMPLES) {
        if !live() {
            return;
        }
        if let Ok(est) = estimate_photo(p) {
            sampled.push((p, est));
        }
    }
    for (i, slot) in photo_ratio.iter_mut().enumerate() {
        let (mut est, mut size) = (0u64, 0u64);
        for (p, e) in &sampled {
            if let Some(b) = e[i] {
                est += b;
                size += img::file_size(p);
            }
        }
        if size > 0 {
            *slot = Some(est as f64 / size as f64);
        }
    }

    let per_file: Vec<[Option<u64>; 8]> = paths
        .iter()
        .map(|p| {
            if !live() {
                return [None; 8];
            }
            let size = img::file_size(p);
            if kind::of(p) == Kind::Image {
                if let Some((_, e)) = sampled.iter().find(|(s, _)| *s == p) {
                    return e.map(|b| b.map(|b| b.min(size)));
                }
                return photo_ratio.map(|r| r.map(|r| ((size as f64 * r) as u64).min(size)));
            }
            estimate_file(p)
        })
        .collect();
    if !live() {
        return;
    }
    for (i, level) in Level::ALL.iter().enumerate() {
        let mut total = 0u64;
        let mut known = true;
        for f in &per_file {
            match f[i] {
                Some(b) => total += b,
                None => known = false,
            }
        }
        send(Estimate {
            token,
            level: level.id(),
            bytes: known.then_some(total),
            bytes_before: before,
        });
    }
}

fn estimate_file(path: &Path) -> [Option<u64>; 8] {
    let size = img::file_size(path);
    let cap = |v: Option<u64>| v.map(|b| b.min(size));
    let mut out = [None; 8];
    match kind::of(path) {
        Kind::Video | Kind::Audio => {
            if let Ok(p) = media::probe(path) {
                for (i, level) in Level::ALL.iter().enumerate() {
                    out[i] = cap(Some(estimate_media(&p, *level, size)));
                }
            }
        }
        Kind::Pdf | Kind::Office | Kind::Doc if size <= 40_000_000 => {
            // Small enough to measure for real, all levels in parallel.
            std::thread::scope(|s| {
                let handles: Vec<_> = Level::ALL
                    .iter()
                    .map(|&level| {
                        s.spawn(move || compress_to_vec(path, level).ok().map(|v| v.len() as u64))
                    })
                    .collect();
                for (i, h) in handles.into_iter().enumerate() {
                    out[i] = cap(h.join().ok().flatten());
                }
            });
        }
        _ => {}
    }
    out
}

/// One photo, every level in parallel. JPEG and WebP are encoded at full
/// size (exact, about 0.1 s for 12 MP); slow encoders use a 1600 px preview
/// scaled by pixel count.
fn estimate_photo(path: &Path) -> Result<[Option<u64>; 8]> {
    let (ext, _) = output_ext(path)?;
    let image = img::open(path)?;
    let size = img::file_size(path);
    let exact = matches!(ext.as_str(), "jpg" | "webp")
        && u64::from(image.width()) * u64::from(image.height()) <= 40_000_000;
    let preview = img::fit_within(&image, 1600);

    let mut out = [None; 8];
    std::thread::scope(|s| {
        let handles: Vec<_> = Level::ALL
            .iter()
            .map(|&level| {
                let (image, preview, ext) = (&image, &preview, ext.as_str());
                s.spawn(move || {
                    if exact {
                        let sized = resize_for(image, level);
                        return encode_photo(&sized, ext, level)
                            .ok()
                            .map(|v| v.len() as u64);
                    }
                    let (w, h) = (image.width(), image.height());
                    let (tw, th) = level.photo_size(w, h).unwrap_or((w, h));
                    let target_px = f64::from(tw) * f64::from(th);
                    let sample =
                        if target_px < f64::from(preview.width()) * f64::from(preview.height()) {
                            DynamicImage::ImageRgba8(img::resize_rgba(&preview.to_rgba8(), tw, th))
                        } else {
                            preview.clone()
                        };
                    let sample_px = f64::from(sample.width()) * f64::from(sample.height());
                    let ext = if ext == "heic" { "jpg" } else { ext };
                    let bytes = encode_photo(&sample, ext, level).ok()?.len() as f64;
                    Some((bytes * target_px / sample_px) as u64)
                })
            })
            .collect();
        for (i, h) in handles.into_iter().enumerate() {
            out[i] = h.join().ok().flatten().map(|b| b.min(size));
        }
    });
    Ok(out)
}

/// Video/audio: duration x bitrate model for the level's settings.
fn estimate_media(p: &media::Probe, level: Level, size: u64) -> u64 {
    let audio_bps = |level: Level| f64::from(level.audio().map_or(128, |a| a.0)) * 1000.0;
    if !p.has_video {
        return match level.audio() {
            None => size,
            Some((kbps, _)) => (f64::from(kbps) * 1000.0 / 8.0 * p.duration) as u64,
        };
    }
    let Some((crf, scale)) = level.video() else {
        return size;
    };
    let (w, h) = (f64::from(p.width.max(1)), f64::from(p.height.max(1)));
    let factor = match scale {
        VideoScale::Keep => 1.0,
        VideoScale::Half => 0.25,
        VideoScale::Short(s) => {
            let short = w.min(h);
            if short > f64::from(s) {
                (f64::from(s) / short).powi(2)
            } else {
                1.0
            }
        }
    };
    // ~4.5 Mbit/s for 1080p30 at CRF 23; every +6 CRF halves the bitrate.
    let video_bps =
        4.5e6 * (w * h * factor / 2_073_600.0) * 2f64.powf((23.0 - f64::from(crf)) / 6.0);
    ((video_bps + audio_bps(level)) / 8.0 * p.duration) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::temp::TempDir;
    use std::io::Read;

    fn photo(dir: &TempDir) -> std::path::PathBuf {
        let path = dir.join("photo.jpg");
        let img = DynamicImage::ImageRgb8(image::RgbImage::from_fn(2400, 1600, |x, y| {
            let n = ((x * 31 + y * 17) % 97) as u8;
            image::Rgb([(x / 10) as u8 ^ n, (y / 7) as u8, n.wrapping_mul(3)])
        }));
        std::fs::write(&path, img::encode_to_vec_q(&img, "jpg", Some(95)).unwrap()).unwrap();
        path
    }

    fn noop(_: u32, _: u32, _: &'static str) {}

    #[test]
    fn parses_level_ids() {
        assert_eq!(Level::parse("compress"), Some(Level::Balanced));
        for l in Level::ALL {
            assert_eq!(Level::parse(l.id()), Some(l));
        }
        assert_eq!(Level::parse("png"), None);
    }

    #[test]
    fn photo_levels_shrink_and_resize() {
        let dir = TempDir::new("compress-photo").unwrap();
        let input = photo(&dir);
        let before = img::file_size(&input);
        let mut last = u64::MAX;
        for level in [Level::Light, Level::Balanced, Level::Strong, Level::Extreme] {
            let made = run(&input, level, &noop).unwrap();
            let out = &made.outputs[0];
            let size = img::file_size(out);
            assert!(size < before, "{level:?} {size} >= {before}");
            assert!(
                size <= last,
                "{level:?} should not be bigger than the previous level"
            );
            last = size;
            if level == Level::Extreme {
                let i = image::open(out).unwrap();
                assert_eq!(i.width().max(i.height()), 1280);
            }
        }
    }

    #[test]
    fn never_returns_a_bigger_file() {
        let dir = TempDir::new("compress-tiny").unwrap();
        let input = dir.join("tiny.jpg");
        let img = DynamicImage::ImageRgb8(image::RgbImage::new(8, 8));
        std::fs::write(&input, img::encode_to_vec_q(&img, "jpg", Some(10)).unwrap()).unwrap();
        let made = run(&input, Level::Light, &noop).unwrap();
        assert_eq!(made.note.as_deref(), Some("Already compact"));
        assert_eq!(
            std::fs::read(&made.outputs[0]).unwrap(),
            std::fs::read(&input).unwrap()
        );
    }

    #[test]
    fn pdf_photos_with_icc_profiles_are_compressed() {
        let dir = TempDir::new("compress-icc").unwrap();
        let input = photo(&dir);
        let plain = super::super::pdf::from_images(&[input], &noop)
            .unwrap()
            .outputs
            .remove(0);
        // Re-tag the photo with an ICC-based RGB colour space, as cameras and
        // design apps do.
        let mut doc = Document::load(&plain).unwrap();
        let icc = doc.add_object(lopdf::Stream::new(
            lopdf::dictionary! { "N" => 3 },
            vec![0u8; 16],
        ));
        for obj in doc.objects.values_mut() {
            if let Object::Stream(st) = obj
                && st
                    .dict
                    .get(b"Subtype")
                    .and_then(Object::as_name)
                    .is_ok_and(|n| n == b"Image")
            {
                st.dict.set(
                    "ColorSpace",
                    vec![Object::Name(b"ICCBased".to_vec()), Object::Reference(icc)],
                );
            }
        }
        let tagged = dir.join("tagged.pdf");
        doc.save(&tagged).unwrap();
        let before = img::file_size(&tagged);
        let made = run(&tagged, Level::Extreme, &noop).unwrap();
        assert!(made.note.is_none(), "should not be 'Already compact'");
        assert!(img::file_size(&made.outputs[0]) < before / 2);
    }

    #[test]
    fn photos_are_sized_by_how_big_they_are_drawn() {
        let dir = TempDir::new("compress-dpi").unwrap();
        let input = photo(&dir); // 2400 x 1600 px
        let pdf = super::super::pdf::from_images(&[input], &noop)
            .unwrap()
            .outputs
            .remove(0);
        // Our image pages draw the photo 842 pt wide: at 72 DPI that is 842 px.
        let shown = displayed_sizes(&Document::load(&pdf).unwrap());
        assert_eq!(shown.len(), 1);
        assert!((shown.values().next().unwrap() - 842.0).abs() < 1.0);
        let made = run(&pdf, Level::Extreme, &noop).unwrap();
        let doc = Document::load(&made.outputs[0]).unwrap();
        let width = doc
            .objects
            .values()
            .find_map(|o| match o {
                Object::Stream(s)
                    if s.dict
                        .get(b"Subtype")
                        .and_then(Object::as_name)
                        .is_ok_and(|n| n == b"Image") =>
                {
                    s.dict.get(b"Width").and_then(Object::as_i64).ok()
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(
            width, 842,
            "72 DPI at its drawn size, not an assumed page size"
        );
    }

    #[test]
    fn pdf_images_are_downsampled() {
        let dir = TempDir::new("compress-pdf").unwrap();
        let input = photo(&dir);
        let pdf = super::super::pdf::from_images(&[input], &noop)
            .unwrap()
            .outputs
            .remove(0);
        let before = img::file_size(&pdf);
        let made = run(&pdf, Level::Extreme, &noop).unwrap();
        assert!(img::file_size(&made.outputs[0]) < before / 2);
        assert_eq!(
            Document::load(&made.outputs[0]).unwrap().get_pages().len(),
            1
        );
    }

    #[test]
    fn estimates_are_close_for_photos() {
        let dir = TempDir::new("compress-est").unwrap();
        let input = photo(&dir);
        let events = std::sync::Mutex::new(Vec::new());
        estimate(std::slice::from_ref(&input), 7, &|e| {
            events.lock().unwrap().push(e)
        });
        let events = events.into_inner().unwrap();
        assert_eq!(events.len(), 8);
        let est = events
            .iter()
            .find(|e| e.level == "compress:balanced")
            .unwrap()
            .bytes
            .unwrap();
        let real = img::file_size(&run(&input, Level::Balanced, &noop).unwrap().outputs[0]);
        let ratio = est as f64 / real as f64;
        assert!((0.6..1.6).contains(&ratio), "estimate {est} vs real {real}");
    }

    #[test]
    fn office_pictures_shrink_inside_the_zip() {
        use zip::{ZipWriter, write::SimpleFileOptions};
        let dir = TempDir::new("compress-docx").unwrap();
        let big = img::encode_to_vec_q(
            &DynamicImage::ImageRgb8(image::RgbImage::from_fn(3000, 2000, |x, y| {
                image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x ^ y) % 239) as u8])
            })),
            "jpg",
            Some(95),
        )
        .unwrap();
        let docx = dir.join("report.docx");
        {
            let mut z = ZipWriter::new(std::fs::File::create(&docx).unwrap());
            let o = SimpleFileOptions::default();
            z.start_file("[Content_Types].xml", o).unwrap();
            z.write_all(b"<Types/>").unwrap();
            z.start_file(
                "word/media/image1.jpeg",
                o.compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            z.write_all(&big).unwrap();
            z.finish().unwrap();
        }
        let made = run(&docx, Level::Strong, &noop).unwrap();
        assert!(img::file_size(&made.outputs[0]) < img::file_size(&docx) / 2);
        let mut z = zip::ZipArchive::new(std::fs::File::open(&made.outputs[0]).unwrap()).unwrap();
        let mut pic = Vec::new();
        z.by_name("word/media/image1.jpeg")
            .unwrap()
            .read_to_end(&mut pic)
            .unwrap();
        assert_eq!(image::load_from_memory(&pic).unwrap().width(), 1210);
    }

    #[test]
    fn media_estimates_follow_bitrate() {
        let p = media::Probe {
            duration: 60.0,
            width: 1920,
            height: 1080,
            has_video: true,
            has_audio: true,
            ..Default::default()
        };
        let light = estimate_media(&p, Level::Light, u64::MAX);
        let extreme = estimate_media(&p, Level::Extreme, u64::MAX);
        assert!(light > extreme * 4);
        assert!((30_000_000..40_000_000).contains(&light), "{light}");
    }
}
