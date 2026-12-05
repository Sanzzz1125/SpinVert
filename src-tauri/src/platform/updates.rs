//! Signed auto-updates from GitHub Releases. Checks quietly after launch and
//! once a day; when an update is ready the tray offers to install it.
//! This and confirmed model downloads are Spinvert's only network access.

use std::{sync::Mutex, time::Duration};

use tauri::{AppHandle, Runtime};
use tauri_plugin_updater::{Update, UpdaterExt};

static PENDING: Mutex<Option<Update>> = Mutex::new(None);

pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio_sleep(Duration::from_secs(10)).await;
        loop {
            check(&app).await;
            tokio_sleep(Duration::from_secs(24 * 3600)).await;
        }
    });
}

async fn tokio_sleep(d: Duration) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(d)).await;
}

async fn check<R: Runtime>(app: &AppHandle<R>) {
    let Ok(updater) = app.updater() else { return };
    if let Ok(Some(update)) = updater.check().await {
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(update);
        super::tray::refresh(app);
    }
}

/// Version waiting to be installed, for the tray label.
pub fn pending_version() -> Option<String> {
    PENDING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|u| u.version.clone())
}

pub fn install<R: Runtime>(app: &AppHandle<R>) {
    let Some(update) = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if update.download_and_install(|_, _| {}, || {}).await.is_ok() {
            app.restart();
        }
    });
}
