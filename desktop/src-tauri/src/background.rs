//! Background jobs: clipboard history, scheduled backups, and folder sync.

use crate::state::{lock, with_engine, AppState, CLIPBOARD_HISTORY};
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter, Manager};

const CLIPBOARD_POLL: Duration = Duration::from_millis(800);
const BACKUP_CHECK: Duration = Duration::from_secs(30 * 60);
const SYNC_POLL: Duration = Duration::from_secs(5);

pub fn start(app: &AppHandle) {
    let a = app.clone();
    thread::spawn(move || clipboard_history(&a));
    let a = app.clone();
    thread::spawn(move || loop {
        let state = a.state::<AppState>();
        if let Ok(Err(e)) = with_engine(&state, |e| e.backup_if_due()) {
            let _ = a.emit("toast-error", format!("Automatic backup failed: {e}"));
        }
        thread::sleep(BACKUP_CHECK);
    });
    let a = app.clone();
    thread::spawn(move || sync_loop(&a));
}

/// Remembers recent clipboard texts (in memory only) for `{clipboard:N}`.
fn clipboard_history(app: &AppHandle) {
    let Ok(mut clipboard) = arboard::Clipboard::new() else { return };
    loop {
        thread::sleep(CLIPBOARD_POLL);
        let state = app.state::<AppState>();
        if state.pasting.load(Ordering::SeqCst) {
            continue;
        }
        let Ok(text) = clipboard.get_text() else { continue };
        if text.is_empty() {
            continue;
        }
        let mut history = lock(&state.clipboard_history);
        if history.front() != Some(&text) {
            history.retain(|t| t != &text);
            history.push_front(text);
            history.truncate(CLIPBOARD_HISTORY);
        }
    }
}

/// Merges with the shared folder when either side changed.
fn sync_loop(app: &AppHandle) {
    let mut last_remote: Option<SystemTime> = None;
    loop {
        thread::sleep(SYNC_POLL);
        let state = app.state::<AppState>();
        let remote = with_engine(&state, |e| e.sync_file_modified()).ok().flatten();
        let enabled = with_engine(&state, |e| e.library().settings.sync_folder.is_some()).unwrap_or(false);
        if !enabled || remote == last_remote && remote.is_some() {
            continue;
        }
        match with_engine(&state, |e| e.sync()) {
            Ok(Ok(changed)) => {
                last_remote = with_engine(&state, |e| e.sync_file_modified()).ok().flatten();
                if changed {
                    let _ = app.emit("library-changed", ());
                    crate::hotkeys::register_all(app);
                }
            }
            Ok(Err(e)) => {
                let _ = app.emit("toast-error", format!("Sync failed: {e}"));
                thread::sleep(SYNC_POLL * 6);
            }
            Err(_) => {}
        }
    }
}

/// Runs a sync right away (after a local save), ignoring the poll interval.
pub fn sync_now(app: &AppHandle) -> Result<bool, String> {
    let state = app.state::<AppState>();
    with_engine(&state, |e| e.sync())?
}
