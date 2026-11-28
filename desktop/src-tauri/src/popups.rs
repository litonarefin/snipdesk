//! Secondary windows: search palette, fill-in form, and the floating snippet menu,
//! plus the insert flow they share with the keyboard expander.

use crate::insert::{self, Request};
use crate::state::{lock, with_engine, AppState, FormReply};
use expand_core::template::FormField;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use uuid::Uuid;

pub const PALETTE: &str = "palette";
pub const FORM: &str = "form";
pub const FLOATING: &str = "floating";

/// Time for the OS to return focus to the previous app after we hide our window.
const FOCUS_SETTLE: Duration = Duration::from_millis(180);
const FORM_TIMEOUT: Duration = Duration::from_secs(600);
/// Fill-in window: width, the title and buttons around the fields, each field, and the tallest it gets.
const FORM_WIDTH: f64 = 480.0;
const FORM_CHROME_HEIGHT: f64 = 170.0;
const FORM_FIELD_HEIGHT: f64 = 72.0;
const FORM_MAX_HEIGHT: f64 = 640.0;

/// Sizes the fill-in window to its fields before it is shown (the page scrolls past the maximum).
fn size_form(app: &AppHandle, fields: usize) {
    let height = (FORM_CHROME_HEIGHT + FORM_FIELD_HEIGHT * fields as f64).min(FORM_MAX_HEIGHT);
    if let Some(w) = ensure(app, FORM) {
        let _ = w.set_size(tauri::LogicalSize::new(FORM_WIDTH, height));
    }
}

/// Returns the popup window, building it on first use so idle SnipDesk keeps no hidden webviews.
pub fn ensure(app: &AppHandle, label: &str) -> Option<WebviewWindow> {
    if let Some(w) = app.get_webview_window(label) {
        return Some(w);
    }
    let builder = match label {
        PALETTE => WebviewWindowBuilder::new(app, PALETTE, WebviewUrl::App("palette.html".into()))
            .title("Search snippets")
            .inner_size(620.0, 440.0)
            .decorations(false)
            .resizable(false),
        FORM => WebviewWindowBuilder::new(app, FORM, WebviewUrl::App("form.html".into()))
            .title("Fill in snippet")
            .inner_size(480.0, 520.0),
        FLOATING => WebviewWindowBuilder::new(app, FLOATING, WebviewUrl::App("floating.html".into()))
            .title("Snippets")
            .inner_size(260.0, 440.0)
            .focusable(false),
        _ => return None,
    };
    let built = builder.always_on_top(true).skip_taskbar(true).visible(false).center().build();
    built.map_err(|e| eprintln!("SnipDesk: couldn't open the {label} window: {e}")).ok()
}

/// Sends `event` to a popup, keeping the payload so a window built just now can fetch it once loaded.
pub fn send<T: Serialize>(app: &AppHandle, label: &str, event: &str, payload: T) {
    let value = serde_json::to_value(payload).unwrap_or_default();
    lock(&app.state::<AppState>().popup_payloads).insert(label.to_string(), value.clone());
    if ensure(app, label).is_some() {
        let _ = app.emit_to(label, event, value);
    }
}

/// Shows the floating menu, optionally filtered to a group.
pub fn show_floating(app: &AppHandle, group: Option<String>) {
    send(app, FLOATING, "floating-group", group);
    if let Some(w) = app.get_webview_window(FLOATING) {
        let _ = w.show();
    }
}

pub fn show_focused(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.center();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Hides `label` and gives keyboard focus back to the app the user was typing in.
pub fn hand_back_focus(app: &AppHandle, label: &str) {
    let floating_visible = app.get_webview_window(FLOATING).and_then(|w| w.is_visible().ok()).unwrap_or(false);
    let main_visible = app.get_webview_window("main").and_then(|w| w.is_visible().ok()).unwrap_or(false);
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.hide();
    }
    // macOS keeps our app active after hiding a window; hiding the app returns focus.
    #[cfg(target_os = "macos")]
    if !main_visible {
        let _ = app.hide();
    }
    let _ = main_visible;
    thread::sleep(FOCUS_SETTLE);
    if floating_visible {
        if let Some(w) = app.get_webview_window(FLOATING) {
            let _ = w.show();
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FormRequest {
    label: String,
    fields: Vec<FormField>,
}

/// Shows the fill-in form and blocks until the user submits (values) or cancels (None).
fn ask_form(app: &AppHandle, state: &AppState, label: String, fields: Vec<FormField>) -> FormReply {
    let (tx, rx) = mpsc::channel();
    *lock(&state.pending_form) = Some(tx);
    size_form(app, fields.len());
    send(app, FORM, "form-open", FormRequest { label, fields });
    show_focused(app, FORM);
    let reply = rx.recv_timeout(FORM_TIMEOUT).ok().flatten();
    *lock(&state.pending_form) = None;
    hand_back_focus(app, FORM);
    reply
}

/// Asks for fill-in values if needed, renders, inserts, and notifies the UI.
/// The abbreviation (if any) must already be erased. Runs on a background thread.
pub fn run_insert_flow(app: &AppHandle, snippet_id: Uuid, typed: &str, replaced: usize, trailing: Option<char>) -> Result<(), String> {
    let state = app.state::<AppState>();
    let frontmost = keyhook::frontmost_app();
    let opts = insert::options_for(&state, frontmost.as_deref());
    let (fields, label) = with_engine(&state, |e| {
        let label = e.library().snippet(snippet_id).map(|s| s.label.clone()).unwrap_or_default();
        (e.form_fields(snippet_id), label)
    })?;
    let values = if fields.is_empty() {
        HashMap::new()
    } else {
        match ask_form(app, &state, label, fields) {
            Some(v) => v,
            None => return Ok(()),
        }
    };
    let req = Request { snippet_id, typed, replaced_chars: replaced, trailing, values: &values };
    insert::insert(&state, &req, &opts)?;
    let _ = app.emit("expanded", snippet_id.to_string());
    Ok(())
}

/// Opens the search palette, pre-filled with the word just typed.
pub fn open_palette(app: &AppHandle, group: Option<Uuid>) {
    let state = app.state::<AppState>();
    let (word, prefix) = with_engine(&state, |e| (e.current_word(), e.library().settings.prefix.clone())).unwrap_or_default();
    let query = word.strip_prefix(prefix.as_str()).unwrap_or(&word).to_string();
    *lock(&state.palette_erase) = word.chars().count();
    #[derive(Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Open {
        query: String,
        group: Option<String>,
    }
    send(app, PALETTE, "palette-open", Open { query, group: group.map(|g| g.to_string()) });
    show_focused(app, PALETTE);
}

/// Inserts a snippet chosen in the palette. `erase_typed` removes the word that pre-filled the search.
pub fn palette_pick(app: AppHandle, snippet_id: Uuid, erase_typed: bool) {
    thread::spawn(move || {
        hand_back_focus(&app, PALETTE);
        let state = app.state::<AppState>();
        let erase = if erase_typed { std::mem::take(&mut *lock(&state.palette_erase)) } else { 0 };
        if erase > 0 {
            let opts = insert::options_for(&state, keyhook::frontmost_app().as_deref());
            if let Ok(inj) = insert::injector(&state) {
                inj.erase(erase, &opts);
            }
        }
        if let Err(e) = run_insert_flow(&app, snippet_id, "", erase, None) {
            eprintln!("SnipDesk: insert failed: {e}");
        }
    });
}
