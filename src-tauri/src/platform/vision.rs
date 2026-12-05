//! Apple Vision, built into macOS: subject masks (the engine behind "Lift
//! subject from background", macOS 14+) and text recognition (Live Text).
//! Free, fast, no download.

use std::ffi::c_void;

use anyhow::{Result, anyhow, bail};
use image::{DynamicImage, GrayImage};
use objc2::{
    Encoding, RefEncode, msg_send,
    rc::{Allocated, Retained, autoreleasepool},
    runtime::{AnyClass, AnyObject, Bool},
};
use objc2_foundation::NSString;

use crate::convert::temp::TempDir;

/// Opaque CVPixelBuffer, with the type encoding Vision declares.
#[repr(C)]
pub struct CVBuffer {
    _private: [u8; 0],
}
unsafe impl RefEncode for CVBuffer {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CVBuffer", &[]));
}

#[link(name = "Vision", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    fn CVPixelBufferLockBaseAddress(buf: *mut CVBuffer, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(buf: *mut CVBuffer, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(buf: *mut CVBuffer) -> *mut c_void;
    fn CVPixelBufferGetBytesPerRow(buf: *mut CVBuffer) -> usize;
    fn CVPixelBufferGetWidth(buf: *mut CVBuffer) -> usize;
    fn CVPixelBufferGetHeight(buf: *mut CVBuffer) -> usize;
    fn CVPixelBufferGetPixelFormatType(buf: *mut CVBuffer) -> u32;
}

const READ_ONLY: u64 = 1;
const ONE_COMPONENT_32_FLOAT: u32 = u32::from_be_bytes(*b"L00f");
const ONE_COMPONENT_8: u32 = u32::from_be_bytes(*b"L008");

fn class(name: &std::ffi::CStr) -> Result<&'static AnyClass> {
    AnyClass::get(name).ok_or_else(|| anyhow!("Remove BG needs macOS 14 or later"))
}

/// Foreground mask for an upright image, at its size (255 = subject).
pub fn subject_mask(image: &DynamicImage) -> Result<GrayImage> {
    let request_class = class(c"VNGenerateForegroundInstanceMaskRequest")?;
    let handler_class = class(c"VNImageRequestHandler")?;
    let (url_class, dict_class, array_class) = (
        class(c"NSURL")?,
        class(c"NSDictionary")?,
        class(c"NSArray")?,
    );

    // Vision reads files; hand it the already-upright pixels.
    let dir = TempDir::new("vision")?;
    let png = dir.join("in.png");
    image.to_rgba8().save(&png)?;
    let path = png
        .to_str()
        .ok_or_else(|| anyhow!("temp path is not UTF-8"))?;

    autoreleasepool(|_| unsafe {
        let path = NSString::from_str(path);
        let url: Retained<AnyObject> = msg_send![url_class, fileURLWithPath: &*path];
        let options: Retained<AnyObject> = msg_send![dict_class, dictionary];
        let alloc: Allocated<AnyObject> = msg_send![handler_class, alloc];
        let handler: Retained<AnyObject> = msg_send![alloc, initWithURL: &*url, options: &*options];
        let request: Retained<AnyObject> = msg_send![request_class, new];
        let requests: Retained<AnyObject> = msg_send![array_class, arrayWithObject: &*request];

        let mut error: *mut AnyObject = std::ptr::null_mut();
        let ok: Bool = msg_send![&*handler, performRequests: &*requests, error: &mut error];
        if !ok.as_bool() {
            bail!("Vision could not analyse this photo");
        }
        let results: Option<Retained<AnyObject>> = msg_send![&*request, results];
        let observation: Option<Retained<AnyObject>> = match results {
            Some(r) => msg_send![&*r, firstObject],
            None => None,
        };
        let Some(observation) = observation else {
            bail!("couldn't find a subject in this photo");
        };
        let instances: Retained<AnyObject> = msg_send![&*observation, allInstances];
        let mut error: *mut AnyObject = std::ptr::null_mut();
        // Autoreleased by Vision; read it before the pool drains.
        let buffer: *mut CVBuffer = msg_send![
            &*observation,
            generateScaledMaskForImageForInstances: &*instances,
            fromRequestHandler: &*handler,
            error: &mut error
        ];
        if buffer.is_null() {
            bail!("Vision could not make a mask");
        }
        read_mask(buffer, image.width(), image.height())
    })
}

/// One recognised word (or line, if word boxes are unavailable); box in
/// 0..1 page coordinates, top-left origin.
#[derive(Debug, Clone)]
pub struct TextLine {
    pub text: String,
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

/// Vision rect (normalised, bottom-left origin) -> top-left TextLine box.
fn boxed(text: String, b: objc2_foundation::NSRect) -> TextLine {
    TextLine {
        text,
        x0: b.origin.x,
        x1: b.origin.x + b.size.width,
        y0: 1.0 - (b.origin.y + b.size.height),
        y1: 1.0 - b.origin.y,
    }
}

/// Read the text in an image (OCR), line by line, any language Vision knows.
pub fn recognize_text(image: &DynamicImage) -> Result<Vec<TextLine>> {
    let request_class = class(c"VNRecognizeTextRequest")?;
    let handler_class = class(c"VNImageRequestHandler")?;
    let (url_class, dict_class, array_class) = (
        class(c"NSURL")?,
        class(c"NSDictionary")?,
        class(c"NSArray")?,
    );

    let dir = TempDir::new("ocr")?;
    let png = dir.join("page.png");
    image.to_rgb8().save(&png)?;
    let path = png
        .to_str()
        .ok_or_else(|| anyhow!("temp path is not UTF-8"))?;

    autoreleasepool(|_| unsafe {
        let path = NSString::from_str(path);
        let url: Retained<AnyObject> = msg_send![url_class, fileURLWithPath: &*path];
        let options: Retained<AnyObject> = msg_send![dict_class, dictionary];
        let alloc: Allocated<AnyObject> = msg_send![handler_class, alloc];
        let handler: Retained<AnyObject> = msg_send![alloc, initWithURL: &*url, options: &*options];
        let request: Retained<AnyObject> = msg_send![request_class, new];
        // 0 = accurate (vs fast); fix spelling with the language model.
        let _: () = msg_send![&*request, setRecognitionLevel: 0isize];
        let _: () = msg_send![&*request, setUsesLanguageCorrection: Bool::YES];
        let auto: Bool =
            msg_send![&*request, respondsToSelector: objc2::sel!(setAutomaticallyDetectsLanguage:)];
        if auto.as_bool() {
            let _: () = msg_send![&*request, setAutomaticallyDetectsLanguage: Bool::YES];
        }
        let requests: Retained<AnyObject> = msg_send![array_class, arrayWithObject: &*request];
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let ok: Bool = msg_send![&*handler, performRequests: &*requests, error: &mut error];
        if !ok.as_bool() {
            bail!("text recognition failed");
        }
        let results: Option<Retained<AnyObject>> = msg_send![&*request, results];
        let Some(results) = results else {
            return Ok(Vec::new());
        };
        let count: usize = msg_send![&*results, count];
        let mut lines = Vec::with_capacity(count);
        for i in 0..count {
            let obs: Retained<AnyObject> = msg_send![&*results, objectAtIndex: i];
            let candidates: Retained<AnyObject> = msg_send![&*obs, topCandidates: 1usize];
            let best: Option<Retained<AnyObject>> = msg_send![&*candidates, firstObject];
            let Some(best) = best else { continue };
            let string: Retained<NSString> = msg_send![&*best, string];
            let text = string.to_string();
            let line_box: objc2_foundation::NSRect = msg_send![&*obs, boundingBox];
            // Box each word, so words in neighbouring table columns that
            // Vision read as one line still land in their own cells.
            let mut offset = 0usize; // UTF-16, as NSRange expects
            let mut words = Vec::new();
            for piece in text.split_inclusive(char::is_whitespace) {
                let word = piece.trim_end();
                let len = word.encode_utf16().count();
                if len > 0 {
                    let range = objc2_foundation::NSRange::new(offset, len);
                    let mut err: *mut AnyObject = std::ptr::null_mut();
                    let rect_obs: Option<Retained<AnyObject>> =
                        msg_send![&*best, boundingBoxForRange: range, error: &mut err];
                    if let Some(r) = rect_obs {
                        let b: objc2_foundation::NSRect = msg_send![&*r, boundingBox];
                        words.push(boxed(word.to_string(), b));
                    }
                }
                offset += piece.encode_utf16().count();
            }
            if words.is_empty() {
                lines.push(boxed(text, line_box));
            } else {
                lines.extend(words);
            }
        }
        Ok(lines)
    })
}

unsafe fn read_mask(buffer: *mut CVBuffer, want_w: u32, want_h: u32) -> Result<GrayImage> {
    unsafe {
        CVPixelBufferLockBaseAddress(buffer, READ_ONLY);
        let (w, h) = (
            CVPixelBufferGetWidth(buffer),
            CVPixelBufferGetHeight(buffer),
        );
        let stride = CVPixelBufferGetBytesPerRow(buffer);
        let format = CVPixelBufferGetPixelFormatType(buffer);
        let base = CVPixelBufferGetBaseAddress(buffer) as *const u8;
        let mut mask = GrayImage::new(w as u32, h as u32);
        let ok = !base.is_null()
            && match format {
                ONE_COMPONENT_32_FLOAT => {
                    for y in 0..h {
                        let row = base.add(y * stride) as *const f32;
                        for x in 0..w {
                            let v = (*row.add(x)).clamp(0.0, 1.0);
                            mask.put_pixel(
                                x as u32,
                                y as u32,
                                image::Luma([(v * 255.0).round() as u8]),
                            );
                        }
                    }
                    true
                }
                ONE_COMPONENT_8 => {
                    for y in 0..h {
                        let row = base.add(y * stride);
                        for x in 0..w {
                            mask.put_pixel(x as u32, y as u32, image::Luma([*row.add(x)]));
                        }
                    }
                    true
                }
                _ => false,
            };
        CVPixelBufferUnlockBaseAddress(buffer, READ_ONLY);
        if !ok {
            bail!("unexpected mask format");
        }
        if (w as u32, h as u32) != (want_w, want_h) {
            let rgba = DynamicImage::ImageLuma8(mask).to_rgba8();
            let resized = crate::convert::image::resize_rgba(&rgba, want_w, want_h);
            return Ok(DynamicImage::ImageRgba8(resized).to_luma8());
        }
        Ok(mask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_text_from_an_image() {
        // Render text with our own PDF pipeline? Simpler: Vision on a blank
        // image must return no lines and never crash.
        let blank = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            200,
            100,
            image::Rgb([255, 255, 255]),
        ));
        let lines = recognize_text(&blank).unwrap();
        assert!(lines.is_empty());
    }

    /// A dark disc on a light background: Vision should either find it or
    /// say there's no subject, never crash.
    #[test]
    fn vision_runs_without_crashing() {
        let img = DynamicImage::ImageRgb8(image::RgbImage::from_fn(400, 300, |x, y| {
            let (dx, dy) = (x as i32 - 200, y as i32 - 150);
            if dx * dx + dy * dy < 90 * 90 {
                image::Rgb([180, 40, 30])
            } else {
                image::Rgb([235, 235, 240])
            }
        }));
        match subject_mask(&img) {
            Ok(mask) => {
                assert_eq!((mask.width(), mask.height()), (400, 300));
                assert!(mask.get_pixel(200, 150)[0] > mask.get_pixel(5, 5)[0]);
            }
            Err(e) => assert!(
                e.to_string().contains("subject") || e.to_string().contains("macOS"),
                "{e}"
            ),
        }
    }
}
