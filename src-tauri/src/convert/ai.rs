//! On-device AI for photos, through tract (pure-Rust ONNX, same on every OS).
//! - Upscale 2x/4x: Real-ESRGAN General x4v3 in 128 px tiles with context
//!   padding (only each tile's centre is kept, so no seams and flat memory).
//! - Remove background: Apple Vision on macOS, ISNet elsewhere.

use std::{
    path::Path,
    sync::{
        OnceLock,
        atomic::{AtomicU32, AtomicUsize, Ordering},
    },
};

use anyhow::{Result, anyhow, bail};
use image::{DynamicImage, GrayImage, RgbImage, RgbaImage};
use tract_onnx::prelude::*;

use super::{Produced, ProgressFn, image as img, kind, output};
use crate::state::models;

pub const TARGETS: &[&str] = &[
    "upscale-2x",
    "upscale-4x",
    "remove-bg",
    "remove-bg-white",
    "remove-bg-crop",
];

/// Real-ESRGAN tiles: the model's fixed input, and context kept around each.
const TILE: usize = 128;
const PAD: usize = 10;
const SCALE: usize = 4;
/// Output cap, so a 4x of a huge photo can't exhaust memory.
const MAX_OUTPUT_PX: u64 = 200_000_000;

pub fn is_target(t: &str) -> bool {
    TARGETS.contains(&t)
}

type Plan = std::sync::Arc<TypedRunnableModel>;

fn load(model: &models::Model, input: [usize; 4]) -> Result<Plan> {
    let path = models::path(model);
    tract_onnx::onnx()
        .model_for_path(&path)
        .and_then(|m| m.with_input_fact(0, f32::fact(input).into()))
        .and_then(|m| m.into_optimized())
        .and_then(|m| m.into_runnable())
        .map_err(|e| anyhow!("could not load the {} ({e})", model.label))
}

fn upscaler() -> Result<&'static Plan> {
    static PLAN: OnceLock<Result<Plan, String>> = OnceLock::new();
    PLAN.get_or_init(|| load(&models::REALESR, [1, 3, TILE, TILE]).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| anyhow!(e.clone()))
}

// ---------------------------------------------------------------- upscale

pub fn upscale(input: &Path, factor: u32, progress: ProgressFn) -> Result<Produced> {
    let image = img::open(input)?;
    let (w, h) = (image.width() as usize, image.height() as usize);
    let out_px = (w * SCALE * h * SCALE) as u64;
    if out_px > MAX_OUTPUT_PX {
        bail!("too large to upscale (the result would be over 200 MP)");
    }
    let plan = upscaler()?;
    let rgb = image.to_rgb8();
    let big = upscale_rgb(plan, &rgb, progress)?;

    let (ow, oh) = (w as u32 * factor, h as u32 * factor);
    // Alpha is upscaled separately with Lanczos: the model only sees colour.
    let result = if image.color().has_alpha() {
        let mut rgba = DynamicImage::ImageRgb8(big).to_rgba8();
        if factor != 4 {
            rgba = img::resize_rgba(&rgba, ow, oh);
        }
        let alpha = img::resize_rgba(&image.to_rgba8(), ow, oh);
        for (px, a) in rgba.pixels_mut().zip(alpha.pixels()) {
            px[3] = a[3];
        }
        DynamicImage::ImageRgba8(rgba)
    } else if factor != 4 {
        // 2x: run 4x, then a high-quality Lanczos downscale.
        let rgba = img::resize_rgba(&DynamicImage::ImageRgb8(big).to_rgba8(), ow, oh);
        DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba).to_rgb8())
    } else {
        DynamicImage::ImageRgb8(big)
    };

    let ext = keep_ext(input);
    let out = output::reserve(input, None, &format!("_{factor}x"), &ext)?;
    img::encode(&result, &ext, &out)?;
    Ok(Produced::one(out.keep()))
}

fn keep_ext(input: &Path) -> String {
    match kind::ext(input).as_str() {
        "jpeg" | "jfif" => "jpg".into(),
        e if img::is_target(e) && e != "gif" && e != "ico" => e.into(),
        _ => "png".into(),
    }
}

/// Run the 4x model over padded tiles on all cores.
fn upscale_rgb(plan: &Plan, src: &RgbImage, progress: ProgressFn) -> Result<RgbImage> {
    let (w, h) = (src.width() as usize, src.height() as usize);
    let core = TILE - 2 * PAD;
    let tiles_x = w.div_ceil(core);
    let tiles_y = h.div_ceil(core);
    let total = tiles_x * tiles_y;
    let (ow, oh) = (w * SCALE, h * SCALE);
    let out = std::sync::Mutex::new(RgbImage::new(ow as u32, oh as u32));
    let next = AtomicUsize::new(0);
    let done = AtomicU32::new(0);
    let failed: std::sync::Mutex<Option<anyhow::Error>> = std::sync::Mutex::new(None);
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let t = next.fetch_add(1, Ordering::Relaxed);
                    if t >= total || failed.lock().unwrap().is_some() {
                        break;
                    }
                    let (tx, ty) = (t % tiles_x, t / tiles_x);
                    // The tile's own region, and the padded window fed to the model.
                    let (cx, cy) = (tx * core, ty * core);
                    let (cw, ch) = (core.min(w - cx), core.min(h - cy));
                    let x0 = cx.saturating_sub(PAD).min(w.saturating_sub(TILE));
                    let y0 = cy.saturating_sub(PAD).min(h.saturating_sub(TILE));
                    let input =
                        tract_ndarray::Array4::from_shape_fn((1, 3, TILE, TILE), |(_, c, y, x)| {
                            // Clamp: images smaller than a tile repeat their edge.
                            let px = src
                                .get_pixel((x0 + x).min(w - 1) as u32, (y0 + y).min(h - 1) as u32);
                            f32::from(px[c]) / 255.0
                        });
                    let result = plan.run(tvec!(Tensor::from(input).into()));
                    let tensor = match result {
                        Ok(mut r) => r.remove(0),
                        Err(e) => {
                            *failed.lock().unwrap() = Some(anyhow!("upscaling failed ({e})"));
                            break;
                        }
                    };
                    let Ok(view) = tensor.to_plain_array_view::<f32>() else {
                        *failed.lock().unwrap() = Some(anyhow!("unexpected model output"));
                        break;
                    };
                    let mut out = out.lock().unwrap();
                    for y in 0..ch * SCALE {
                        for x in 0..cw * SCALE {
                            let sx = (cx - x0) * SCALE + x;
                            let sy = (cy - y0) * SCALE + y;
                            let v = |c: usize| {
                                (view[[0, c, sy, sx]].clamp(0.0, 1.0) * 255.0).round() as u8
                            };
                            out.put_pixel(
                                (cx * SCALE + x) as u32,
                                (cy * SCALE + y) as u32,
                                image::Rgb([v(0), v(1), v(2)]),
                            );
                        }
                    }
                    drop(out);
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    progress(n, total as u32, "percent");
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(e);
    }
    Ok(out.into_inner().unwrap())
}

// ---------------------------------------------------------------- remove background

/// How the cut-out is delivered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Backdrop {
    /// Transparent PNG.
    Clear,
    /// On white, as JPG (shop listings, ID photos).
    White,
    /// Transparent PNG trimmed to the subject.
    Cropped,
}

impl Backdrop {
    pub fn parse(target: &str) -> Option<Backdrop> {
        Some(match target {
            "remove-bg" => Backdrop::Clear,
            "remove-bg-white" => Backdrop::White,
            "remove-bg-crop" => Backdrop::Cropped,
            _ => return None,
        })
    }
}

pub fn remove_background(
    input: &Path,
    backdrop: Backdrop,
    progress: ProgressFn,
) -> Result<Produced> {
    let image = img::open(input)?;
    progress(1, 4, "percent");
    let mut mask = subject_mask(&image)?;
    progress(3, 4, "percent");
    if mask.pixels().all(|m| m[0] < 8) {
        bail!("couldn't find a subject in this photo");
    }
    clean_edges(&mut mask);
    let mut rgba: RgbaImage = image.to_rgba8();
    for (px, m) in rgba.pixels_mut().zip(mask.pixels()) {
        px[3] = ((u16::from(px[3]) * u16::from(m[0])) / 255) as u8;
    }
    let (result, ext, suffix) = match backdrop {
        Backdrop::Clear => (DynamicImage::ImageRgba8(rgba), "png", "_nobg"),
        Backdrop::White => (
            DynamicImage::ImageRgb8(img::flatten(&DynamicImage::ImageRgba8(rgba))),
            "jpg",
            "_white",
        ),
        Backdrop::Cropped => (
            DynamicImage::ImageRgba8(crop_to_subject(&rgba)),
            "png",
            "_cutout",
        ),
    };
    let out = output::reserve(input, None, suffix, ext)?;
    img::encode(&result, ext, &out)?;
    progress(4, 4, "percent");
    Ok(Produced::one(out.keep()))
}

/// Snap near-transparent and near-opaque mask values, removing the faint
/// halo of background some masks leave around a subject.
fn clean_edges(mask: &mut GrayImage) {
    for p in mask.pixels_mut() {
        p[0] = match p[0] {
            0..=12 => 0,
            243..=255 => 255,
            v => v,
        };
    }
}

/// Trim to the subject's bounding box plus a 2% margin.
fn crop_to_subject(rgba: &RgbaImage) -> RgbaImage {
    let (w, h) = rgba.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in rgba.enumerate_pixels() {
        if p[3] > 8 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x0 > x1 || y0 > y1 {
        return rgba.clone();
    }
    let m = (w.max(h) / 50).max(2);
    let (x0, y0) = (x0.saturating_sub(m), y0.saturating_sub(m));
    let (x1, y1) = ((x1 + m).min(w - 1), (y1 + m).min(h - 1));
    image::imageops::crop_imm(rgba, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image()
}

/// Foreground mask at the image's size (255 = keep).
fn subject_mask(image: &DynamicImage) -> Result<GrayImage> {
    #[cfg(target_os = "macos")]
    {
        crate::platform::vision::subject_mask(image)
    }
    #[cfg(not(target_os = "macos"))]
    {
        isnet_mask(image)
    }
}

/// ISNet (1024x1024 input): normalised output, resized back to the image.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn isnet_mask(image: &DynamicImage) -> Result<GrayImage> {
    const SIDE: usize = 1024;
    static PLAN: OnceLock<Result<Plan, String>> = OnceLock::new();
    let plan = PLAN
        .get_or_init(|| load(&models::ISNET, [1, 3, SIDE, SIDE]).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| anyhow!(e.clone()))?;
    let small = img::resize_rgba(&image.to_rgba8(), SIDE as u32, SIDE as u32);
    let input = tract_ndarray::Array4::from_shape_fn((1, 3, SIDE, SIDE), |(_, c, y, x)| {
        f32::from(small.get_pixel(x as u32, y as u32)[c]) / 255.0 - 0.5
    });
    let out = plan
        .run(tvec!(Tensor::from(input).into()))
        .map_err(|e| anyhow!("background removal failed ({e})"))?;
    let view = out[0].to_plain_array_view::<f32>()?;
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for &v in view.iter() {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    let range = (hi - lo).max(1e-6);
    let mut mask = RgbaImage::new(SIDE as u32, SIDE as u32);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let v = (((view[[0, 0, y, x]] - lo) / range) * 255.0).round() as u8;
            mask.put_pixel(x as u32, y as u32, image::Rgba([v, v, v, 255]));
        }
    }
    let full = img::resize_rgba(&mask, image.width(), image.height());
    Ok(DynamicImage::ImageRgba8(full).to_luma8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crops_to_the_subject_with_a_margin() {
        let mut img = RgbaImage::new(200, 100);
        for y in 40..60 {
            for x in 80..120 {
                img.put_pixel(x, y, image::Rgba([1, 2, 3, 255]));
            }
        }
        let c = crop_to_subject(&img);
        // 40x20 subject + 4 px margin on each side.
        assert_eq!(c.dimensions(), (48, 28));
        let mut m = GrayImage::from_raw(3, 1, vec![5, 128, 250]).unwrap();
        clean_edges(&mut m);
        assert_eq!(m.as_raw(), &[0, 128, 255]);
    }

    /// Needs the 5 MB upscale model in the scratch path or models dir.
    #[test]
    #[ignore = "downloads/needs the Real-ESRGAN model"]
    fn upscales_without_seams() {
        let src = RgbImage::from_fn(150, 90, |x, y| {
            image::Rgb([(x * 2) as u8, (y * 3) as u8, 128])
        });
        let plan = upscaler().unwrap();
        let out = upscale_rgb(plan, &src, &|_, _, _| {}).unwrap();
        assert_eq!((out.width(), out.height()), (600, 360));
    }
}
