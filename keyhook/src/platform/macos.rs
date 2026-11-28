//! macOS backend: a listen-only CGEventTap on its own run-loop thread, and CGEventPost for output.

use crate::{key_gap, Callback, Key, KeyEvent, Permissions, Shortcut};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::number::CFNumber;
use std::sync::Mutex;
use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use std::ffi::c_void;
use std::process::Command;
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::thread;

type CGEventRef = *mut c_void;
type CFMachPortRef = *mut c_void;
type CFRunLoopSourceRef = *mut c_void;
type CFRunLoopRef = *mut c_void;
type TapCallback = extern "C" fn(*mut c_void, u32, CGEventRef, *mut c_void) -> CGEventRef;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn CGEventTapCreate(tap: u32, place: u32, options: u32, mask: u64, cb: TapCallback, info: *mut c_void) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
    fn CGEventGetFlags(event: CGEventRef) -> u64;
    fn CGEventSetFlags(event: CGEventRef, flags: u64);
    fn CGEventKeyboardGetUnicodeString(event: CGEventRef, max: usize, actual: *mut usize, buf: *mut u16);
    fn CGEventKeyboardSetUnicodeString(event: CGEventRef, len: usize, buf: *const u16);
    fn CGEventCreateKeyboardEvent(source: *mut c_void, keycode: u16, down: bool) -> CGEventRef;
    fn CGEventPost(tap: u32, event: CGEventRef);
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFArrayRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFMachPortCreateRunLoopSource(alloc: *const c_void, port: CFMachPortRef, order: isize) -> CFRunLoopSourceRef;
    fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: *const c_void);
    fn CFRunLoopRun();
    fn CFRunLoopStop(rl: CFRunLoopRef);
    fn CFRelease(cf: *const c_void);
    static kCFRunLoopCommonModes: *const c_void;
}

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

/// Stamped into kCGEventSourceUserData of every event we post ("XTEX").
const MARKER: i64 = 0x5854_4558;

const FIELD_KEYCODE: u32 = 9;
const FIELD_USER_DATA: u32 = 42;
const SESSION_TAP: u32 = 1;
const HID_TAP: u32 = 0;
const HEAD_INSERT: u32 = 0;
const LISTEN_ONLY: u32 = 1;

const EV_LEFT_DOWN: u32 = 1;
const EV_RIGHT_DOWN: u32 = 3;
const EV_KEY_DOWN: u32 = 10;
const EV_OTHER_DOWN: u32 = 25;
const EV_TAP_DISABLED_TIMEOUT: u32 = 0xFFFF_FFFE;
const EV_TAP_DISABLED_USER: u32 = 0xFFFF_FFFF;

const FLAG_SHIFT: u64 = 0x0002_0000;
const FLAG_CONTROL: u64 = 0x0004_0000;
const FLAG_OPTION: u64 = 0x0008_0000;
const FLAG_COMMAND: u64 = 0x0010_0000;

const KC_C: u16 = 8;
const KC_V: u16 = 9;
const KC_DELETE: u16 = 51;
const KC_LEFT: u16 = 123;
const WINDOW_LIST_ON_SCREEN: u32 = 1 << 0;
const WINDOW_LIST_EXCLUDE_DESKTOP: u32 = 1 << 4;
/// Escape, Home, PageUp, ForwardDelete, End, PageDown, arrows.
const RESET_KEYS: [i64; 10] = [53, 115, 116, 117, 119, 121, 123, 124, 125, 126];

static TAP: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static RUN_LOOP: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static CALLBACK: Mutex<Option<Callback>> = Mutex::new(None);

pub fn listen(callback: Callback) -> Result<(), String> {
    if !TAP.load(Ordering::SeqCst).is_null() {
        return Ok(());
    }
    *CALLBACK.lock().unwrap_or_else(|p| p.into_inner()) = Some(callback.clone());
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    thread::Builder::new()
        .name("keyhook-tap".into())
        .spawn(move || run_tap(callback, ready_tx))
        .map_err(|e| e.to_string())?;
    ready_rx.recv().map_err(|e| e.to_string())?
}

fn run_tap(callback: Callback, ready: std::sync::mpsc::Sender<Result<(), String>>) {
    let mask = [EV_KEY_DOWN, EV_LEFT_DOWN, EV_RIGHT_DOWN, EV_OTHER_DOWN].iter().fold(0u64, |m, t| m | (1 << t));
    let info = Box::into_raw(Box::new(callback)) as *mut c_void;
    // SAFETY: plain CoreGraphics/CoreFoundation calls; `info` lives for the rest of the process.
    unsafe {
        let tap = CGEventTapCreate(SESSION_TAP, HEAD_INSERT, LISTEN_ONLY, mask, on_event, info);
        if tap.is_null() {
            drop(Box::from_raw(info as *mut Callback));
            let _ = ready.send(Err("macOS refused the keyboard tap. Grant Input Monitoring in System Settings.".into()));
            return;
        }
        TAP.store(tap, Ordering::SeqCst);
        RUN_LOOP.store(CFRunLoopGetCurrent(), Ordering::SeqCst);
        let source = CFMachPortCreateRunLoopSource(ptr::null(), tap, 0);
        CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopCommonModes);
        CGEventTapEnable(tap, true);
        let _ = ready.send(Ok(()));
        CFRunLoopRun();
        // Stopped by `restart`: tear down this tap.
        CGEventTapEnable(tap, false);
        CFRelease(source);
        CFRelease(tap);
    }
}

pub fn restart() -> Result<(), String> {
    let run_loop = RUN_LOOP.swap(ptr::null_mut(), Ordering::SeqCst);
    if !run_loop.is_null() {
        // SAFETY: the run loop belongs to our tap thread and outlives this call.
        unsafe { CFRunLoopStop(run_loop) };
    }
    TAP.store(ptr::null_mut(), Ordering::SeqCst);
    let callback = CALLBACK.lock().unwrap_or_else(|p| p.into_inner()).clone().ok_or("The listener was never started.")?;
    listen(callback)
}

extern "C" fn on_event(_proxy: *mut c_void, kind: u32, event: CGEventRef, info: *mut c_void) -> CGEventRef {
    // SAFETY: `info` is the leaked Callback from `run_tap`; `event` is valid for this call.
    let callback = unsafe { &*(info as *const Callback) };
    match kind {
        EV_TAP_DISABLED_TIMEOUT | EV_TAP_DISABLED_USER => unsafe { CGEventTapEnable(TAP.load(Ordering::SeqCst), true) },
        EV_KEY_DOWN => {
            if let Some(ev) = unsafe { translate(event) } {
                callback(ev);
            }
        }
        _ => callback(KeyEvent::Reset),
    }
    event
}

unsafe fn translate(event: CGEventRef) -> Option<KeyEvent> {
    if CGEventGetIntegerValueField(event, FIELD_USER_DATA) == MARKER {
        return None;
    }
    if CGEventGetFlags(event) & (FLAG_COMMAND | FLAG_CONTROL) != 0 {
        return Some(KeyEvent::Reset);
    }
    let shift = CGEventGetFlags(event) & FLAG_SHIFT != 0;
    let keycode = CGEventGetIntegerValueField(event, FIELD_KEYCODE);
    if keycode == i64::from(KC_DELETE) {
        return Some(KeyEvent::Backspace);
    }
    if RESET_KEYS.contains(&keycode) {
        return Some(KeyEvent::Reset);
    }
    let mut buf = [0u16; 8];
    let mut len = 0usize;
    CGEventKeyboardGetUnicodeString(event, buf.len(), &mut len, buf.as_mut_ptr());
    if len == 0 {
        return None;
    }
    Some(KeyEvent::Text { text: String::from_utf16_lossy(&buf[..len]), shift })
}

pub struct Keys;

fn keycode(key: Key) -> u16 {
    match key {
        Key::Backspace => KC_DELETE,
        Key::Delete => 117,
        Key::Left => KC_LEFT,
        Key::Right => 124,
        Key::Down => 125,
        Key::Up => 126,
        Key::Home => 115,
        Key::End => 119,
        Key::Tab => 48,
        Key::Enter => 36,
        Key::Escape => 53,
        Key::Space => 49,
    }
}

impl Keys {
    pub fn new() -> Result<Keys, String> {
        Ok(Keys)
    }

    pub fn tap(&self, key: Key, times: usize, shift: bool, delay_ms: u32) {
        let flags = if shift { FLAG_SHIFT } else { 0 };
        for _ in 0..times {
            post(keycode(key), flags, None);
            key_gap(delay_ms);
        }
    }

    pub fn type_text(&self, text: &str, delay_ms: u32) -> bool {
        for ch in text.chars() {
            let mut units = [0u16; 2];
            post(0, 0, Some(ch.encode_utf16(&mut units)));
            key_gap(delay_ms);
        }
        true
    }

    pub fn shortcut(&self, shortcut: Shortcut) {
        match shortcut {
            Shortcut::Copy => post(KC_C, FLAG_COMMAND, None),
            Shortcut::Paste => post(KC_V, FLAG_COMMAND, None),
            Shortcut::PasteMatchStyle => post(KC_V, FLAG_COMMAND | FLAG_OPTION | FLAG_SHIFT, None),
        }
    }
}

/// Posts a key down + up, tagged with MARKER, optionally carrying a Unicode string.
fn post(code: u16, flags: u64, text: Option<&[u16]>) {
    for down in [true, false] {
        // SAFETY: the event is created, configured, posted and released within this block.
        unsafe {
            let event = CGEventCreateKeyboardEvent(ptr::null_mut(), code, down);
            if event.is_null() {
                continue;
            }
            CGEventSetIntegerValueField(event, FIELD_USER_DATA, MARKER);
            CGEventSetFlags(event, flags);
            if let Some(units) = text {
                CGEventKeyboardSetUnicodeString(event, units.len(), units.as_ptr());
            }
            CGEventPost(HID_TAP, event);
            CFRelease(event);
        }
    }
}

pub fn frontmost_app() -> Option<String> {
    // System Events would need Automation permission; lsappinfo is a quiet built-in alternative.
    let front = Command::new("lsappinfo").arg("front").output().ok()?;
    let asn = String::from_utf8_lossy(&front.stdout).trim().to_string();
    if asn.is_empty() {
        return None;
    }
    let info = Command::new("lsappinfo").args(["info", "-only", "name", &asn]).output().ok()?;
    let text = String::from_utf8_lossy(&info.stdout);
    // Output looks like: "LSDisplayName"="Terminal"
    text.split('=').nth(1).map(|v| v.trim().trim_matches('"').to_string()).filter(|s| !s.is_empty())
}

pub fn frontmost_window_title() -> Option<String> {
    // SAFETY: the returned array follows the Create rule and is wrapped (and released) by CFArray.
    let list = unsafe { CGWindowListCopyWindowInfo(WINDOW_LIST_ON_SCREEN | WINDOW_LIST_EXCLUDE_DESKTOP, 0) };
    if list.is_null() {
        return None;
    }
    let windows: CFArray<CFDictionary<CFString, core_foundation::base::CFType>> =
        unsafe { CFArray::wrap_under_create_rule(list) };
    // Windows are ordered front to back; the first normal-layer window belongs to the focused app.
    windows.iter().find_map(|w| {
        let layer = w.find(CFString::new("kCGWindowLayer"))?.downcast::<CFNumber>()?.to_i64()?;
        if layer != 0 {
            return None;
        }
        let name = w.find(CFString::new("kCGWindowName"))?.downcast::<CFString>()?.to_string();
        Some(name).filter(|n| !n.is_empty())
    })
}

pub fn secure_input_active() -> bool {
    // SAFETY: no arguments, no side effects.
    unsafe { IsSecureEventInputEnabled() != 0 }
}

pub fn permissions() -> Permissions {
    // SAFETY: read-only permission queries.
    let (listen, inject) = unsafe { (CGPreflightListenEventAccess(), AXIsProcessTrusted()) };
    let (listen_name, inject_name) = (LISTEN_PANE_NAME, inject_pane_name());
    let missing: Vec<&str> = [(!listen).then_some(listen_name), (!inject).then_some(inject_name)].into_iter().flatten().collect();
    let hint = (!missing.is_empty())
        .then(|| format!("Allow SnipDesk under System Settings → Privacy & Security → {}.", missing.join(" and ")));
    Permissions { listen, inject, hint, listen_name, inject_name }
}

const LISTEN_PANE_NAME: &str = "Input Monitoring";
/// macOS 27 renamed the Accessibility pane.
const DEVICE_CONTROL_MACOS: u32 = 27;

fn inject_pane_name() -> &'static str {
    if macos_major() >= DEVICE_CONTROL_MACOS { "Device Control and Data Access" } else { "Accessibility" }
}

fn macos_major() -> u32 {
    static MAJOR: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MAJOR.get_or_init(|| {
        Command::new("sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|v| v.trim().split('.').next()?.parse().ok())
            .unwrap_or(0)
    })
}

pub fn request_permissions() {
    let options = CFDictionary::from_CFType_pairs(&[(
        CFString::new("AXTrustedCheckOptionPrompt").as_CFType(),
        CFBoolean::true_value().as_CFType(),
    )]);
    // SAFETY: `options` is a valid CFDictionary for the duration of the call.
    unsafe {
        CGRequestListenEventAccess();
        AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef() as *const c_void);
    }
}

pub fn reset_permissions(bundle_id: &str) -> Result<(), String> {
    for service in ["Accessibility", "ListenEvent"] {
        let status = Command::new("tccutil").args(["reset", service, bundle_id]).status().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("Couldn't reset the {service} permission."));
        }
    }
    Ok(())
}

pub fn open_permission_settings(which: Option<crate::Permission>) {
    let which = which.unwrap_or_else(|| {
        // SAFETY: read-only permission query.
        if unsafe { AXIsProcessTrusted() } { crate::Permission::Listen } else { crate::Permission::Inject }
    });
    let pane = match which {
        crate::Permission::Listen => "Privacy_ListenEvent",
        crate::Permission::Inject => "Privacy_Accessibility",
    };
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{pane}");
    let _ = Command::new("open").arg(url).spawn();
}
