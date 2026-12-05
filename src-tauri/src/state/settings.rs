//! User settings from the tray: JPEG quality, default resize, output folder.

use std::sync::RwLock;

use serde::{Deserialize, Serialize};

use super::store;
use crate::convert::{image, output};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub jpg_quality: u8,
    /// Longest side for converted photos; 0 keeps the original size.
    pub max_side: u32,
    /// Save results next to the original (false) or in Downloads (true).
    pub to_downloads: bool,
    /// Transcribe with Whisper large-v3-turbo instead of small.
    pub accurate_speech: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            jpg_quality: image::JPEG_QUALITY,
            max_side: 0,
            to_downloads: false,
            accurate_speech: false,
        }
    }
}

static CURRENT: RwLock<Option<Settings>> = RwLock::new(None);
static DOWNLOADS: RwLock<Option<std::path::PathBuf>> = RwLock::new(None);
const FILE: &str = "settings.json";

pub fn init(downloads: Option<std::path::PathBuf>) {
    *DOWNLOADS.write().unwrap_or_else(|e| e.into_inner()) = downloads;
    apply(store::load(FILE));
}

pub fn get() -> Settings {
    CURRENT
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

pub fn update(f: impl FnOnce(&mut Settings)) {
    let mut s = get();
    f(&mut s);
    store::save(FILE, &s);
    apply(s);
}

/// Push settings into the converters.
fn apply(s: Settings) {
    image::set_defaults(s.jpg_quality, s.max_side);
    let dir = if s.to_downloads {
        DOWNLOADS.read().unwrap_or_else(|e| e.into_inner()).clone()
    } else {
        None
    };
    output::set_default_dir(dir);
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(s);
}
