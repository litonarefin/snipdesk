//! Shared app state. The engine is `None` while an encrypted library is locked.

use expand_core::Engine;
use keyhook::Injector;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};

/// How many recent clipboard texts `{clipboard:N}` can reach.
pub const CLIPBOARD_HISTORY: usize = 10;

pub type FormReply = Option<HashMap<String, String>>;

pub struct AppState {
    pub engine: Mutex<Option<Engine>>,
    pub data_dir: PathBuf,
    pub listener_error: Mutex<Option<String>>,
    /// True once the keyboard hook is running (macOS may still report Input Monitoring as off).
    pub listening: AtomicBool,
    pub injector: Mutex<Option<Arc<Injector>>>,
    /// Newest first; in memory only.
    pub clipboard_history: Mutex<VecDeque<String>>,
    /// Set while we put temporary content on the clipboard, so history ignores it.
    pub pasting: AtomicBool,
    /// Waiting fill-in form, answered by the form window.
    pub pending_form: Mutex<Option<Sender<FormReply>>>,
    /// Characters typed before the palette opened ("search by last typed letters").
    pub palette_erase: Mutex<usize>,
    /// Hotkey id → action.
    pub hotkeys: Mutex<HashMap<u32, crate::hotkeys::HotkeyAction>>,
    /// Last open request per popup, fetched by a popup window that was built after it was sent.
    pub popup_payloads: Mutex<HashMap<String, serde_json::Value>>,
    /// Where an unreadable library was set aside at launch; the main window shows a notice until it's dismissed.
    pub unreadable_library: Mutex<Option<String>>,
}

impl AppState {
    pub fn new(engine: Option<Engine>, data_dir: PathBuf) -> AppState {
        AppState {
            engine: Mutex::new(engine),
            data_dir,
            listener_error: Mutex::new(None),
            listening: AtomicBool::new(false),
            injector: Mutex::new(None),
            clipboard_history: Mutex::new(VecDeque::new()),
            pasting: AtomicBool::new(false),
            pending_form: Mutex::new(None),
            palette_erase: Mutex::new(0),
            hotkeys: Mutex::new(HashMap::new()),
            popup_payloads: Mutex::new(HashMap::new()),
            unreadable_library: Mutex::new(None),
        }
    }
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Runs `f` with the unlocked engine, or fails with a friendly message.
pub fn with_engine<R>(state: &AppState, f: impl FnOnce(&mut Engine) -> R) -> Result<R, String> {
    let mut guard = lock(&state.engine);
    let engine = guard.as_mut().ok_or("Your snippet library is locked. Unlock it first.")?;
    Ok(f(engine))
}
