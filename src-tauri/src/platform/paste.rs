//! Cmd/Ctrl+V on the circle: copied files, or a copied image saved to
//! Downloads as "Clipboard <date>.png". Pasted paths are granted like drops.

use std::path::PathBuf;

use tauri::{AppHandle, Manager, State};

use crate::state::grants::Grants;

#[tauri::command]
pub fn paste_clipboard(app: AppHandle, grants: State<'_, Grants>) -> Result<Vec<String>, String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;

    let mut paths: Vec<PathBuf> = clipboard
        .get()
        .file_list()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.is_file())
        .collect();

    if paths.is_empty()
        && let Ok(text) = clipboard.get_text()
    {
        paths = text
            .lines()
            .map(|l| PathBuf::from(l.trim().trim_start_matches("file://")))
            .filter(|p| p.is_absolute() && p.is_file())
            .collect();
    }

    if paths.is_empty()
        && let Ok(img) = clipboard.get_image()
    {
        let dir = app
            .path()
            .download_dir()
            .map_err(|_| "no Downloads folder".to_string())?;
        let rgba =
            image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned())
                .ok_or("the copied image is damaged")?;
        let stamp = chrono_like_stamp();
        let out = crate::convert::output::reserve_named(&dir, &format!("Clipboard {stamp}"), "png")
            .map_err(|e| e.to_string())?;
        rgba.save_with_format(out.path(), image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        paths.push(out.keep());
    }

    if paths.is_empty() {
        return Err("Nothing to convert on the clipboard".into());
    }
    grants.add(&paths);
    Ok(paths
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect())
}

/// "2026-12-05 at 16.40.12" in local time.
fn chrono_like_stamp() -> String {
    chrono::Local::now()
        .format("%Y-%m-%d at %H.%M.%S")
        .to_string()
}
