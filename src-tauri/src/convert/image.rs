//! Photo decode and encode. Decoding applies EXIF orientation and converts
//! embedded colour profiles to sRGB, so every output looks like the original.

use std::{
    io::{BufWriter, Cursor, Write},
    path::Path,
};

use anyhow::{Context, Result, bail};
use fast_image_resize::{self as fr, PixelType, images::Image as FrImage, images::ImageRef};
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageReader, Limits, RgbImage, RgbaImage,
    codecs::{
        avif::AvifEncoder,
        bmp::BmpEncoder,
        gif::GifEncoder,
        ico::{IcoEncoder, IcoFrame},
        png::{CompressionType, FilterType, PngEncoder},
        qoi::QoiEncoder,
        tga::TgaEncoder,
        tiff::TiffEncoder,
    },
    metadata::Orientation,
};

use super::output::Output;
use crate::platform::codec;

/// Formats this module can write (the photo ring's targets).
pub const TARGETS: &[&str] = &[
    "jpg", "png", "webp", "heic", "avif", "tiff", "gif", "bmp", "ico", "tga", "qoi",
];

pub const JPEG_QUALITY: u8 = 85;
pub const WEBP_QUALITY: f32 = 82.0;
pub const AVIF_QUALITY: u8 = 72;
/// rav1e speed 1..10; 7 keeps AVIF encoding to about a second per photo.
const AVIF_SPEED: u8 = 7;
const ICO_SIZES: &[u32] = &[16, 24, 32, 48, 64, 128, 256];

/// Settings: JPEG quality and the longest side for converted photos (0 = keep).
static QUALITY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(JPEG_QUALITY);
static MAX_SIDE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn set_defaults(jpg_quality: u8, max_side: u32) {
    QUALITY.store(
        jpg_quality.clamp(10, 100),
        std::sync::atomic::Ordering::Relaxed,
    );
    MAX_SIDE.store(max_side, std::sync::atomic::Ordering::Relaxed);
}

/// Apply the default resize setting to a photo being converted.
pub fn apply_default_resize(img: DynamicImage) -> DynamicImage {
    match MAX_SIDE.load(std::sync::atomic::Ordering::Relaxed) {
        0 => img,
        max => fit_within(&img, max),
    }
}

pub fn is_target(target: &str) -> bool {
    TARGETS.contains(&target)
}

/// Decode a photo, upright and in sRGB.
pub fn open(path: &Path) -> Result<DynamicImage> {
    if codec::decodes(path) {
        return codec::decode(path);
    }
    open_with_image_crate(path)
}

pub fn open_with_image_crate(path: &Path) -> Result<DynamicImage> {
    let mut reader = ImageReader::open(path)
        .context("could not open the file")?
        .with_guessed_format()
        .context("could not read the file")?;
    let mut limits = Limits::default();
    // Large photos and scans are fine; the default 512 MB cap is too tight.
    limits.max_alloc = Some(4 << 30);
    reader.limits(limits);

    let mut decoder = reader
        .into_decoder()
        .context("not a supported image, or the file is damaged")?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let icc = decoder.icc_profile().ok().flatten();
    let mut img = DynamicImage::from_decoder(decoder).context("the image data is damaged")?;
    img.apply_orientation(orientation);
    if let Some(icc) = icc {
        img = to_srgb(img, &icc);
    }
    Ok(img)
}

/// Convert from an embedded ICC profile to sRGB. Any failure keeps the pixels
/// as they are: a slightly off colour beats a failed conversion.
fn to_srgb(img: DynamicImage, icc: &[u8]) -> DynamicImage {
    use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};

    let Ok(src) = ColorProfile::new_from_slice(icc) else {
        return img;
    };
    if src.color_space != DataColorSpace::Rgb {
        return img;
    }
    let dst = ColorProfile::new_srgb();
    let (w, h) = (img.width(), img.height());
    let has_alpha = img.color().has_alpha();
    let layout = if has_alpha { Layout::Rgba } else { Layout::Rgb };
    let Ok(transform) =
        src.create_transform_8bit(layout, &dst, layout, TransformOptions::default())
    else {
        return img;
    };
    let input = if has_alpha {
        img.to_rgba8().into_raw()
    } else {
        img.to_rgb8().into_raw()
    };
    let mut out = vec![0u8; input.len()];
    if transform.transform(&input, &mut out).is_err() {
        return img;
    }
    if has_alpha {
        RgbaImage::from_raw(w, h, out).map_or(img, DynamicImage::ImageRgba8)
    } else {
        RgbImage::from_raw(w, h, out).map_or(img, DynamicImage::ImageRgb8)
    }
}

/// File extension written for a target id.
pub fn ext_for(target: &str) -> &str {
    target
}

/// Encode `img` as `target` into the reserved output.
pub fn encode(img: &DynamicImage, target: &str, out: &Output) -> Result<()> {
    match target {
        "heic" => return codec::encode_heic(img, out.path()),
        "tiff" => {
            let mut w = BufWriter::new(out.create()?);
            lossless(img).write_with_encoder(TiffEncoder::new(&mut w))?;
            w.flush()?;
            return Ok(());
        }
        _ => {}
    }
    let bytes = encode_to_vec(img, target)?;
    let mut f = out.create()?;
    f.write_all(&bytes)?;
    f.sync_all().ok();
    Ok(())
}

/// Encode to memory (also used for size estimates and PDF embedding).
pub fn encode_to_vec(img: &DynamicImage, target: &str) -> Result<Vec<u8>> {
    encode_to_vec_q(img, target, None)
}

/// Like `encode_to_vec` with an explicit quality (0-100) for lossy formats.
pub fn encode_to_vec_q(img: &DynamicImage, target: &str, quality: Option<u8>) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    let (w, h) = (img.width(), img.height());
    match target {
        "jpg" => {
            if w > u16::MAX as u32 || h > u16::MAX as u32 {
                bail!("too large for JPEG ({w}x{h}, the limit is 65535 px)");
            }
            let rgb = flatten(img);
            let mut enc = jpeg_encoder::Encoder::new(
                &mut buf,
                quality
                    .unwrap_or_else(|| QUALITY.load(std::sync::atomic::Ordering::Relaxed))
                    .clamp(1, 100),
            );
            // Screenshots and graphics keep full colour detail (no smeared red
            // text); photos use 4:2:0, which nobody can see and saves ~25%.
            // Compression levels (explicit quality) always favour size.
            enc.set_sampling_factor(if quality.is_none() && is_graphic(&rgb) {
                jpeg_encoder::SamplingFactor::R_4_4_4
            } else {
                jpeg_encoder::SamplingFactor::R_4_2_0
            });
            enc.set_optimized_huffman_tables(true);
            enc.encode(
                rgb.as_raw(),
                w as u16,
                h as u16,
                jpeg_encoder::ColorType::Rgb,
            )?;
        }
        "png" => {
            let enc = PngEncoder::new_with_quality(
                &mut buf,
                CompressionType::Default,
                FilterType::Adaptive,
            );
            lossless(img).write_with_encoder(enc)?;
        }
        "webp" => {
            let q = quality.map_or(WEBP_QUALITY, f32::from);
            let mem = if img.color().has_alpha() {
                let rgba = img.to_rgba8();
                webp::Encoder::from_rgba(rgba.as_raw(), w, h).encode(q)
            } else {
                let rgb = img.to_rgb8();
                webp::Encoder::from_rgb(rgb.as_raw(), w, h).encode(q)
            };
            buf.extend_from_slice(&mem);
        }
        "avif" => {
            let enc = AvifEncoder::new_with_speed_quality(
                &mut buf,
                AVIF_SPEED,
                quality.unwrap_or(AVIF_QUALITY),
            );
            eight_bit(img).write_with_encoder(enc)?;
        }
        "gif" => {
            let mut enc = GifEncoder::new_with_speed(&mut buf, 10);
            enc.encode_frame(image::Frame::new(img.to_rgba8()))?;
        }
        "bmp" => eight_bit(img).write_with_encoder(BmpEncoder::new(&mut buf))?,
        "tga" => eight_bit(img).write_with_encoder(TgaEncoder::new(&mut buf))?,
        "qoi" => eight_bit(img).write_with_encoder(QoiEncoder::new(&mut buf))?,
        "ico" => write_ico(img, &mut buf)?,
        "tiff" => {
            let mut cur = Cursor::new(&mut buf);
            lossless(img).write_with_encoder(TiffEncoder::new(&mut cur))?;
        }
        "heic" => bail!("HEIC is written straight to disk"),
        other => bail!("{} is not a photo format", other.to_uppercase()),
    }
    Ok(buf)
}

/// Multi-size icon: the image padded to a square, at every standard size up
/// to its own resolution.
fn write_ico(img: &DynamicImage, buf: &mut Vec<u8>) -> Result<()> {
    let square = pad_square(&img.to_rgba8(), [0, 0, 0, 0]);
    let max = square.width().max(16);
    let frames = ICO_SIZES
        .iter()
        .filter(|&&s| s <= max || s == 16)
        .map(|&s| {
            let px = resize_rgba(&square, s, s);
            IcoFrame::as_png(px.as_raw(), s, s, ExtendedColorType::Rgba8)
        })
        .collect::<Result<Vec<_>, _>>()?;
    IcoEncoder::new(buf).encode_images(&frames)?;
    Ok(())
}

/// Keep 16-bit depth for formats that support it; everything else is 8-bit.
fn lossless(img: &DynamicImage) -> DynamicImage {
    use DynamicImage::*;
    match img {
        ImageLuma8(_) | ImageLumaA8(_) | ImageRgb8(_) | ImageRgba8(_) | ImageLuma16(_)
        | ImageLumaA16(_) | ImageRgb16(_) | ImageRgba16(_) => img.clone(),
        _ if img.color().has_alpha() => ImageRgba16(img.to_rgba16()),
        _ => ImageRgb16(img.to_rgb16()),
    }
}

fn eight_bit(img: &DynamicImage) -> DynamicImage {
    if img.color().has_alpha() {
        DynamicImage::ImageRgba8(img.to_rgba8())
    } else {
        DynamicImage::ImageRgb8(img.to_rgb8())
    }
}

/// Flat-colour images (screenshots, slides, logos) reuse few colours;
/// photos almost never repeat one. Samples up to ~40k pixels.
pub fn is_graphic(rgb: &RgbImage) -> bool {
    let (w, h) = (rgb.width(), rgb.height());
    let step = ((u64::from(w) * u64::from(h) / 40_000) as f64)
        .sqrt()
        .max(1.0) as u32;
    let mut seen = std::collections::HashSet::new();
    let mut sampled = 0u32;
    for y in (0..h).step_by(step as usize) {
        for x in (0..w).step_by(step as usize) {
            seen.insert(rgb.get_pixel(x, y).0);
            sampled += 1;
        }
    }
    sampled > 0 && (seen.len() as f64) < f64::from(sampled) * 0.2
}

/// Composite onto white for formats without transparency (JPEG).
pub fn flatten(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    let mut rgb = RgbImage::new(rgba.width(), rgba.height());
    for (dst, src) in rgb.pixels_mut().zip(rgba.pixels()) {
        let a = u16::from(src[3]);
        for c in 0..3 {
            dst[c] = ((u16::from(src[c]) * a + 255 * (255 - a) + 127) / 255) as u8;
        }
    }
    rgb
}

/// Centre the image on a square canvas filled with `fill`.
pub fn pad_square(img: &RgbaImage, fill: [u8; 4]) -> RgbaImage {
    let side = img.width().max(img.height());
    if img.width() == img.height() {
        return img.clone();
    }
    let mut canvas = RgbaImage::from_pixel(side, side, image::Rgba(fill));
    let x = i64::from((side - img.width()) / 2);
    let y = i64::from((side - img.height()) / 2);
    image::imageops::overlay(&mut canvas, img, x, y);
    canvas
}

/// High-quality Lanczos3 resize (SIMD), alpha-correct.
pub fn resize_rgba(img: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    if img.width() == w && img.height() == h {
        return img.clone();
    }
    let src = ImageRef::new(img.width(), img.height(), img.as_raw(), PixelType::U8x4)
        .expect("buffer matches its own dimensions");
    let mut dst = FrImage::new(w.max(1), h.max(1), PixelType::U8x4);
    fr::Resizer::new()
        .resize(
            &src,
            &mut dst,
            &fr::ResizeOptions::new()
                .resize_alg(fr::ResizeAlg::Convolution(fr::FilterType::Lanczos3)),
        )
        .expect("same pixel type");
    RgbaImage::from_raw(w.max(1), h.max(1), dst.into_vec()).expect("sized by resizer")
}

/// Shrink (never enlarge) so the longest side is at most `max_side`.
pub fn fit_within(img: &DynamicImage, max_side: u32) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    let longest = w.max(h);
    if longest <= max_side {
        return img.clone();
    }
    let scale = f64::from(max_side) / f64::from(longest);
    let nw = ((f64::from(w) * scale).round() as u32).max(1);
    let nh = ((f64::from(h) * scale).round() as u32).max(1);
    let resized = resize_rgba(&img.to_rgba8(), nw, nh);
    if img.color().has_alpha() {
        DynamicImage::ImageRgba8(resized)
    } else {
        DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(resized).to_rgb8())
    }
}

/// Size of a file in bytes, 0 if unreadable.
pub fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(alpha: bool) -> DynamicImage {
        let (w, h) = (37, 23);
        if alpha {
            DynamicImage::ImageRgba8(RgbaImage::from_fn(w, h, |x, y| {
                image::Rgba([
                    (x * 7) as u8,
                    (y * 11) as u8,
                    128,
                    if x < 5 { 0 } else { 255 },
                ])
            }))
        } else {
            DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
                image::Rgb([(x * 7) as u8, (y * 11) as u8, 200])
            }))
        }
    }

    #[test]
    fn every_portable_format_round_trips() {
        for target in TARGETS.iter().filter(|t| **t != "heic") {
            for alpha in [false, true] {
                let img = sample(alpha);
                let bytes = encode_to_vec(&img, target)
                    .unwrap_or_else(|e| panic!("encode {target} alpha={alpha}: {e}"));
                assert!(!bytes.is_empty(), "{target}");
                if *target == "avif" {
                    // Decoding AVIF needs a system codec; check the container.
                    assert_eq!(&bytes[4..12], b"ftypavif", "avif header");
                    continue;
                }
                // TGA has no magic bytes, so name its format explicitly.
                let back = if *target == "tga" {
                    image::load_from_memory_with_format(&bytes, image::ImageFormat::Tga)
                } else {
                    image::load_from_memory(&bytes)
                }
                .unwrap_or_else(|e| panic!("decode {target}: {e}"));
                if *target == "ico" {
                    assert!(back.width() >= 16);
                } else {
                    assert_eq!((back.width(), back.height()), (37, 23), "{target}");
                }
            }
        }
    }

    #[test]
    fn tells_graphics_from_photos() {
        let flat = RgbImage::from_fn(300, 200, |x, _| {
            if x < 150 {
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([255, 255, 255])
            }
        });
        assert!(is_graphic(&flat));
        let photo = RgbImage::from_fn(300, 200, |x, y| {
            image::Rgb([
                (x * 7 + y * 3) as u8,
                ((y * 5) ^ x) as u8,
                (x * y % 251) as u8,
            ])
        });
        assert!(!is_graphic(&photo));
    }

    #[test]
    fn flatten_puts_transparency_on_white() {
        let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 0])));
        assert_eq!(flatten(&img).get_pixel(0, 0).0, [255, 255, 255]);
    }

    #[test]
    fn fit_within_only_shrinks() {
        let img = sample(false);
        assert_eq!(fit_within(&img, 10).width(), 10);
        assert_eq!(fit_within(&img, 1000).width(), 37);
    }

    #[test]
    fn ico_has_multiple_sizes() {
        let img = DynamicImage::ImageRgba8(RgbaImage::new(300, 200));
        let bytes = encode_to_vec(&img, "ico").unwrap();
        let count = u16::from_le_bytes([bytes[4], bytes[5]]);
        assert_eq!(count as usize, ICO_SIZES.len());
    }
}
