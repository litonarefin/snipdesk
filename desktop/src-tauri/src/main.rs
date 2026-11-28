// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod background;
mod commands;
mod expander;
mod hotkeys;
mod insert;
mod links;
mod popups;
mod state;
mod tray;

use expand_core::{store, Engine};
use state::AppState;
use tauri::{Manager, WindowEvent};
use tauri_plugin_deep_link::DeepLinkExt;


fn main() {
    tauri::Builder::default()
        // Must be first: a second launch forwards its arguments (and deep links) here and exits.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            let commands = links::parse_args(&argv);
            if commands.is_empty() {
                tray::show_main(app);
            }
            for c in commands {
                links::run(app, c);
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().with_handler(hotkeys::handle).build())
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let data_dir = app.path().app_data_dir()?;
            migrate_data_dir(&data_dir);
            let mut unreadable = None;
            let engine = match Engine::open(&data_dir, None) {
                Ok(e) => Some(e),
                Err(e) if e == store::LOCKED => None,
                Err(e) if is_unreadable(&e) => {
                    let (engine, kept) = recover(&data_dir, e)?;
                    unreadable = Some(kept.display().to_string());
                    Some(engine)
                }
                Err(e) => return Err(e.into()),
            };
            let enabled = engine.as_ref().is_none_or(|e| e.library().settings.enabled);
            let state = AppState::new(engine, data_dir);
            *state::lock(&state.unreadable_library) = unreadable;
            app.manage(state);

            tray::build(app.handle(), enabled)?;
            autostart::refresh(app.handle());
            hotkeys::register_all(app.handle());
            expander::start(app.handle().clone());
            background::start(app.handle());

            #[cfg(any(windows, target_os = "linux"))]
            let _ = app.deep_link().register_all();
            let handle = app.handle().clone();
            app.deep_link().on_open_url(move |event| {
                for url in event.urls() {
                    if let Some(c) = links::parse_url(url.as_str()) {
                        links::run(&handle, c);
                    }
                }
            });
            for c in links::parse_args(&std::env::args().collect::<Vec<_>>()) {
                links::run(app.handle(), c);
            }

            // At login (--hidden) no window is built; the main window opens from the tray.
            if !autostart::launched_at_login() {
                tray::show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Without the main window SnipDesk lives only in the menu bar again (off the Dock and ⌘Tab).
            #[cfg(target_os = "macos")]
            if matches!(event, WindowEvent::Destroyed) && window.label() == tray::MAIN {
                let _ = window.app_handle().set_activation_policy(tauri::ActivationPolicy::Accessory);
            }
            // Closing a window keeps SnipDesk running in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                // The main window is destroyed to free its webview; popups are hidden for reuse.
                if window.label() == tray::MAIN {
                    return;
                }
                api.prevent_close();
                let _ = window.hide();
                if window.label() == popups::FORM {
                    commands::form_submit(window.state(), None);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::unlock,
            commands::save_library,
            commands::preview,
            commands::trash_snippet,
            commands::restore_snippet,
            commands::empty_trash,
            commands::import_file,
            commands::import_csv,
            commands::import_encrypted,
            commands::export_file,
            commands::backup_now,
            commands::restore_backup,
            commands::dismiss_unreadable_notice,
            commands::reveal,
            commands::set_password,
            commands::choose_folder,
            commands::choose_files,
            commands::sync_now,
            commands::set_autostart,
            commands::request_permissions,
            commands::open_permission_settings,
            commands::restart_listener,
            commands::reset_permissions,
            commands::relaunch,
            commands::palette_pick,
            commands::palette_close,
            commands::form_submit,
            commands::floating_insert,
            commands::show_floating,
            commands::hide_window,
            commands::take_popup_payload,
            commands::snippet_from_clipboard,
        ])
        .build(tauri::generate_context!())
        .expect("error while building SnipDesk")
        .run(|_app, event| {
            // Keep running in the tray after the last window closes; Quit passes an exit code.
            if let tauri::RunEvent::ExitRequested { api, code: None, .. } = event {
                api.prevent_exit();
            }
        });
}

/// True for errors about the library's contents (bad JSON, damaged encryption), not I/O errors
/// such as permission denied, which must not make SnipDesk set the file aside.
fn is_unreadable(error: &str) -> bool {
    error.contains(" is not valid: ") || error == "The encrypted file is damaged."
}

/// Keeps an unreadable library file under a new name and starts with a fresh one.
/// Returns the engine and the kept file, which the main window names in its notice.
fn recover(dir: &std::path::Path, error: String) -> Result<(Engine, std::path::PathBuf), String> {
    let file = dir.join("library.json");
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let kept = dir.join(format!("library-unreadable-{stamp}.json"));
    eprintln!("SnipDesk: {error}. Moving it to {}", kept.display());
    std::fs::rename(&file, &kept).map_err(|e| format!("{error} (and couldn't back it up: {e})"))?;
    Ok((Engine::open(dir, None)?, kept))
}

/// Data folder of the app before it was renamed to SnipDesk (bundle id `app.expandtext.desktop`).
const OLD_DATA_DIR: &str = "app.expandtext.desktop";

/// Moves the library from the pre-rename data folder, once, if the new folder doesn't exist yet.
fn migrate_data_dir(new_dir: &std::path::Path) {
    let old_dir = new_dir.with_file_name(OLD_DATA_DIR);
    if new_dir.exists() || !old_dir.is_dir() {
        return;
    }
    if let Err(e) = std::fs::rename(&old_dir, new_dir) {
        eprintln!("SnipDesk: couldn't move {} to {}: {e}", old_dir.display(), new_dir.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_old_data_dir_once() {
        let root = std::env::temp_dir().join(format!("snipdesk-migrate-{}", std::process::id()));
        let old = root.join(OLD_DATA_DIR);
        let new = root.join("app.snipdesk.desktop");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("library.json"), "{}").unwrap();

        migrate_data_dir(&new);
        assert!(new.join("library.json").exists());
        assert!(!old.exists());

        // A second run with both present leaves the new folder alone.
        std::fs::create_dir_all(&old).unwrap();
        migrate_data_dir(&new);
        assert!(old.exists() && new.join("library.json").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_bad_contents_count_as_unreadable() {
        let root = std::env::temp_dir().join(format!("snipdesk-recover-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("library.json"), "{ not json").unwrap();

        let error = Engine::open(&root, None).err().unwrap();
        assert!(is_unreadable(&error), "{error}");
        assert!(is_unreadable("The encrypted file is damaged."));
        assert!(!is_unreadable("Couldn't read /x/library.json: Permission denied (os error 13)"));
        assert!(!is_unreadable(store::LOCKED));

        let (engine, kept) = recover(&root, error).unwrap();
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "{ not json");
        assert!(!engine.library().snippets.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
