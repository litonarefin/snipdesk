//! Global shortcuts from the library: search palette, toggle, snippet-from-selection,
//! per-snippet insertion and per-group palettes.

use crate::popups;
use crate::state::{lock, with_engine, AppState};
use std::collections::HashMap;
use std::thread;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};
use uuid::Uuid;

#[derive(Debug, Clone, Copy)]
pub enum HotkeyAction {
    Search { group: Option<Uuid> },
    Toggle,
    FromSelection,
    Snippet(Uuid),
}

/// Re-registers every shortcut. Returns human-readable problems (invalid or taken shortcuts).
pub fn register_all(app: &AppHandle) -> Vec<String> {
    let state = app.state::<AppState>();
    let wanted: Vec<(String, HotkeyAction)> = with_engine(&state, |e| {
        let lib = e.library();
        let h = &lib.settings.hotkeys;
        let mut out = Vec::new();
        out.extend(h.search.clone().map(|k| (k, HotkeyAction::Search { group: None })));
        out.extend(h.toggle.clone().map(|k| (k, HotkeyAction::Toggle)));
        out.extend(h.from_selection.clone().map(|k| (k, HotkeyAction::FromSelection)));
        out.extend(lib.groups.iter().filter_map(|g| g.hotkey.clone().map(|k| (k, HotkeyAction::Search { group: Some(g.id) }))));
        out.extend(lib.snippets.iter().filter_map(|s| s.hotkey.clone().map(|k| (k, HotkeyAction::Snippet(s.id)))));
        out
    })
    .unwrap_or_default();

    let manager = app.global_shortcut();
    let _ = manager.unregister_all();
    // Built without holding `state.hotkeys`: `register` waits for the main thread, and `handle`
    // (on the main thread) locks the map, so holding it here would deadlock on a key press.
    let mut map = HashMap::new();
    let mut problems = Vec::new();
    for (text, action) in wanted.into_iter().filter(|(k, _)| !k.trim().is_empty()) {
        match text.parse::<Shortcut>() {
            Ok(shortcut) if map.contains_key(&shortcut.id()) => problems.push(format!("{text} is used twice")),
            Ok(shortcut) => match manager.register(shortcut) {
                Ok(()) => {
                    map.insert(shortcut.id(), action);
                }
                Err(e) => problems.push(format!("{text}: {e}")),
            },
            Err(e) => problems.push(format!("{text}: {e}")),
        }
    }
    *lock(&state.hotkeys) = map;
    problems
}

pub fn handle(app: &AppHandle, shortcut: &Shortcut, event: ShortcutEvent) {
    if event.state() != ShortcutState::Pressed {
        return;
    }
    let state = app.state::<AppState>();
    let Some(action) = lock(&state.hotkeys).get(&shortcut.id()).copied() else { return };
    let app = app.clone();
    match action {
        HotkeyAction::Search { group } => popups::open_palette(&app, group),
        HotkeyAction::Toggle => crate::tray::toggle_enabled(&app),
        HotkeyAction::FromSelection => {
            thread::spawn(move || {
                if let Err(e) = crate::commands::snippet_from_selection(&app) {
                    let _ = app.emit("toast-error", e);
                }
            });
        }
        HotkeyAction::Snippet(id) => {
            thread::spawn(move || {
                // Let the user release the shortcut's modifier keys first.
                thread::sleep(std::time::Duration::from_millis(250));
                if let Err(e) = popups::run_insert_flow(&app, id, "", 0, None) {
                    let _ = app.emit("toast-error", e);
                }
            });
        }
    }
}
