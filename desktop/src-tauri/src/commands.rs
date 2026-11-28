//! Commands invoked by the web UI. All return `Result<_, String>` so errors reach the UI as text.

use crate::background;
use crate::hotkeys;
use crate::popups;
use crate::state::{lock, with_engine, AppState};
use crate::tray;
use expand_core::formats::{self, CsvMapping};
use expand_core::model::{ContentType, Library, Snippet, TriggerMode};
use expand_core::stats::Stats;
use expand_core::store;
use expand_core::template::{self, FormField, Rendered};
use expand_core::{Engine, Env};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::thread;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionInfo {
    listen: bool,
    inject: bool,
    hint: Option<String>,
    /// The keyboard hook is running, which proves Input Monitoring even when macOS still reports it off.
    listening: bool,
    listen_name: &'static str,
    inject_name: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    path: String,
    name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    locked: bool,
    library: Option<Library>,
    stats: Option<Stats>,
    has_password: bool,
    permissions: PermissionInfo,
    listener_error: Option<String>,
    platform: &'static str,
    autostart: bool,
    data_dir: String,
    backups: Vec<BackupInfo>,
    duplicates: Vec<Vec<Uuid>>,
    unreadable_library: Option<String>,
}

fn parse_id(id: &str) -> Result<Uuid, String> {
    Uuid::parse_str(id).map_err(|_| format!("Invalid id: {id}"))
}

#[tauri::command]
pub fn get_snapshot(app: AppHandle, state: State<AppState>) -> Snapshot {
    let perms = keyhook::permissions();
    let engine = lock(&state.engine);
    let backups = engine
        .as_ref()
        .and_then(|e| expand_core::backup::list(&e.backup_dir()).ok())
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|p| BackupInfo { name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), path: p.display().to_string() })
        .collect();
    Snapshot {
        locked: engine.is_none(),
        library: engine.as_ref().map(|e| e.library().clone()),
        stats: engine.as_ref().map(|e| e.stats().clone()),
        has_password: engine.as_ref().is_some_and(Engine::has_password),
        permissions: PermissionInfo {
            listen: perms.listen,
            inject: perms.inject,
            hint: perms.hint,
            listening: state.listening.load(std::sync::atomic::Ordering::SeqCst),
            listen_name: perms.listen_name,
            inject_name: perms.inject_name,
        },
        listener_error: lock(&state.listener_error).clone(),
        platform: std::env::consts::OS,
        autostart: crate::autostart::is_enabled(&app),
        data_dir: state.data_dir.display().to_string(),
        backups,
        duplicates: engine.as_ref().map(|e| store::duplicates(e.library())).unwrap_or_default(),
        unreadable_library: lock(&state.unreadable_library).clone(),
    }
}

#[tauri::command]
pub fn unlock(app: AppHandle, state: State<AppState>, password: String) -> Result<(), String> {
    let engine = Engine::open(&state.data_dir, Some(&password))?;
    let enabled = engine.library().settings.enabled;
    *lock(&state.engine) = Some(engine);
    tray::set_enabled(&app, enabled);
    hotkeys::register_all(&app);
    Ok(())
}

/// Saves the library; returns shortcut problems (if any) so the UI can show them.
#[tauri::command]
pub fn save_library(app: AppHandle, state: State<AppState>, library: Library) -> Result<Vec<String>, String> {
    let enabled = library.settings.enabled;
    with_engine(&state, |e| e.set_library(library))??;
    tray::set_enabled(&app, enabled);
    let problems = hotkeys::register_all(&app);
    // Separate event name: JS `listen` hears every target, and the main window must not reload its own save.
    let _ = app.emit("library-saved", ());
    let a = app.clone();
    thread::spawn(move || match background::sync_now(&a) {
        // The merge brought in newer synced edits: the window must reload them, not save over them.
        Ok(true) => {
            let _ = a.emit("library-changed", ());
            hotkeys::register_all(&a);
        }
        Ok(false) => {}
        Err(e) => {
            let _ = a.emit("toast-error", format!("Sync failed: {e}"));
        }
    });
    Ok(problems)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    rendered: Rendered,
    fields: Vec<FormField>,
}

#[tauri::command]
pub fn preview(state: State<AppState>, body: String, content_type: ContentType, values: HashMap<String, String>) -> Result<Preview, String> {
    let clipboard: Vec<String> = {
        let current = arboard::Clipboard::new().and_then(|mut c| c.get_text()).unwrap_or_default();
        std::iter::once(current).chain(lock(&state.clipboard_history).iter().skip(1).cloned()).collect()
    };
    // Previews never run scripts.
    let env = Env { clipboard: &clipboard, values: &values, run_script: None };
    with_engine(&state, |e| Preview {
        rendered: e.preview(&body, content_type, &env),
        fields: template::form_fields(&body, Some(e.library())),
    })
}

#[tauri::command]
pub fn trash_snippet(state: State<AppState>, id: String) -> Result<(), String> {
    let id = parse_id(&id)?;
    with_engine(&state, |e| e.trash(id))?
}

#[tauri::command]
pub fn restore_snippet(state: State<AppState>, id: String) -> Result<(), String> {
    let id = parse_id(&id)?;
    with_engine(&state, |e| e.restore(id))?
}

#[tauri::command]
pub fn empty_trash(state: State<AppState>) -> Result<(), String> {
    with_engine(&state, Engine::empty_trash)?
}

// ---------- import / export ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ImportResult {
    Cancelled,
    Imported { count: usize },
    NeedsMapping { path: String, rows: Vec<Vec<String>> },
}

/// Imports a file by extension. CSV files need a column mapping from the UI first.
pub fn import_path(app: &AppHandle, path: &Path) -> Result<usize, String> {
    let state = app.state::<AppState>();
    let bytes = std::fs::read(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let incoming = match ext.as_str() {
        "plist" => formats::import_text_replacements(&bytes)?,
        "yml" | "yaml" => formats::import_espanso(&String::from_utf8_lossy(&bytes))?,
        "json" => {
            if expand_core::crypto::is_encrypted(&bytes) {
                return Err("This export is password-protected. Use Import → Encrypted file.".into());
            }
            serde_json::from_slice::<Library>(&bytes).map_err(|e| format!("Not an SnipDesk export: {e}"))?
        }
        other => return Err(format!("Unsupported file type “.{other}”.")),
    };
    with_engine(&state, |e| e.import(&incoming))?
}

#[tauri::command]
pub async fn import_file(app: AppHandle) -> Result<ImportResult, String> {
    let Some(file) = app
        .dialog()
        .file()
        .add_filter("Snippets", &["json", "csv", "plist", "yml", "yaml"])
        .blocking_pick_file()
    else {
        return Ok(ImportResult::Cancelled);
    };
    let path = file.into_path().map_err(|e| e.to_string())?;
    if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        return Ok(ImportResult::NeedsMapping { path: path.display().to_string(), rows: formats::csv_preview(&text, 5)? });
    }
    let count = import_path(&app, &path)?;
    hotkeys::register_all(&app);
    Ok(ImportResult::Imported { count })
}

#[tauri::command]
pub fn import_csv(app: AppHandle, state: State<AppState>, path: String, mapping: CsvMapping) -> Result<usize, String> {
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let incoming = formats::import_csv(&text, &mapping, "Imported")?;
    let count = with_engine(&state, |e| e.import(&incoming))??;
    hotkeys::register_all(&app);
    Ok(count)
}

#[tauri::command]
pub async fn import_encrypted(app: AppHandle, state: State<'_, AppState>, password: String) -> Result<Option<usize>, String> {
    let Some(file) = app.dialog().file().add_filter("SnipDesk export", &["json", "xtenc"]).blocking_pick_file() else {
        return Ok(None);
    };
    let path = file.into_path().map_err(|e| e.to_string())?;
    let lib = store::read_json::<Library>(&path, Some(&password))?.ok_or("File not found.")?;
    with_engine(&state, |e| e.import(&lib))?.map(Some)
}

/// Formats: `json`, `encrypted` (needs password), `csv`, `plist` (macOS Text Replacements).
#[tauri::command]
pub async fn export_file(app: AppHandle, state: State<'_, AppState>, format: String, password: Option<String>) -> Result<bool, String> {
    let (ext, name) = match format.as_str() {
        "json" => ("json", "SnipDesk Snippets.json"),
        "encrypted" => ("xtenc", "SnipDesk Snippets.xtenc"),
        "csv" => ("csv", "SnipDesk Snippets.csv"),
        "plist" => ("plist", "Text Substitutions.plist"),
        _ => return Err(format!("Unknown export format “{format}”.")),
    };
    let Some(file) = app.dialog().file().add_filter(name, &[ext]).set_file_name(name).blocking_save_file() else {
        return Ok(false);
    };
    let path: PathBuf = file.into_path().map_err(|e| e.to_string())?;
    let library = with_engine(&state, |e| e.library().clone())?;
    match format.as_str() {
        "json" => store::write_json(&path, &library, None)?,
        "encrypted" => store::write_json(&path, &library, Some(password.as_deref().filter(|p| !p.is_empty()).ok_or("Choose a password for the export.")?))?,
        "csv" => std::fs::write(&path, formats::export_csv(&library)?).map_err(|e| e.to_string())?,
        _ => std::fs::write(&path, formats::export_text_replacements(&library)?).map_err(|e| e.to_string())?,
    }
    Ok(true)
}

// ---------- backups, password, sync ----------

#[tauri::command]
pub fn backup_now(state: State<AppState>) -> Result<String, String> {
    with_engine(&state, |e| e.backup_now().map(|p| p.display().to_string()))?
}

#[tauri::command]
pub fn restore_backup(app: AppHandle, state: State<AppState>, path: String) -> Result<(), String> {
    with_engine(&state, |e| e.restore_backup(Path::new(&path)))??;
    *lock(&state.unreadable_library) = None;
    hotkeys::register_all(&app);
    Ok(())
}

/// Hides the "library couldn't be read" notice.
#[tauri::command]
pub fn dismiss_unreadable_notice(state: State<AppState>) {
    *lock(&state.unreadable_library) = None;
}

#[tauri::command]
pub fn reveal(path: String) -> Result<(), String> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener).arg(path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_password(state: State<AppState>, password: Option<String>) -> Result<(), String> {
    with_engine(&state, |e| e.set_password(password))?
}

#[tauri::command]
pub async fn choose_files(app: AppHandle) -> Result<Vec<String>, String> {
    let files = app.dialog().file().blocking_pick_files().unwrap_or_default();
    Ok(files.into_iter().filter_map(|f| f.into_path().ok()).map(|p| p.display().to_string()).collect())
}

#[tauri::command]
pub async fn choose_folder(app: AppHandle) -> Result<Option<String>, String> {
    Ok(app.dialog().file().blocking_pick_folder().and_then(|f| f.into_path().ok()).map(|p| p.display().to_string()))
}

#[tauri::command]
pub fn sync_now(app: AppHandle) -> Result<bool, String> {
    background::sync_now(&app)
}

// ---------- system ----------

#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    crate::autostart::set(&app, enabled)
}

#[tauri::command]
pub fn request_permissions() {
    keyhook::request_permissions();
}

#[tauri::command]
pub fn open_permission_settings(which: Option<String>) {
    let which = match which.as_deref() {
        Some("listen") => Some(keyhook::Permission::Listen),
        Some("inject") => Some(keyhook::Permission::Inject),
        _ => None,
    };
    keyhook::open_permission_settings(which);
}

#[tauri::command]
pub fn reset_permissions(app: AppHandle) -> Result<(), String> {
    keyhook::reset_permissions(&app.config().identifier)?;
    keyhook::request_permissions();
    Ok(())
}

#[tauri::command]
pub fn relaunch(app: AppHandle) {
    app.restart();
}

#[tauri::command]
pub fn restart_listener() -> Result<(), String> {
    keyhook::restart_listener()
}

// ---------- palette, form, floating menu ----------

#[tauri::command]
pub fn palette_pick(app: AppHandle, id: String, erase_typed: bool) -> Result<(), String> {
    popups::palette_pick(app, parse_id(&id)?, erase_typed);
    Ok(())
}

#[tauri::command]
pub fn palette_close(app: AppHandle) {
    thread::spawn(move || popups::hand_back_focus(&app, popups::PALETTE));
}

#[tauri::command]
pub fn form_submit(state: State<AppState>, values: Option<HashMap<String, String>>) {
    if let Some(tx) = lock(&state.pending_form).take() {
        let _ = tx.send(values);
    }
}

#[tauri::command]
pub fn floating_insert(app: AppHandle, id: String) -> Result<(), String> {
    let id = parse_id(&id)?;
    thread::spawn(move || {
        if let Err(e) = popups::run_insert_flow(&app, id, "", 0, None) {
            let _ = app.emit("toast-error", e);
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn show_floating(app: AppHandle, group: Option<String>) {
    popups::show_floating(&app, group);
}

/// The open request a popup missed because it was still loading.
#[tauri::command]
pub fn take_popup_payload(state: State<AppState>, label: String) -> Option<serde_json::Value> {
    lock(&state.popup_payloads).remove(&label)
}

#[tauri::command]
pub fn hide_window(app: AppHandle, label: String) {
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.hide();
    }
}

// ---------- new snippets from text ----------

fn unique_abbreviation(lib: &Library, base: &str) -> String {
    let taken = |a: &str| lib.snippets.iter().any(|s| s.abbreviations.iter().any(|x| x.eq_ignore_ascii_case(a)));
    let mut candidate = base.to_string();
    let mut n = 2;
    while taken(&candidate) {
        candidate = format!("{base}{n}");
        n += 1;
    }
    candidate
}

fn add_snippet_from_text(app: &AppHandle, text: &str) -> Result<Uuid, String> {
    if text.trim().is_empty() {
        return Err("There's no text to make a snippet from.".into());
    }
    let state = app.state::<AppState>();
    let id = with_engine(&state, |e| {
        let mut lib = e.library().clone();
        let group = lib.groups.first().cloned().ok_or("No group to add to.")?;
        let label: String = text.lines().next().unwrap_or("").chars().take(40).collect();
        let abbr = unique_abbreviation(&lib, "new");
        let snippet = Snippet::new(&group, label.trim(), &abbr, &text.replace('{', "{{"), TriggerMode::Space);
        let id = snippet.id;
        lib.snippets.insert(0, snippet);
        e.set_library(lib).map(|()| id)
    })??;
    tray::show_main(app);
    let _ = app.emit("select-snippet", id.to_string());
    Ok(id)
}

/// Copies the selection in the focused app and turns it into a new snippet.
pub fn snippet_from_selection(app: &AppHandle) -> Result<Uuid, String> {
    thread::sleep(std::time::Duration::from_millis(250)); // let the user release the shortcut
    let state = app.state::<AppState>();
    let text = crate::insert::injector(&state)?.copy_selection().ok_or("Select some text first, then press the shortcut.")?;
    add_snippet_from_text(app, &text)
}

#[tauri::command]
pub fn snippet_from_clipboard(app: AppHandle) -> Result<String, String> {
    let text = arboard::Clipboard::new().and_then(|mut c| c.get_text()).map_err(|_| "The clipboard has no text.".to_string())?;
    add_snippet_from_text(&app, &text).map(|id| id.to_string())
}
