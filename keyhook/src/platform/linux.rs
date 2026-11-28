//! Linux backend (X11 and Wayland): reads physical keyboards through evdev, translates keycodes
//! with xkbcommon using the system layout (XKB_DEFAULT_* env vars), and injects through a uinput
//! virtual keyboard. Text is always pasted, since uinput can only press physical keys.
//!
//! Requires read access to /dev/input/event* and write access to /dev/uinput, e.g.
//! `sudo usermod -aG input $USER` plus a udev rule for uinput (see README).

use crate::{key_gap, Callback, Key, KeyEvent, Permissions, Shortcut};
use evdev::uinput::{VirtualDevice, VirtualDeviceBuilder};
use evdev::{AttributeSet, Device, EventType, InputEvent, InputEventKind, Key as EvKey};
use std::fs::OpenOptions;
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, SystemTime};
use xkbcommon::xkb;

const VIRTUAL_NAME: &str = "SnipDesk virtual keyboard";
/// evdev keycodes are offset by 8 in the XKB keycode space.
const XKB_OFFSET: u32 = 8;
const KEY_GAP: Duration = Duration::from_millis(2);

const RESET_KEYS: [EvKey; 9] = [
    EvKey::KEY_LEFT, EvKey::KEY_RIGHT, EvKey::KEY_UP, EvKey::KEY_DOWN, EvKey::KEY_ESC,
    EvKey::KEY_HOME, EvKey::KEY_END, EvKey::KEY_PAGEUP, EvKey::KEY_PAGEDOWN,
];
const MOUSE_BUTTONS: [EvKey; 3] = [EvKey::BTN_LEFT, EvKey::BTN_RIGHT, EvKey::BTN_MIDDLE];
/// Touchpad taps click in libinput, not in the kernel, so they never send BTN_LEFT here. A touch
/// released within libinput's tap timeout (180 ms) is taken as a tap; longer ones only move the
/// pointer and keep the buffer (a resting palm shouldn't break an abbreviation either).
const TAP_MAX: Duration = Duration::from_millis(200);

const GROUP_HINT: &str = "Add your user to the input group (sudo usermod -aG input $USER), \
allow /dev/uinput (see README), then log out and back in.";

enum DeviceKind {
    Keyboard,
    Mouse,
}

fn classify(device: &Device) -> Option<DeviceKind> {
    if device.name() == Some(VIRTUAL_NAME) {
        return None;
    }
    let keys = device.supported_keys()?;
    if keys.contains(EvKey::KEY_A) && keys.contains(EvKey::KEY_ENTER) {
        Some(DeviceKind::Keyboard)
    } else if keys.contains(EvKey::BTN_LEFT) {
        Some(DeviceKind::Mouse)
    } else {
        None
    }
}

fn input_devices() -> Vec<(PathBuf, Device, DeviceKind)> {
    evdev::enumerate()
        .filter_map(|(path, device)| classify(&device).map(|kind| (path, device, kind)))
        .collect()
}

pub fn listen(callback: Callback) -> Result<(), String> {
    let devices = input_devices();
    if !devices.iter().any(|(_, _, k)| matches!(k, DeviceKind::Keyboard)) {
        return Err(format!("No readable keyboard found. {GROUP_HINT}"));
    }
    for (path, device, kind) in devices {
        let cb = callback.clone();
        let name = format!("keyhook-{}", path.display());
        let spawned = thread::Builder::new().name(name).spawn(move || match kind {
            DeviceKind::Keyboard => read_keyboard(device, cb),
            DeviceKind::Mouse => read_mouse(device, cb),
        });
        spawned.map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn read_mouse(mut device: Device, callback: Callback) {
    let mut touch_start = None;
    while let Ok(events) = device.fetch_events() {
        let mut reset = false;
        for e in events {
            let InputEventKind::Key(k) = e.kind() else { continue };
            if MOUSE_BUTTONS.contains(&k) {
                reset |= e.value() == 1;
            } else if k == EvKey::BTN_TOUCH {
                reset |= tap_ended(&mut touch_start, e.value(), e.timestamp());
            }
        }
        if reset {
            callback(KeyEvent::Reset);
        }
    }
}

/// Tracks a touchpad touch (BTN_TOUCH 1 = finger down, 0 = up); true when one ends as a tap.
fn tap_ended(start: &mut Option<SystemTime>, value: i32, at: SystemTime) -> bool {
    match value {
        1 => {
            *start = Some(at);
            false
        }
        0 => start.take().is_some_and(|down| at.duration_since(down).is_ok_and(|held| held <= TAP_MAX)),
        _ => false,
    }
}

fn read_keyboard(mut device: Device, callback: Callback) {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let Some(keymap) = xkb::Keymap::new_from_names(&context, "", "", "", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS)
    else {
        return;
    };
    let mut state = xkb::State::new(&keymap);
    while let Ok(events) = device.fetch_events() {
        let events: Vec<InputEvent> = events.collect();
        for event in events {
            let InputEventKind::Key(key) = event.kind() else { continue };
            let code = xkb::Keycode::from(u32::from(key.code()) + XKB_OFFSET);
            match event.value() {
                0 => {
                    state.update_key(code, xkb::KeyDirection::Up);
                }
                1 | 2 => {
                    if event.value() == 1 {
                        state.update_key(code, xkb::KeyDirection::Down);
                    }
                    if let Some(ev) = translate(&state, key, code) {
                        callback(ev);
                    }
                }
                _ => {}
            }
        }
    }
}

fn translate(state: &xkb::State, key: EvKey, code: xkb::Keycode) -> Option<KeyEvent> {
    // Ctrl, Alt (Alt+Tab) and Super are shortcuts. AltGr is ISO_Level3_Shift (Mod5), not Alt,
    // so it still types characters.
    let shortcut = [xkb::MOD_NAME_CTRL, xkb::MOD_NAME_ALT, xkb::MOD_NAME_LOGO]
        .iter()
        .any(|m| state.mod_name_is_active(m, xkb::STATE_MODS_EFFECTIVE));
    if shortcut {
        return Some(KeyEvent::Reset);
    }
    if key == EvKey::KEY_BACKSPACE {
        return Some(KeyEvent::Backspace);
    }
    if RESET_KEYS.contains(&key) || key == EvKey::KEY_DELETE {
        return Some(KeyEvent::Reset);
    }
    let text = state.key_get_utf8(code);
    if text.is_empty() || text.chars().all(|c| c.is_control() && c != '\r' && c != '\n' && c != '\t') {
        return None;
    }
    let shift = state.mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE);
    Some(KeyEvent::Text { text, shift })
}

pub struct Keys {
    device: Mutex<VirtualDevice>,
}

fn ev_key(key: Key) -> EvKey {
    match key {
        Key::Backspace => EvKey::KEY_BACKSPACE,
        Key::Delete => EvKey::KEY_DELETE,
        Key::Left => EvKey::KEY_LEFT,
        Key::Right => EvKey::KEY_RIGHT,
        Key::Up => EvKey::KEY_UP,
        Key::Down => EvKey::KEY_DOWN,
        Key::Home => EvKey::KEY_HOME,
        Key::End => EvKey::KEY_END,
        Key::Tab => EvKey::KEY_TAB,
        Key::Enter => EvKey::KEY_ENTER,
        Key::Escape => EvKey::KEY_ESC,
        Key::Space => EvKey::KEY_SPACE,
    }
}

const ALL_KEYS: [Key; 12] = [
    Key::Backspace, Key::Delete, Key::Left, Key::Right, Key::Up, Key::Down,
    Key::Home, Key::End, Key::Tab, Key::Enter, Key::Escape, Key::Space,
];

impl Keys {
    pub fn new() -> Result<Keys, String> {
        let mut keys = AttributeSet::<EvKey>::new();
        for key in ALL_KEYS {
            keys.insert(ev_key(key));
        }
        for key in [EvKey::KEY_LEFTCTRL, EvKey::KEY_LEFTSHIFT, EvKey::KEY_C, EvKey::KEY_V] {
            keys.insert(key);
        }
        let device = VirtualDeviceBuilder::new()
            .and_then(|b| b.name(VIRTUAL_NAME).with_keys(&keys))
            .and_then(|b| b.build())
            .map_err(|e| format!("Couldn't create a virtual keyboard: {e}. {GROUP_HINT}"))?;
        // Give the compositor a moment to register the new device before first use.
        thread::sleep(Duration::from_millis(200));
        Ok(Keys { device: Mutex::new(device) })
    }

    fn press(&self, key: EvKey, value: i32) {
        let mut device = self.device.lock().unwrap_or_else(|p| p.into_inner());
        let _ = device.emit(&[InputEvent::new(EventType::KEY, key.code(), value)]);
        thread::sleep(KEY_GAP);
    }

    fn chord(&self, modifiers: &[EvKey], key: EvKey) {
        for m in modifiers {
            self.press(*m, 1);
        }
        self.press(key, 1);
        self.press(key, 0);
        for m in modifiers.iter().rev() {
            self.press(*m, 0);
        }
    }

    pub fn tap(&self, key: Key, times: usize, shift: bool, delay_ms: u32) {
        let modifiers: &[EvKey] = if shift { &[EvKey::KEY_LEFTSHIFT] } else { &[] };
        for _ in 0..times {
            self.chord(modifiers, ev_key(key));
            key_gap(delay_ms);
        }
    }

    /// uinput can't type arbitrary characters; the caller falls back to pasting.
    pub fn type_text(&self, _text: &str, _delay_ms: u32) -> bool {
        false
    }

    pub fn shortcut(&self, shortcut: Shortcut) {
        match shortcut {
            Shortcut::Copy => self.chord(&[EvKey::KEY_LEFTCTRL], EvKey::KEY_C),
            Shortcut::Paste => self.chord(&[EvKey::KEY_LEFTCTRL], EvKey::KEY_V),
            Shortcut::PasteMatchStyle => self.chord(&[EvKey::KEY_LEFTCTRL, EvKey::KEY_LEFTSHIFT], EvKey::KEY_V),
        }
    }
}

/// Each device thread blocks on its own reads; nothing needs re-creating on Linux.
pub fn restart() -> Result<(), String> {
    Ok(())
}

pub fn frontmost_window_title() -> Option<String> {
    None
}

pub fn frontmost_app() -> Option<String> {
    None
}

pub fn secure_input_active() -> bool {
    false
}

pub fn permissions() -> Permissions {
    let listen = input_devices().iter().any(|(_, _, k)| matches!(k, DeviceKind::Keyboard));
    let inject = OpenOptions::new().write(true).open("/dev/uinput").is_ok();
    let hint = (!listen || !inject).then(|| GROUP_HINT.to_string());
    Permissions { listen, inject, hint, listen_name: "", inject_name: "" }
}

pub fn request_permissions() {}

pub fn open_permission_settings(_which: Option<crate::Permission>) {}

pub fn reset_permissions(_bundle_id: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_millis(n)
    }

    #[test]
    fn short_touch_is_a_tap() {
        let mut start = None;
        assert!(!tap_ended(&mut start, 1, ms(1000)));
        assert!(tap_ended(&mut start, 0, ms(1090)));
    }

    #[test]
    fn long_touch_only_moves_the_pointer() {
        let mut start = None;
        tap_ended(&mut start, 1, ms(1000));
        assert!(!tap_ended(&mut start, 0, ms(1600)));
    }

    #[test]
    fn release_without_a_seen_touch_is_not_a_tap() {
        let mut start = None;
        assert!(!tap_ended(&mut start, 0, ms(1000)));
        tap_ended(&mut start, 1, ms(2000));
        tap_ended(&mut start, 0, ms(2050));
        assert!(!tap_ended(&mut start, 0, ms(2060)));
    }
}
