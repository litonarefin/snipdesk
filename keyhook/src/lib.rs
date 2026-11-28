//! Global keystroke listening and text injection for macOS, Windows and Linux (X11 + Wayland).
//!
//! - macOS: CGEventTap (listen) + CGEventPost (inject). Needs Input Monitoring + Accessibility.
//! - Windows: WH_KEYBOARD_LL / WH_MOUSE_LL hooks (listen) + SendInput (inject).
//! - Linux: evdev + xkbcommon (listen) + uinput virtual keyboard (inject). Works on X11 and Wayland;
//!   the user must be able to read `/dev/input/event*` and write `/dev/uinput` (the `input` group).
//!
//! Events we inject are tagged (macOS/Windows) or come from our own virtual device (Linux),
//! so the listener never reacts to its own output.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]
#[cfg_attr(target_os = "windows", path = "platform/windows.rs")]
#[cfg_attr(target_os = "linux", path = "platform/linux.rs")]
mod platform;

mod clipboard;
use clipboard::Saved;

/// What the listener reports to the matcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyEvent {
    /// Printable text produced by a key press (keyboard-layout aware), and whether Shift was held.
    Text { text: String, shift: bool },
    Backspace,
    /// The caret may have moved (click, arrows, shortcut, app switch): forget the buffer.
    Reset,
}

pub type Callback = Arc<dyn Fn(KeyEvent) + Send + Sync + 'static>;

/// Keys the injector can press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Tab,
    Enter,
    Escape,
    Space,
}

/// Standard editing shortcuts (Cmd on macOS, Ctrl elsewhere).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shortcut {
    Copy,
    Paste,
    /// "Paste and Match Style" / paste as plain text.
    PasteMatchStyle,
}

/// One step of an expansion.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Text(String),
    Key(Key),
    Delay(u64),
}

/// Per-app tuning for apps that drop or reorder synthetic input.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub key_delay_ms: u32,
    pub paste_delay_ms: u32,
    pub always_paste: bool,
    /// Erase by Shift+Left selection and Delete instead of repeated Backspace.
    pub left_delete: bool,
    pub paste_match_style: bool,
}

#[derive(Debug, Clone)]
pub struct Permissions {
    pub listen: bool,
    pub inject: bool,
    pub hint: Option<String>,
    /// Names of the matching System Settings panes ("Input Monitoring", "Accessibility" or, on
    /// macOS 27+, "Device Control and Data Access"); empty where the OS has no such pane.
    pub listen_name: &'static str,
    pub inject_name: &'static str,
}

/// One of the two keyboard permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    /// Reading keystrokes (macOS Input Monitoring).
    Listen,
    /// Typing and pasting (macOS Accessibility).
    Inject,
}

/// Starts listening on background threads. `callback` runs on those threads.
pub fn start_listener(callback: impl Fn(KeyEvent) + Send + Sync + 'static) -> Result<(), String> {
    platform::listen(Arc::new(callback))
}

/// Re-creates the OS hook, for when the system silently disabled it.
pub fn restart_listener() -> Result<(), String> {
    platform::restart()
}

/// Identifier of the frontmost app (app name on macOS, executable name on Windows), if known.
pub fn frontmost_app() -> Option<String> {
    platform::frontmost_app()
}

/// Title of the focused window, if the OS reveals it (macOS needs Screen Recording access).
pub fn frontmost_window_title() -> Option<String> {
    platform::frontmost_window_title()
}

/// True while a password field has secure keyboard input enabled (macOS only).
pub fn secure_input_active() -> bool {
    platform::secure_input_active()
}

pub fn permissions() -> Permissions {
    platform::permissions()
}

pub fn request_permissions() {
    platform::request_permissions()
}

/// Opens the settings page for `which`, or for whichever permission is still missing.
pub fn open_permission_settings(which: Option<Permission>) {
    platform::open_permission_settings(which)
}

/// Clears this app's keyboard permission records (macOS), for when System Settings shows them
/// switched on but they belong to an older build with a different code signature.
pub fn reset_permissions(bundle_id: &str) -> Result<(), String> {
    platform::reset_permissions(bundle_id)
}

/// Inserts expansions into the focused app.
pub struct Injector {
    keys: platform::Keys,
    clipboard: Mutex<Option<arboard::Clipboard>>,
}

/// Longest single-line text typed key-by-key; anything longer is pasted.
const TYPE_LIMIT: usize = 24;
const PASTE_SETTLE: Duration = Duration::from_millis(30);
const PASTE_RESTORE_DELAY: Duration = Duration::from_millis(180);
const COPY_WAIT: Duration = Duration::from_millis(180);

impl Injector {
    pub fn new() -> Result<Injector, String> {
        Ok(Injector { keys: platform::Keys::new()?, clipboard: Mutex::new(arboard::Clipboard::new().ok()) })
    }

    pub fn clipboard_text(&self) -> Option<String> {
        self.with_clipboard(|c| c.get_text().ok()).flatten()
    }

    /// Erases `count` characters before the caret.
    pub fn erase(&self, count: usize, opts: &Options) {
        if count == 0 {
            return;
        }
        if opts.left_delete {
            self.keys.tap(Key::Left, count, true, opts.key_delay_ms);
            self.keys.tap(Key::Delete, 1, false, opts.key_delay_ms);
        } else {
            self.keys.tap(Key::Backspace, count, false, opts.key_delay_ms);
        }
    }

    /// Plays text/key/delay steps, then moves the caret `caret_back` characters left.
    pub fn play(&self, steps: &[Step], caret_back: usize, opts: &Options) -> Result<(), String> {
        for step in steps {
            match step {
                Step::Text(text) => self.insert_text(text, opts)?,
                Step::Key(key) => self.keys.tap(*key, 1, false, opts.key_delay_ms),
                Step::Delay(ms) => thread::sleep(Duration::from_millis(*ms)),
            }
        }
        self.keys.tap(Key::Left, caret_back, false, opts.key_delay_ms);
        Ok(())
    }

    fn insert_text(&self, text: &str, opts: &Options) -> Result<(), String> {
        let short = text.chars().count() <= TYPE_LIMIT && !text.contains(['\n', '\t']);
        if short && !opts.always_paste && self.keys.type_text(text, opts.key_delay_ms) {
            return Ok(());
        }
        self.paste_with(opts, |c| c.set_text(text.to_owned()), false)
    }

    /// Pastes rich text (HTML) with a plain-text fallback for apps that don't take HTML.
    pub fn paste_html(&self, html: &str, plain: &str, opts: &Options) -> Result<(), String> {
        let html = html.to_owned();
        let plain = plain.to_owned();
        self.paste_with(opts, move |c| c.set_html(html, Some(plain)), opts.paste_match_style)
    }

    /// Pastes an RGBA image.
    pub fn paste_image(&self, width: usize, height: usize, rgba: Vec<u8>, opts: &Options) -> Result<(), String> {
        let image = arboard::ImageData { width, height, bytes: Cow::Owned(rgba) };
        self.paste_with(opts, move |c| c.set_image(image), false)
    }

    /// Pastes files (as if copied in the file manager).
    pub fn paste_files(&self, files: &[std::path::PathBuf], opts: &Options) -> Result<(), String> {
        self.paste_with(opts, |c| c.set().file_list(files), false)
    }

    /// Copies the current selection in the focused app and returns it (the clipboard is restored).
    pub fn copy_selection(&self) -> Option<String> {
        let saved = self.with_clipboard(Saved::read);
        // Clearing tells "nothing selected" apart from the old text, but only when it can go back.
        if saved.as_ref().is_some_and(Saved::restorable) {
            self.with_clipboard(|c| c.clear());
        }
        self.keys.shortcut(Shortcut::Copy);
        thread::sleep(COPY_WAIT);
        let selected = self.clipboard_text().filter(|s| !s.is_empty());
        if let Some(saved) = saved {
            self.with_clipboard(|c| saved.restore(c));
        }
        selected
    }

    /// Puts content on the clipboard, presses paste, then puts back what the clipboard held
    /// (text, rich text, a picture or files; anything else is left as the pasted content).
    fn paste_with(
        &self,
        opts: &Options,
        set: impl FnOnce(&mut arboard::Clipboard) -> Result<(), arboard::Error>,
        match_style: bool,
    ) -> Result<(), String> {
        let saved = self
            .with_clipboard(|c| {
                let saved = Saved::read(c);
                set(c).map(|()| saved)
            })
            .ok_or("Clipboard is unavailable.")?
            .map_err(|e| format!("Couldn't use the clipboard: {e}"))?;
        thread::sleep(PASTE_SETTLE);
        self.keys.shortcut(if match_style { Shortcut::PasteMatchStyle } else { Shortcut::Paste });
        thread::sleep(PASTE_RESTORE_DELAY + Duration::from_millis(u64::from(opts.paste_delay_ms)));
        self.with_clipboard(|c| saved.restore(c));
        Ok(())
    }

    fn with_clipboard<R>(&self, f: impl FnOnce(&mut arboard::Clipboard) -> R) -> Option<R> {
        let mut guard = self.clipboard.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_none() {
            *guard = arboard::Clipboard::new().ok();
        }
        guard.as_mut().map(f)
    }
}

/// Sleeps between synthetic keystrokes when an app needs it.
pub(crate) fn key_gap(delay_ms: u32) {
    if delay_ms > 0 {
        thread::sleep(Duration::from_millis(u64::from(delay_ms)));
    }
}
