//! System image codecs. On macOS, Apple's ImageIO (through the built-in
//! `sips` tool) reads HEIC, AVIF, camera RAW, PSD and JPEG 2000, and writes
//! HEIC. Other platforms report these formats as unsupported for now.

use std::path::Path;

use anyhow::Result;
use image::DynamicImage;

/// Extensions only the system codec can decode.
const SYSTEM_DECODE: &[&str] = &[
    "heic", "heif", "avif", "dng", "cr2", "cr3", "nef", "arw", "raf", "orf", "rw2", "psd", "jp2",
];

pub fn decodes(path: &Path) -> bool {
    let ext = crate::convert::kind::ext(path);
    SYSTEM_DECODE.contains(&ext.as_str())
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use anyhow::{Context, bail};
    use std::{
        path::PathBuf,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };

    const SIPS: &str = "/usr/bin/sips";

    /// A temp file removed on drop.
    struct Temp(PathBuf);
    impl Temp {
        fn new(ext: &str) -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            Self(std::env::temp_dir().join(format!("spinvert-{}-{n}.{ext}", std::process::id())))
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn sips(args: &[&std::ffi::OsStr]) -> Result<()> {
        let out = Command::new(SIPS)
            .args(args)
            .output()
            .context("could not run the macOS image codec")?;
        if !out.status.success() {
            let msg = String::from_utf8_lossy(&out.stderr);
            bail!("macOS could not read this image ({})", msg.trim());
        }
        Ok(())
    }

    pub fn decode(path: &Path) -> Result<DynamicImage> {
        // TIFF keeps the orientation tag and full precision; the image crate
        // then applies orientation and colour profile like any other file.
        let tmp = Temp::new("tiff");
        sips(&[
            "-s".as_ref(),
            "format".as_ref(),
            "tiff".as_ref(),
            path.as_os_str(),
            "--out".as_ref(),
            tmp.0.as_os_str(),
        ])?;
        crate::convert::image::open_with_image_crate(&tmp.0)
    }

    pub fn encode_heic(img: &DynamicImage, out: &Path) -> Result<()> {
        encode_heic_q(img, out, 80)
    }

    pub fn encode_heic_q(img: &DynamicImage, out: &Path, quality: u8) -> Result<()> {
        let quality = quality.clamp(1, 100).to_string();
        let tmp = Temp::new("png");
        let rgba;
        let rgb;
        if img.color().has_alpha() {
            rgba = img.to_rgba8();
            rgba.save(&tmp.0)?;
        } else {
            rgb = img.to_rgb8();
            rgb.save(&tmp.0)?;
        }
        sips(&[
            "-s".as_ref(),
            "format".as_ref(),
            "heic".as_ref(),
            "-s".as_ref(),
            "formatOptions".as_ref(),
            quality.as_ref(),
            tmp.0.as_os_str(),
            "--out".as_ref(),
            out.as_os_str(),
        ])
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;
    use anyhow::bail;

    pub fn decode(path: &Path) -> Result<DynamicImage> {
        let ext = crate::convert::kind::ext(path).to_uppercase();
        bail!("{ext} photos can only be read on macOS for now")
    }

    pub fn encode_heic(_img: &DynamicImage, _out: &Path) -> Result<()> {
        bail!("HEIC can only be written on macOS for now")
    }

    pub fn encode_heic_q(_img: &DynamicImage, _out: &Path, _quality: u8) -> Result<()> {
        bail!("HEIC can only be written on macOS for now")
    }
}

pub use imp::{decode, encode_heic, encode_heic_q};

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn heic_round_trip_through_macos() {
        let dir = std::env::temp_dir().join(format!("spinvert-heic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let img = DynamicImage::ImageRgb8(image::RgbImage::from_fn(64, 48, |x, y| {
            image::Rgb([x as u8 * 3, y as u8 * 5, 90])
        }));
        let heic = dir.join("t.heic");
        encode_heic(&img, &heic).unwrap();
        let back = decode(&heic).unwrap();
        assert_eq!((back.width(), back.height()), (64, 48));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
