//! Windows backend: low-level keyboard + mouse hooks on a message-loop thread, SendInput for output.

use crate::{key_gap, Callback, Key, KeyEvent, Permissions, Shortcut};
use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use windows_sys::Win32::Foundation::{CloseHandle, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, SendInput, ToUnicodeEx, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowTextW, GetWindowThreadProcessId, PostThreadMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN,
};

/// Stored in dwExtraInfo of every input we send ("XTEX").
const MARKER: usize = 0x5854_4558;

const VK_BACK: u16 = 0x08;
const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12;
const VK_CAPITAL: u16 = 0x14;
const VK_LWIN: u16 = 0x5B;
const VK_RWIN: u16 = 0x5C;
/// Left/right Shift, Ctrl and Alt, which ToUnicodeEx may look at besides the generic codes.
const SIDED_MODIFIERS: [u16; 6] = [0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5];
const VK_LEFT: u16 = 0x25;
const VK_C: u16 = 0x43;
const VK_V: u16 = 0x56;
/// PageUp, PageDown, End, Home, arrows, Escape, Delete.
const RESET_KEYS: [u32; 10] = [0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x1B, 0x2E];
/// ToUnicodeEx flag: don't change keyboard state (keeps dead keys working, Windows 10 1607+).
const TOUNICODE_NO_STATE_CHANGE: u32 = 0x4;

static CALLBACK: OnceLock<Mutex<Option<Callback>>> = OnceLock::new();
/// Thread id of the message loop that owns the hooks (0 = not running).
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);

fn callback_slot() -> &'static Mutex<Option<Callback>> {
    CALLBACK.get_or_init(|| Mutex::new(None))
}

pub fn listen(callback: Callback) -> Result<(), String> {
    *callback_slot().lock().unwrap_or_else(|p| p.into_inner()) = Some(callback);
    if HOOK_THREAD.load(Ordering::SeqCst) != 0 {
        return Ok(());
    }
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    thread::Builder::new()
        .name("keyhook-hooks".into())
        .spawn(move || {
            // SAFETY: hooks are installed on this thread, which then pumps messages until WM_QUIT.
            unsafe {
                let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), ptr::null_mut(), 0);
                let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), ptr::null_mut(), 0);
                if kb.is_null() || mouse.is_null() {
                    let _ = ready_tx.send(Err("Windows refused the keyboard hook.".to_string()));
                    return;
                }
                HOOK_THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
                let _ = ready_tx.send(Ok(()));
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {}
                UnhookWindowsHookEx(kb);
                UnhookWindowsHookEx(mouse);
            }
        })
        .map_err(|e| e.to_string())?;
    ready_rx.recv().map_err(|e| e.to_string())?
}

/// Windows silently removes low-level hooks that time out; re-installing them fixes it.
pub fn restart() -> Result<(), String> {
    let thread_id = HOOK_THREAD.swap(0, Ordering::SeqCst);
    if thread_id != 0 {
        // SAFETY: posting WM_QUIT to our own message-loop thread.
        unsafe { PostThreadMessageW(thread_id, WM_QUIT, 0, 0) };
    }
    let callback = callback_slot().lock().unwrap_or_else(|p| p.into_inner()).clone().ok_or("The listener was never started.")?;
    listen(callback)
}

fn emit(event: KeyEvent) {
    let cb = callback_slot().lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(cb) = cb {
        cb(event);
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && (wparam == WM_KEYDOWN as WPARAM || wparam == WM_SYSKEYDOWN as WPARAM) {
        let info = &*(lparam as *const KBDLLHOOKSTRUCT);
        if info.dwExtraInfo != MARKER {
            if let Some(ev) = translate(info) {
                emit(ev);
            }
        }
    }
    CallNextHookEx(ptr::null_mut(), code, wparam, lparam)
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wparam as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
        emit(KeyEvent::Reset);
    }
    CallNextHookEx(ptr::null_mut(), code, wparam, lparam)
}

/// Whether `vk` is held right now. The hook thread has no keyboard focus, so its own key state
/// (`GetKeyState`) stays empty; the async state is the real one. Inside the hook it does not yet
/// include the key being reported, which is fine for modifiers held before it.
fn pressed(vk: u16) -> bool {
    // SAFETY: simple state query.
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}

/// Pressing Shift, Ctrl, Alt or Caps Lock on its own types nothing and doesn't move the caret.
fn is_modifier(vk: u32) -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_CAPITAL].iter().chain(&SIDED_MODIFIERS).any(|&m| u32::from(m) == vk)
}

/// A shortcut is being pressed, not text: the Windows key, or Ctrl or Alt alone (Alt+Tab, Ctrl+V).
/// Ctrl+Alt together is AltGr on many layouts (Windows reports AltGr as both) and types characters.
fn is_shortcut(ctrl: bool, alt: bool, win: bool) -> bool {
    win || ctrl != alt
}

unsafe fn translate(info: &KBDLLHOOKSTRUCT) -> Option<KeyEvent> {
    let vk = info.vkCode;
    if vk == u32::from(VK_LWIN) || vk == u32::from(VK_RWIN) {
        return Some(KeyEvent::Reset); // Start menu or a Win+ shortcut takes the focus
    }
    if is_modifier(vk) {
        return None;
    }
    let win = pressed(VK_LWIN) || pressed(VK_RWIN);
    if is_shortcut(pressed(VK_CONTROL), pressed(VK_MENU), win) {
        return Some(KeyEvent::Reset);
    }
    if vk == u32::from(VK_BACK) {
        return Some(KeyEvent::Backspace);
    }
    if RESET_KEYS.contains(&vk) {
        return Some(KeyEvent::Reset);
    }
    let mut state = [0u8; 256];
    for key in [VK_SHIFT, VK_CONTROL, VK_MENU].into_iter().chain(SIDED_MODIFIERS) {
        if pressed(key) {
            state[usize::from(key)] = 0x80;
        }
    }
    // Caps Lock is a toggle, which only GetKeyState reports (the async state has no toggle bit).
    if GetKeyState(i32::from(VK_CAPITAL)) & 1 != 0 {
        state[usize::from(VK_CAPITAL)] = 0x01;
    }
    let layout = GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), ptr::null_mut()));
    let mut buf = [0u16; 8];
    let n = ToUnicodeEx(vk, info.scanCode, state.as_ptr(), buf.as_mut_ptr(), buf.len() as i32, TOUNICODE_NO_STATE_CHANGE, layout);
    if n <= 0 {
        return None; // dead key or no character
    }
    Some(KeyEvent::Text { text: String::from_utf16_lossy(&buf[..n as usize]), shift: pressed(VK_SHIFT) })
}

pub struct Keys;

fn vk(key: Key) -> u16 {
    match key {
        Key::Backspace => VK_BACK,
        Key::Tab => 0x09,
        Key::Enter => 0x0D,
        Key::Escape => 0x1B,
        Key::Space => 0x20,
        Key::End => 0x23,
        Key::Home => 0x24,
        Key::Left => VK_LEFT,
        Key::Up => 0x26,
        Key::Right => 0x27,
        Key::Down => 0x28,
        Key::Delete => 0x2E,
    }
}

impl Keys {
    pub fn new() -> Result<Keys, String> {
        Ok(Keys)
    }

    pub fn tap(&self, key: Key, times: usize, shift: bool, delay_ms: u32) {
        let code = vk(key);
        for _ in 0..times {
            let mut inputs = Vec::with_capacity(4);
            if shift {
                inputs.push(key_input(VK_SHIFT, 0, 0));
            }
            inputs.push(key_input(code, 0, 0));
            inputs.push(key_input(code, 0, KEYEVENTF_KEYUP));
            if shift {
                inputs.push(key_input(VK_SHIFT, 0, KEYEVENTF_KEYUP));
            }
            send(&inputs);
            key_gap(delay_ms);
        }
    }

    pub fn type_text(&self, text: &str, delay_ms: u32) -> bool {
        for ch in text.chars() {
            let mut units = [0u16; 2];
            let inputs: Vec<INPUT> = ch
                .encode_utf16(&mut units)
                .iter()
                .flat_map(|&u| [key_input(0, u, KEYEVENTF_UNICODE), key_input(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)])
                .collect();
            send(&inputs);
            key_gap(delay_ms);
        }
        true
    }

    pub fn shortcut(&self, shortcut: Shortcut) {
        let (shift, letter) = match shortcut {
            Shortcut::Copy => (false, VK_C),
            Shortcut::Paste => (false, VK_V),
            Shortcut::PasteMatchStyle => (true, VK_V),
        };
        let mut inputs = vec![key_input(VK_CONTROL, 0, 0)];
        if shift {
            inputs.push(key_input(VK_SHIFT, 0, 0));
        }
        inputs.push(key_input(letter, 0, 0));
        inputs.push(key_input(letter, 0, KEYEVENTF_KEYUP));
        if shift {
            inputs.push(key_input(VK_SHIFT, 0, KEYEVENTF_KEYUP));
        }
        inputs.push(key_input(VK_CONTROL, 0, KEYEVENTF_KEYUP));
        send(&inputs);
    }
}

fn key_input(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: MARKER } },
    }
}

fn send(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    // SAFETY: `inputs` is a valid slice of fully initialised INPUT structs.
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
}

pub fn frontmost_app() -> Option<String> {
    // SAFETY: handles are checked and closed; the buffer length is passed in and updated.
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned())
    }
}

pub fn frontmost_window_title() -> Option<String> {
    let mut buf = [0u16; 512];
    // SAFETY: the buffer length is passed in.
    let n = unsafe { GetWindowTextW(GetForegroundWindow(), buf.as_mut_ptr(), buf.len() as i32) };
    (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
}

pub fn secure_input_active() -> bool {
    false
}

pub fn permissions() -> Permissions {
    Permissions { listen: true, inject: true, hint: None, listen_name: "", inject_name: "" }
}

pub fn request_permissions() {}

pub fn open_permission_settings(_which: Option<crate::Permission>) {}

pub fn reset_permissions(_bundle_id: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_or_alt_alone_and_the_windows_key_are_shortcuts() {
        assert!(is_shortcut(true, false, false)); // Ctrl+V
        assert!(is_shortcut(false, true, false)); // Alt+Tab
        assert!(is_shortcut(false, false, true)); // Win+D
        assert!(is_shortcut(true, true, true));
    }

    #[test]
    fn plain_keys_and_altgr_type_text() {
        assert!(!is_shortcut(false, false, false));
        assert!(!is_shortcut(true, true, false)); // AltGr = Ctrl+Alt
    }

    #[test]
    fn bare_modifiers_are_ignored_but_letters_are_not() {
        for vk in [0x10, 0x11, 0x12, 0x14, 0xA0, 0xA5] {
            assert!(is_modifier(vk), "{vk:#x}");
        }
        assert!(!is_modifier(0x41)); // A
        assert!(!is_modifier(u32::from(VK_LWIN)));
    }
}
