//! Photo tools: rotate, flip, grayscale, square 1:1 and lossless metadata
//! cleaning. Outputs keep the input format.

use std::path::Path;

use anyhow::{Result, bail};
use image::DynamicImage;

use super::{Produced, image as img, kind, output};

pub const TARGETS: &[&str] = &[
    "rotate-90",
    "rotate-180",
    "rotate-270",
    "flip-h",
    "flip-v",
    "grayscale",
    "square",
    "clean-exif",
];

pub fn is_target(t: &str) -> bool {
    TARGETS.contains(&t)
}

pub fn run(input: &Path, target: &str) -> Result<Produced> {
    let ext = keep_ext(input);
    if target == "clean-exif" {
        return clean(input, &ext);
    }
    let image = img::open(input)?;
    let (image, suffix) = match target {
        "rotate-90" => (image.rotate90(), "_rotated"),
        "rotate-180" => (image.rotate180(), "_rotated"),
        "rotate-270" => (image.rotate270(), "_rotated"),
        "flip-h" => (image.fliph(), "_flipped"),
        "flip-v" => (image.flipv(), "_flipped"),
        "grayscale" => (gray(&image), "_gray"),
        "square" => (square(&image, &ext), "_square"),
        other => bail!("unknown tool {other}"),
    };
    let out = output::reserve(input, None, suffix, &ext)?;
    img::encode(&image, &ext, &out)?;
    Ok(Produced::one(out.keep()))
}

/// Output in the input's format when we can write it, else PNG.
fn keep_ext(input: &Path) -> String {
    let ext = kind::ext(input);
    let ext = match ext.as_str() {
        "jpeg" | "jfif" => "jpg".to_string(),
        "tif" => "tiff".to_string(),
        "heif" => "heic".to_string(),
        e => e.to_string(),
    };
    if img::is_target(&ext) {
        ext
    } else {
        "png".into()
    }
}

fn gray(image: &DynamicImage) -> DynamicImage {
    if image.color().has_alpha() {
        DynamicImage::ImageLumaA8(image.to_luma_alpha8())
    } else {
        DynamicImage::ImageLuma8(image.to_luma8())
    }
}

/// Pad to a square: white for formats without transparency, clear otherwise.
fn square(image: &DynamicImage, ext: &str) -> DynamicImage {
    let opaque = matches!(ext, "jpg" | "bmp");
    let fill = if opaque {
        [255, 255, 255, 255]
    } else {
        [0, 0, 0, 0]
    };
    DynamicImage::ImageRgba8(img::pad_square(&image.to_rgba8(), fill))
}

/// Strip camera/location metadata. JPEG and PNG are cleaned without
/// re-encoding (pixels untouched); other formats are re-saved.
fn clean(input: &Path, ext: &str) -> Result<Produced> {
    let bytes = std::fs::read(input)?;
    let cleaned = match ext {
        "jpg" => clean_jpeg(&bytes)?,
        "png" => clean_png(&bytes)?,
        _ => {
            let out = output::reserve(input, None, "_clean", ext)?;
            img::encode(&img::open(input)?, ext, &out)?;
            return Ok(Produced::one(out.keep()));
        }
    };
    let out = output::reserve(input, None, "_clean", ext)?;
    std::fs::write(out.path(), cleaned)?;
    Ok(Produced::one(out.keep()))
}

/// Drop APP1 (EXIF/XMP), APP13 (IPTC) and COM segments; keep the colour
/// profile (APP2) and, if the photo was rotated by EXIF, a minimal EXIF with
/// only the orientation so it still displays upright.
pub fn clean_jpeg(b: &[u8]) -> Result<Vec<u8>> {
    if b.get(..2) != Some(&[0xFF, 0xD8]) {
        bail!("not a JPEG");
    }
    let orientation = exif_orientation(b).filter(|&o| o != 1);
    let mut out = vec![0xFF, 0xD8];
    if let Some(o) = orientation {
        out.extend_from_slice(&minimal_exif(o));
    }
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            bail!("damaged JPEG");
        }
        let marker = b[i + 1];
        if marker == 0xDA {
            // Start of scan: the rest is image data.
            out.extend_from_slice(&b[i..]);
            return Ok(out);
        }
        let len = usize::from(u16::from_be_bytes([b[i + 2], b[i + 3]]));
        let end = (i + 2 + len).min(b.len());
        let drop = matches!(marker, 0xE1 | 0xED | 0xFE) || (0xE3..=0xEF).contains(&marker);
        if !drop {
            out.extend_from_slice(&b[i..end]);
        }
        i = end;
    }
    bail!("damaged JPEG")
}

fn exif_orientation(b: &[u8]) -> Option<u16> {
    let mut i = 2;
    while i + 4 <= b.len() && b[i] == 0xFF {
        let marker = b[i + 1];
        let len = usize::from(u16::from_be_bytes([b[i + 2], b[i + 3]]));
        if marker == 0xE1 && b.get(i + 4..i + 10) == Some(b"Exif\0\0") {
            let tiff = &b[i + 10..(i + 2 + len).min(b.len())];
            let le = tiff.get(..2)? == b"II";
            let u16_at = |o: usize| -> Option<u16> {
                let s = tiff.get(o..o + 2)?;
                Some(if le {
                    u16::from_le_bytes([s[0], s[1]])
                } else {
                    u16::from_be_bytes([s[0], s[1]])
                })
            };
            let u32_at = |o: usize| -> Option<u32> {
                let s = tiff.get(o..o + 4)?;
                Some(if le {
                    u32::from_le_bytes([s[0], s[1], s[2], s[3]])
                } else {
                    u32::from_be_bytes([s[0], s[1], s[2], s[3]])
                })
            };
            let ifd = u32_at(4)? as usize;
            let n = usize::from(u16_at(ifd)?);
            for e in 0..n {
                let at = ifd + 2 + e * 12;
                if u16_at(at)? == 0x0112 {
                    return u16_at(at + 8);
                }
            }
            return None;
        }
        if marker == 0xDA {
            break;
        }
        i += 2 + len;
    }
    None
}

/// An APP1 EXIF segment holding only the Orientation tag.
fn minimal_exif(orientation: u16) -> Vec<u8> {
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"MM\0\x2A\0\0\0\x08"); // big-endian, IFD at 8
    tiff.extend_from_slice(&1u16.to_be_bytes()); // one entry
    tiff.extend_from_slice(&0x0112u16.to_be_bytes()); // Orientation
    tiff.extend_from_slice(&3u16.to_be_bytes()); // SHORT
    tiff.extend_from_slice(&1u32.to_be_bytes()); // count
    tiff.extend_from_slice(&orientation.to_be_bytes());
    tiff.extend_from_slice(&[0, 0]); // padding
    tiff.extend_from_slice(&0u32.to_be_bytes()); // no next IFD
    let mut seg = vec![0xFF, 0xE1];
    seg.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
    seg.extend_from_slice(b"Exif\0\0");
    seg.extend_from_slice(&tiff);
    seg
}

/// Drop text, time and EXIF chunks; keep everything that affects pixels.
pub fn clean_png(b: &[u8]) -> Result<Vec<u8>> {
    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if !b.starts_with(SIG) {
        bail!("not a PNG");
    }
    let mut out = SIG.to_vec();
    let mut i = SIG.len();
    while i + 12 <= b.len() {
        let len = u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
        let kind = &b[i + 4..i + 8];
        let end = (i + 12 + len).min(b.len());
        if !matches!(kind, b"tEXt" | b"zTXt" | b"iTXt" | b"eXIf" | b"tIME") {
            out.extend_from_slice(&b[i..end]);
        }
        i = end;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::temp::TempDir;

    fn jpeg_with_exif(orientation: u16) -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            20,
            10,
            image::Rgb([200, 50, 50]),
        ));
        let plain = img::encode_to_vec(&img, "jpg").unwrap();
        let mut b = plain[..2].to_vec();
        b.extend_from_slice(&minimal_exif(orientation));
        // A fake GPS-ish comment to make sure it disappears.
        b.extend_from_slice(&[0xFF, 0xFE, 0x00, 0x07]);
        b.extend_from_slice(b"GPS!!");
        b.extend_from_slice(&plain[2..]);
        b
    }

    #[test]
    fn clean_jpeg_drops_metadata_but_keeps_orientation_and_pixels() {
        let b = jpeg_with_exif(6);
        assert_eq!(exif_orientation(&b), Some(6));
        let c = clean_jpeg(&b).unwrap();
        assert!(!c.windows(5).any(|w| w == b"GPS!!"));
        assert_eq!(exif_orientation(&c), Some(6));
        let a = image::load_from_memory(&b).unwrap().to_rgb8();
        let z = image::load_from_memory(&c).unwrap().to_rgb8();
        assert_eq!(a, z, "pixels untouched");
    }

    #[test]
    fn tools_keep_format_and_transform() {
        let dir = TempDir::new("tools").unwrap();
        let src = dir.join("pic.png");
        image::RgbaImage::from_pixel(30, 10, image::Rgba([1, 2, 3, 255]))
            .save(&src)
            .unwrap();
        let rotated = run(&src, "rotate-90").unwrap().outputs.remove(0);
        assert!(rotated.ends_with("pic_rotated.png"));
        assert_eq!(image::open(&rotated).unwrap().width(), 10);
        let sq = image::open(run(&src, "square").unwrap().outputs.remove(0))
            .unwrap()
            .to_rgba8();
        assert_eq!((sq.width(), sq.height()), (30, 30));
        assert_eq!(sq.get_pixel(0, 0)[3], 0, "transparent padding for PNG");
        let clean = run(&src, "clean-exif").unwrap().outputs.remove(0);
        assert!(image::open(clean).is_ok());
    }
}
