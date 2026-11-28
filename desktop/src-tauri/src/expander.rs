//! Connects the OS keyboard hook to the matcher and performs expansions on a worker thread.

use crate::insert;
use crate::popups;
use crate::state::{lock, with_engine, AppState};
use expand_core::matcher::{Correction, Hit, Match};
use keyhook::{Injector, KeyEvent, Step};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// Lets the triggering keystroke reach the target app before we start deleting.
const INJECT_DELAY: Duration = Duration::from_millis(30);
/// How often to retry starting the hook while permissions are missing.
const RETRY_INTERVAL: Duration = Duration::from_secs(2);

/// Diagnostic logging to stderr, enabled with `SNIPDESK_DEBUG=1`.
pub fn debug_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SNIPDESK_DEBUG").is_some())
}

macro_rules! debug_log {
    ($($arg:tt)*) => { if debug_enabled() { eprintln!("[snipdesk] {}", format!($($arg)*)); } };
}

/// Starts the listener, retrying in the background until permissions allow it.
pub fn start(app: AppHandle) {
    thread::spawn(move || loop {
        let state = app.state::<AppState>();
        let result = try_start(&app);
        debug_log!("listener start: {:?}", result);
        let error = result.as_ref().err().cloned();
        // Only tell the UI when the status actually changes; retries happen every few seconds.
        let changed = {
            let mut current = lock(&state.listener_error);
            let changed = *current != error;
            *current = error;
            changed
        };
        if changed {
            let _ = app.emit("status-changed", ());
        }
        if result.is_ok() {
            state.listening.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = app.emit("status-changed", ());
            return;
        }
        thread::sleep(RETRY_INTERVAL);
    });
}

fn try_start(app: &AppHandle) -> Result<(), String> {
    let perms = keyhook::permissions();
    let hint = || perms.hint.clone().unwrap_or_else(|| "Keyboard permissions are missing.".into());
    // Accessibility is reported live; the Input Monitoring check often stays false until relaunch,
    // so instead of trusting it we try to create the keyboard hook and use that result.
    if !perms.inject {
        return Err(hint());
    }
    let state = app.state::<AppState>();
    if lock(&state.injector).is_none() {
        *lock(&state.injector) = Some(Arc::new(Injector::new()?));
    }
    let (tx, rx) = mpsc::channel();
    keyhook::start_listener(move |event| {
        let _ = tx.send(event);
    })
    .map_err(|e| if perms.listen { e } else { hint() })?;
    let app = app.clone();
    thread::Builder::new().name("expander".into()).spawn(move || run(rx, &app)).map_err(|e| e.to_string())?;
    Ok(())
}

fn run(events: Receiver<KeyEvent>, app: &AppHandle) {
    let state = app.state::<AppState>();
    for event in events {
        debug_log!("event: {:?}", event);
        let hit = with_engine(&state, |engine| match event {
            KeyEvent::Reset => {
                engine.reset();
                None
            }
            KeyEvent::Backspace => {
                engine.backspace();
                None
            }
            KeyEvent::Text { .. } if keyhook::secure_input_active() => {
                engine.reset();
                None
            }
            KeyEvent::Text { text, shift } => engine.feed(&text, shift),
        })
        .ok()
        .flatten();
        debug_log!("hit: {:?}", hit);
        let result = match hit {
            Some(Hit::Snippet(found)) => expand(app, &state, &found),
            Some(Hit::Correction(fix)) => correct(&state, &fix),
            None => Ok(()),
        };
        if let Err(e) = result {
            eprintln!("SnipDesk: {e}");
            let _ = app.emit("toast-error", e);
        }
    }
}

fn expand(app: &AppHandle, state: &AppState, found: &Match) -> Result<(), String> {
    thread::sleep(INJECT_DELAY);
    let frontmost = keyhook::frontmost_app();
    let needs_title = with_engine(state, |e| !e.library().settings.excluded_titles.is_empty())?;
    let title = if needs_title { keyhook::frontmost_window_title() } else { None };
    if !with_engine(state, |e| e.allowed_in(found.snippet_id, frontmost.as_deref(), title.as_deref()))? {
        debug_log!("blocked in app {:?} / title {:?}", frontmost, title);
        return Ok(());
    }
    let opts = insert::options_for(state, frontmost.as_deref());
    insert::injector(state)?.erase(found.delete_count, &opts);
    let trailing = found.delimiter.filter(|_| found.retype_delimiter);
    popups::run_insert_flow(app, found.snippet_id, &found.typed, found.delete_count, trailing)
}

fn correct(state: &AppState, fix: &Correction) -> Result<(), String> {
    thread::sleep(INJECT_DELAY);
    let opts = insert::options_for(state, keyhook::frontmost_app().as_deref());
    let injector = insert::injector(state)?;
    injector.erase(fix.delete_count, &opts);
    injector.play(&[Step::Text(fix.text.clone())], 0, &opts)
}
