//! PDF in and out.
//! - Images -> one PDF, a page per image. JPEGs are embedded as-is (no
//!   re-encode), lossless sources stay lossless, other photos become JPEG q90.
//! - PDF -> one image per page, rendered by PDFium at 200 DPI.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use anyhow::{Context, Result, anyhow, bail};
use image::{DynamicImage, ImageDecoder, ImageReader, metadata::Orientation};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use pdfium_render::prelude::*;

use super::{Produced, ProgressFn, image as img, kind, output};

/// Longest page side for image pages: A4 height in points.
const PAGE_LONG_SIDE: f32 = 842.0;
const RENDER_DPI: f32 = 200.0;
/// Cap on rendered page size, so a poster-sized page can't exhaust memory.
const RENDER_MAX_PX: i32 = 8000;
const PHOTO_JPEG_QUALITY: u8 = 90;

// ---------------------------------------------------------------- PDFium

static LIBRARY_DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();

/// Where to look for the PDFium library (set once at startup).
pub fn set_library_dirs(dirs: Vec<PathBuf>) {
    let _ = LIBRARY_DIRS.set(dirs);
}

/// PDFium, loaded on first use and kept warm.
fn pdfium() -> Result<&'static Pdfium> {
    PDFIUM
        .get_or_init(|| {
            #[cfg_attr(not(debug_assertions), allow(unused_mut))]
            let mut dirs = LIBRARY_DIRS.get().cloned().unwrap_or_default();
            #[cfg(debug_assertions)]
            dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/pdfium"));
            for dir in &dirs {
                let lib = Pdfium::pdfium_platform_library_name_at_path(dir);
                if let Ok(bindings) = Pdfium::bind_to_library(&lib) {
                    return Ok(Pdfium::new(bindings));
                }
            }
            Err("the PDF engine is missing from this install".into())
        })
        .as_ref()
        .map_err(|e| anyhow!(e.clone()))
}

// ---------------------------------------------------------------- PDF -> images

pub fn open(input: &Path) -> Result<PdfDocument<'static>> {
    pdfium()?
        .load_pdf_from_file(input, None)
        .map_err(|e| match e {
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
                anyhow!("this PDF is password-protected")
            }
            other => anyhow!("could not open the PDF ({other})"),
        })
}

/// The PDF's text layer, pages separated by blank lines.
pub fn extract_text(input: &Path) -> Result<String> {
    let doc = open(input)?;
    let mut out = String::new();
    for page in doc.pages().iter() {
        let text = page
            .text()
            .map_err(|e| anyhow!("could not read the text ({e})"))?
            .all();
        let text = text.trim();
        if !text.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(text);
        }
    }
    if out.trim().is_empty() {
        bail!("this PDF has no text (it may be a scan)");
    }
    out.push('\n');
    Ok(out)
}

pub fn to_images(input: &Path, target: &str, progress: ProgressFn) -> Result<Produced> {
    let doc = open(input)?;
    let pages = doc.pages();
    let total = u32::try_from(pages.len()).unwrap_or(0);
    if total == 0 {
        bail!("this PDF has no pages");
    }
    let config = PdfRenderConfig::new()
        .scale_page_by_factor(RENDER_DPI / 72.0)
        .set_maximum_width(RENDER_MAX_PX)
        .set_maximum_height(RENDER_MAX_PX)
        .render_form_data(true);

    let mut outputs = Vec::with_capacity(total as usize);
    for (i, page) in pages.iter().enumerate() {
        let image = page
            .render_with_config(&config)
            .and_then(|bitmap| bitmap.as_image())
            .map_err(|e| anyhow!("could not render page {} ({e})", i + 1))?;
        // PDF pages are paper: drop the alpha channel PDFium returns.
        let image = DynamicImage::ImageRgb8(image.to_rgb8());
        let suffix = if total == 1 {
            "_converted".to_string()
        } else {
            format!("_p{}", i + 1)
        };
        let out = output::reserve(input, None, &suffix, img::ext_for(target))?;
        img::encode(&image, target, &out)?;
        outputs.push(out.keep());
        progress(i as u32 + 1, total, "page");
    }
    Ok(Produced {
        outputs,
        pages: total,
        note: None,
    })
}

// ---------------------------------------------------------------- images -> PDF

/// Merge `inputs` (in order) into one PDF named after the first input.
pub fn from_images(inputs: &[PathBuf], progress: ProgressFn) -> Result<Produced> {
    let first = inputs.first().ok_or_else(|| anyhow!("no images"))?;
    let suffix = if inputs.len() > 1 {
        "_merged"
    } else {
        "_converted"
    };
    let out = output::reserve(first, None, suffix, "pdf")?;

    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut kids: Vec<Object> = Vec::with_capacity(inputs.len());
    let total = inputs.len() as u32;

    for (i, input) in inputs.iter().enumerate() {
        let name = input.file_name().unwrap_or_default().to_string_lossy();
        let (xobject, w, h) =
            embed_image(&mut doc, input).with_context(|| format!("{name}: could not add it"))?;
        let scale = PAGE_LONG_SIDE / w.max(h) as f32;
        let (pw, ph) = (w as f32 * scale, h as f32 * scale);
        let content = format!("q {pw:.3} 0 0 {ph:.3} 0 0 cm /Im0 Do Q");
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), pw.into(), ph.into()],
            "Contents" => content_id,
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => xobject } },
        });
        kids.push(page_id.into());
        progress(i as u32 + 1, total, "page");
    }

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => total as i64,
        }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    doc.compress();
    doc.save(out.path()).context("could not write the PDF")?;

    Ok(Produced {
        outputs: vec![out.keep()],
        pages: total,
        note: None,
    })
}

/// Add one image as an XObject; returns its id and pixel size.
fn embed_image(doc: &mut Document, path: &Path) -> Result<(ObjectId, u32, u32)> {
    if let Some(embedded) = embed_jpeg_as_is(doc, path)? {
        return Ok(embedded);
    }
    let image = img::open(path)?;
    let (w, h) = (image.width(), image.height());
    let lossless_source = matches!(
        kind::ext(path).as_str(),
        "png" | "gif" | "bmp" | "tif" | "tiff" | "tga" | "qoi" | "ico" | "pnm" | "ppm" | "pgm"
    );

    let mut dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "Width" => w as i64,
        "Height" => h as i64,
        "ColorSpace" => "DeviceRGB",
        "BitsPerComponent" => 8,
    };
    if image.color().has_alpha() {
        let alpha: Vec<u8> = image.to_rgba8().pixels().map(|p| p[3]).collect();
        if alpha.iter().any(|&a| a != 255) {
            let smask = doc.add_object(Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => w as i64,
                    "Height" => h as i64,
                    "ColorSpace" => "DeviceGray",
                    "BitsPerComponent" => 8,
                },
                alpha,
            ));
            dict.set("SMask", smask);
        }
    }

    let stream = if lossless_source || dict.has(b"SMask") {
        // Raw RGB; doc.compress() applies Flate.
        Stream::new(dict, image.to_rgb8().into_raw())
    } else {
        dict.set("Filter", "DCTDecode");
        let jpeg = img::encode_to_vec_q(&image, "jpg", Some(PHOTO_JPEG_QUALITY))?;
        Stream::new(dict, jpeg).with_compression(false)
    };
    Ok((doc.add_object(stream), w, h))
}

/// Upright RGB or grayscale JPEGs go into the PDF byte-for-byte: no quality
/// loss and nearly instant.
fn embed_jpeg_as_is(doc: &mut Document, path: &Path) -> Result<Option<(ObjectId, u32, u32)>> {
    if !matches!(kind::ext(path).as_str(), "jpg" | "jpeg" | "jfif") {
        return Ok(None);
    }
    let bytes = std::fs::read(path)?;
    let Some((w, h, components)) = jpeg_frame(&bytes) else {
        return Ok(None);
    };
    let color_space = match components {
        1 => "DeviceGray",
        3 => "DeviceRGB",
        _ => return Ok(None), // CMYK and friends: decode and re-encode
    };
    let upright = ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_decoder().ok())
        .and_then(|mut d| d.orientation().ok())
        .is_none_or(|o| o == Orientation::NoTransforms);
    if !upright {
        return Ok(None);
    }
    let stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => i64::from(w),
            "Height" => i64::from(h),
            "ColorSpace" => color_space,
            "BitsPerComponent" => 8,
            "Filter" => "DCTDecode",
        },
        bytes,
    )
    .with_compression(false);
    Ok(Some((doc.add_object(stream), u32::from(w), u32::from(h))))
}

/// Width, height and component count from a JPEG's SOF marker.
fn jpeg_frame(b: &[u8]) -> Option<(u16, u16, u8)> {
    if b.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut i = 2;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            return None;
        }
        let marker = b[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([b[i + 2], b[i + 3]]));
        // SOF0..SOF15 except DHT (C4), JPG (C8) and DAC (CC).
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]);
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]);
            return Some((w, h, b[i + 9]));
        }
        i += 2 + len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{RgbImage, RgbaImage};

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("spinvert-pdf-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn noop(_: u32, _: u32, _: &'static str) {}

    #[test]
    fn images_merge_into_one_pdf_and_render_back() {
        let d = dir("merge");
        let jpg = d.join("a.jpg");
        let png = d.join("b.png");
        let photo = DynamicImage::ImageRgb8(RgbImage::from_fn(120, 80, |x, y| {
            image::Rgb([x as u8, y as u8, 99])
        }));
        std::fs::write(&jpg, img::encode_to_vec(&photo, "jpg").unwrap()).unwrap();
        RgbaImage::from_fn(60, 90, |x, _| image::Rgba([10, 200, 30, (x * 4) as u8]))
            .save(&png)
            .unwrap();

        let made = from_images(&[jpg.clone(), png], &noop).unwrap();
        assert_eq!(made.pages, 2);
        let pdf = &made.outputs[0];
        assert_eq!(pdf.file_name().unwrap(), "a_merged.pdf");
        let parsed = Document::load(pdf).unwrap();
        assert_eq!(parsed.get_pages().len(), 2);

        let rendered = to_images(pdf, "png", &noop).unwrap();
        assert_eq!(rendered.outputs.len(), 2);
        assert!(rendered.outputs[0].ends_with("a_merged_p1.png"));
        let page = image::open(&rendered.outputs[0]).unwrap();
        // Landscape image -> landscape page.
        assert!(page.width() > page.height());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn reads_jpeg_frame_header() {
        let photo = DynamicImage::ImageRgb8(RgbImage::new(33, 17));
        let bytes = img::encode_to_vec(&photo, "jpg").unwrap();
        assert_eq!(jpeg_frame(&bytes), Some((33, 17, 3)));
        assert_eq!(jpeg_frame(b"not a jpeg"), None);
    }
}
