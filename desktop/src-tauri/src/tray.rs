//! System tray / menu bar icon with quick actions.

use crate::popups;
use crate::state::{with_engine, AppState};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, Wry};

const ENABLE_ID: &str = "enable";

struct EnableItem(CheckMenuItem<Wry>);

pub fn build(app: &AppHandle, enabled: bool) -> tauri::Result<()> {
    let item = |id: &str, text: &str| MenuItem::with_id(app, id, text, true, None::<&str>);
    let enable = CheckMenuItem::with_id(app, ENABLE_ID, "Expansion Enabled", true, enabled, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &item("open", "Open SnipDesk")?,
            &MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?,
            &item("search", "Search Snippets…")?,
            &item("floating", "Floating Snippet Menu")?,
            &PredefinedMenuItem::separator(app)?,
            &enable,
            &item("from-clipboard", "New Snippet from Clipboard")?,
            &item("restart", "Restart Keyboard Monitor")?,
            &PredefinedMenuItem::separator(app)?,
            &item("quit", "Quit SnipDesk")?,
        ],
    )?;
    let mut builder = TrayIconBuilder::with_id("main").tooltip("SnipDesk").menu(&menu).on_menu_event(|app, event| {
        match event.id().as_ref() {
            "open" => show_main(app),
            "settings" => show_settings(app),
            "search" => popups::open_palette(app, None),
            "floating" => popups::show_floating(app, None),
            ENABLE_ID => toggle_enabled(app),
            "from-clipboard" => {
                if let Err(e) = crate::commands::snippet_from_clipboard(app.clone()) {
                    let _ = app.emit("toast-error", e);
                }
            }
            "restart" => match keyhook::restart_listener() {
                Ok(()) => {
                    let _ = app.emit("toast", "Keyboard monitor restarted");
                }
                Err(e) => {
                    let _ = app.emit("toast-error", e);
                }
            },
            "quit" => app.exit(0),
            _ => {}
        }
    });
    // macOS menu bar icons are monochrome "template" images the system tints for light and dark menu bars.
    // Windows and Linux trays keep the colour app icon, which stays visible on dark taskbars.
    #[cfg(target_os = "macos")]
    {
        builder = builder
            .icon(tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template.png"))?)
            .icon_as_template(true);
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    app.manage(EnableItem(enable));
    Ok(())
}

pub const MAIN: &str = "main";

/// Opens the main window on the Settings view.
pub fn show_settings(app: &AppHandle) {
    if app.get_webview_window(MAIN).is_some() {
        let _ = app.emit_to(MAIN, "show-view", "settings");
    } else {
        // The window is built next; its page picks this up once loaded.
        let state = app.state::<AppState>();
        crate::state::lock(&state.popup_payloads).insert(MAIN.to_string(), serde_json::json!("settings"));
    }
    show_main(app);
}

/// Shows the main window, building it again if it was closed (closing frees its webview).
pub fn show_main(app: &AppHandle) {
    let window = app.get_webview_window(MAIN).or_else(|| {
        let config = app.config().app.windows.iter().find(|w| w.label == MAIN)?;
        let built = tauri::WebviewWindowBuilder::from_config(app, config).and_then(|b| b.build());
        built.map_err(|e| eprintln!("SnipDesk: couldn't open the main window: {e}")).ok()
    });
    if let Some(window) = window {
        // While the main window is open SnipDesk is a regular app: in the Dock and ⌘Tab.
        #[cfg(target_os = "macos")]
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Keeps the tray checkbox in sync after the UI changes the setting.
pub fn set_enabled(app: &AppHandle, enabled: bool) {
    if let Some(item) = app.try_state::<EnableItem>() {
        let _ = item.0.set_checked(enabled);
    }
}

pub fn set_enabled_setting(app: &AppHandle, enabled: bool) {
    let state = app.state::<AppState>();
    let saved = with_engine(&state, |e| {
        let mut lib = e.library().clone();
        lib.settings.enabled = enabled;
        e.set_library(lib)
    });
    if matches!(saved, Ok(Ok(()))) {
        set_enabled(app, enabled);
        let _ = app.emit("library-changed", ());
        let _ = app.emit("toast", if enabled { "Expansion on" } else { "Expansion paused" });
    }
}

pub fn toggle_enabled(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Ok(enabled) = with_engine(&state, |e| e.library().settings.enabled) {
        set_enabled_setting(app, !enabled);
    }
}
