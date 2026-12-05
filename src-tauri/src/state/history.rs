//! The last 20 batches, for the tray's Recent list and Undo.

use std::{
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use super::store;

const FILE: &str = "history.json";
const KEEP: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub at: u64,
    /// What was made, e.g. "PNG" or "Compress".
    pub label: String,
    pub outputs: Vec<String>,
    pub bytes_before: u64,
    pub bytes_after: u64,
}

static ENTRIES: Mutex<Option<Vec<Entry>>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
    let mut guard = ENTRIES.lock().unwrap_or_else(|e| e.into_inner());
    let entries = guard.get_or_insert_with(|| store::load(FILE));
    f(entries)
}

pub fn record(label: &str, outputs: &[String], bytes_before: u64, bytes_after: u64) {
    if outputs.is_empty() {
        return;
    }
    with(|e| {
        e.push(Entry {
            at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            label: label.to_string(),
            outputs: outputs.to_vec(),
            bytes_before,
            bytes_after,
        });
        let len = e.len();
        if len > KEEP {
            e.drain(..len - KEEP);
        }
        store::save(FILE, e);
    });
}

/// Newest first.
pub fn recent(n: usize) -> Vec<Entry> {
    with(|e| e.iter().rev().take(n).cloned().collect())
}

/// Move the last batch's outputs to the Trash (never the originals).
pub fn undo_last() -> Result<usize, String> {
    let Some(last) = with(|e| e.pop()) else {
        return Ok(0);
    };
    with(|e| store::save(FILE, e));
    let existing: Vec<&String> = last
        .outputs
        .iter()
        .filter(|p| store::exists(std::path::Path::new(p)))
        .collect();
    trash::delete_all(&existing).map_err(|e| format!("could not move to Trash ({e})"))?;
    Ok(existing.len())
}
