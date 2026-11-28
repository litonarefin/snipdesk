//! The engine ties the library, matcher, templates, stats, sync, backups and encryption together.

use crate::backup;
use crate::matcher::{Hit, Matcher};
use crate::model::{ContentType, Library};
use crate::stats::Stats;
use crate::store;
use crate::sync;
use crate::template::{self, Context, FormField, Rendered, ScriptRunner};
use chrono::{Local, Utc};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const LIBRARY_FILE: &str = "library.json";
const STATS_FILE: &str = "stats.json";
const BACKUP_DIR: &str = "backups";
const SYNC_SUBDIR: &str = "SnipDesk";

/// Inputs from the outside world needed to render a snippet.
pub struct Env<'a> {
    /// Clipboard history, index 0 = current clipboard.
    pub clipboard: &'a [String],
    /// Fill-in field values.
    pub values: &'a HashMap<String, String>,
    /// Command runner for `{shell:...}`; only used when the library allows scripts.
    pub run_script: Option<ScriptRunner<'a>>,
}

pub struct Engine {
    dir: PathBuf,
    library: Library,
    stats: Stats,
    matcher: Matcher,
    password: Option<String>,
}

pub fn now_secs() -> i64 {
    Utc::now().timestamp()
}

impl Engine {
    /// Opens (or creates with sample snippets) the library in `dir`.
    /// Returns `Err(store::LOCKED)` when the library is encrypted and no password was given.
    pub fn open(dir: &Path, password: Option<&str>) -> Result<Engine, String> {
        let path = dir.join(LIBRARY_FILE);
        let library = match store::read_json::<Library>(&path, password)? {
            Some(lib) => lib,
            None => {
                let lib = Library::samples();
                store::write_json(&path, &lib, password)?;
                lib
            }
        };
        // Stats are a convenience: a corrupt file must not block expansion.
        let stats = store::read_json::<Stats>(&dir.join(STATS_FILE), None).ok().flatten().unwrap_or_default();
        let password = password.filter(|_| store::is_encrypted_file(&path)).map(str::to_string);
        Ok(Engine { dir: dir.to_path_buf(), library, stats, matcher: Matcher::default(), password })
    }

    pub fn is_locked_file(dir: &Path) -> bool {
        store::is_encrypted_file(&dir.join(LIBRARY_FILE))
    }

    pub fn library(&self) -> &Library {
        &self.library
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    pub fn data_dir(&self) -> &Path {
        &self.dir
    }

    pub fn has_password(&self) -> bool {
        self.password.is_some()
    }

    fn save(&self) -> Result<(), String> {
        store::write_json(&self.dir.join(LIBRARY_FILE), &self.library, self.password.as_deref())
    }

    /// Validates, timestamps changed items, saves and activates a full replacement library.
    pub fn set_library(&mut self, mut library: Library) -> Result<(), String> {
        store::validate(&library)?;
        stamp_changes(&self.library, &mut library, now_secs());
        self.library = library;
        self.matcher.reset();
        self.save()
    }

    /// Merges an imported library into the current one. Returns how many snippets were added.
    pub fn import(&mut self, incoming: &Library) -> Result<usize, String> {
        let (merged, added) = store::merge_import(&self.library, incoming, now_secs());
        self.set_library(merged)?;
        Ok(added)
    }

    pub fn trash(&mut self, id: Uuid) -> Result<(), String> {
        let mut lib = self.library.clone();
        store::trash(&mut lib, id, now_secs());
        self.library = lib;
        self.save()
    }

    pub fn restore(&mut self, id: Uuid) -> Result<(), String> {
        let mut lib = self.library.clone();
        store::restore(&mut lib, id, now_secs());
        self.library = lib;
        self.save()
    }

    pub fn empty_trash(&mut self) -> Result<(), String> {
        let mut lib = self.library.clone();
        store::empty_trash(&mut lib, now_secs());
        self.library = lib;
        self.save()
    }

    /// Sets, changes or (with `None`) removes the library password.
    pub fn set_password(&mut self, password: Option<String>) -> Result<(), String> {
        if password.as_deref() == Some("") {
            return Err("The password can't be empty.".into());
        }
        self.password = password;
        self.save()
    }

    // ---------- typing ----------

    /// Feeds typed text. Returns a snippet match or an autocorrect fix.
    pub fn feed(&mut self, input: &str, shift: bool) -> Option<Hit> {
        if !self.library.settings.enabled {
            self.matcher.reset();
            return None;
        }
        self.matcher.feed(input, shift, &self.library)
    }

    pub fn backspace(&mut self) {
        self.matcher.backspace();
    }

    pub fn reset(&mut self) {
        self.matcher.reset();
    }

    /// The word just typed — the search palette uses it as its initial query.
    pub fn current_word(&self) -> String {
        self.matcher.current_word()
    }

    pub fn allowed_in(&self, snippet_id: Uuid, app: Option<&str>, title: Option<&str>) -> bool {
        self.library.snippet(snippet_id).is_some_and(|s| self.library.allowed_in(s, app, title))
    }

    /// Fill-in fields the user must complete before `snippet_id` can be inserted.
    pub fn form_fields(&self, snippet_id: Uuid) -> Vec<FormField> {
        self.library
            .snippet(snippet_id)
            .map(|s| template::form_fields(&s.body, Some(&self.library)))
            .unwrap_or_default()
    }

    /// Renders a snippet for insertion and records its usage.
    /// `typed` is the abbreviation as typed ("" when inserted from the palette or a hotkey);
    /// `typed_chars` is how many characters it replaced (for keystrokes-saved stats).
    pub fn expand(&mut self, snippet_id: Uuid, typed: &str, typed_chars: usize, env: &Env) -> Result<Rendered, String> {
        let snippet = self.library.snippet(snippet_id).ok_or("That snippet no longer exists.")?.clone();
        let rendered = self.render(&snippet.body, snippet.content_type, snippet.case_mode, typed, env);
        let now = Local::now().naive_local();
        self.stats.record(snippet.id, typed_chars, rendered.text.chars().count(), now.format("%Y-%m-%dT%H:%M:%S").to_string());
        // Losing a stats write is harmless; the expansion itself already succeeded.
        let _ = store::write_json(&self.dir.join(STATS_FILE), &self.stats, None);
        Ok(rendered)
    }

    /// Renders any body for the editor's live preview, without touching stats.
    pub fn preview(&self, body: &str, content_type: ContentType, env: &Env) -> Rendered {
        self.render(body, content_type, crate::model::CaseMode::Insensitive, "", env)
    }

    fn render(&self, body: &str, content_type: ContentType, case_mode: crate::model::CaseMode, typed: &str, env: &Env) -> Rendered {
        let run_script = env.run_script.filter(|_| self.library.settings.allow_scripts);
        let ctx = Context {
            now: Local::now().naive_local(),
            utc_now: Utc::now().naive_utc(),
            clipboard: env.clipboard,
            case_mode,
            typed,
            values: env.values,
            library: Some(&self.library),
            run_script,
            html: content_type == ContentType::Html,
            seed: (Utc::now().timestamp_nanos_opt().unwrap_or(1) as u64) | 1,
        };
        template::render(body, &ctx)
    }

    // ---------- backups & sync ----------

    pub fn backup_dir(&self) -> PathBuf {
        self.dir.join(BACKUP_DIR)
    }

    /// Writes a backup now and prunes old ones.
    pub fn backup_now(&self) -> Result<PathBuf, String> {
        let keep = self.library.settings.backup.keep.max(1) as usize;
        backup::backup(&self.dir.join(LIBRARY_FILE), &self.backup_dir(), Local::now().naive_local(), keep)
    }

    /// Backs up if backups are on and the newest one is older than the configured interval.
    pub fn backup_if_due(&self) -> Result<Option<PathBuf>, String> {
        let b = &self.library.settings.backup;
        let interval = u64::from(b.interval_hours.max(1)) * 3600;
        let due = backup::newest_age_secs(&self.backup_dir()).is_none_or(|age| age >= interval);
        if b.enabled && due { self.backup_now().map(Some) } else { Ok(None) }
    }

    /// Replaces the library with a backup file (the current library is backed up first).
    pub fn restore_backup(&mut self, path: &Path) -> Result<(), String> {
        let lib = store::read_json::<Library>(path, self.password.as_deref())?.ok_or("Backup not found.")?;
        store::validate(&lib)?;
        self.backup_now()?;
        self.library = lib;
        self.save()
    }

    fn sync_file(&self) -> Option<PathBuf> {
        let folder = self.library.settings.sync_folder.as_deref().filter(|f| !f.trim().is_empty())?;
        Some(Path::new(folder).join(SYNC_SUBDIR).join(LIBRARY_FILE))
    }

    /// Merges with the shared folder copy and writes the result to both places.
    /// Returns true when the local library changed.
    pub fn sync(&mut self) -> Result<bool, String> {
        let Some(remote_path) = self.sync_file() else { return Ok(false) };
        let remote = store::read_json::<Library>(&remote_path, self.password.as_deref())?;
        let merged = match &remote {
            Some(r) => sync::merge(&self.library, r),
            None => self.library.clone(),
        };
        store::validate(&merged)?;
        let changed = merged != self.library;
        if remote.as_ref().is_none_or(|r| !same_content(r, &merged)) {
            store::write_json(&remote_path, &merged, self.password.as_deref())?;
        }
        if changed {
            self.library = merged;
            self.matcher.reset();
            self.save()?;
        }
        Ok(changed)
    }

    /// Modification time of the shared copy, to poll for changes cheaply.
    pub fn sync_file_modified(&self) -> Option<std::time::SystemTime> {
        std::fs::metadata(self.sync_file()?).ok()?.modified().ok()
    }
}

/// Compares everything except per-device settings.
fn same_content(a: &Library, b: &Library) -> bool {
    a.groups == b.groups && a.snippets == b.snippets && a.trash == b.trash && a.tombstones == b.tombstones
}

/// Sets `modified = now` on snippets and groups that differ from the previous version.
fn stamp_changes(old: &Library, new: &mut Library, now: i64) {
    for s in &mut new.snippets {
        let changed = old.snippet(s.id).is_none_or(|o| {
            let mut o = o.clone();
            o.modified = s.modified;
            o != *s
        });
        if changed {
            s.modified = now;
        }
    }
    for g in &mut new.groups {
        let changed = old.group(g.id).is_none_or(|o| {
            let mut o = o.clone();
            o.modified = g.modified;
            o != *g
        });
        if changed {
            g.modified = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::Action;

    fn env<'a>(clip: &'a [String], values: &'a HashMap<String, String>) -> Env<'a> {
        Env { clipboard: clip, values, run_script: None }
    }

    fn type_all(engine: &mut Engine, text: &str) -> Option<Hit> {
        text.chars().find_map(|c| engine.feed(&c.to_string(), false))
    }

    #[test]
    fn first_open_creates_samples_and_expands_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = Engine::open(dir.path(), None).unwrap();
        let Some(Hit::Snippet(m)) = type_all(&mut engine, ";quote") else { panic!("no match") };
        let clip = vec![" hi ".to_string()];
        let values = HashMap::new();
        let rendered = engine.expand(m.snippet_id, &m.typed, m.delete_count, &env(&clip, &values)).unwrap();
        assert_eq!(rendered.actions, vec![Action::Text("“hi”".into())]);
        assert_eq!(Engine::open(dir.path(), None).unwrap().stats().total_expansions, 1);
    }

    #[test]
    fn global_switch_and_form_fields() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = Engine::open(dir.path(), None).unwrap();
        let thx = engine.library().snippet_by_abbreviation("thx").unwrap().id;
        assert_eq!(engine.form_fields(thx)[0].name, "Name");
        let mut lib = engine.library().clone();
        lib.settings.enabled = false;
        engine.set_library(lib).unwrap();
        assert!(type_all(&mut engine, ";quote").is_none());
    }

    #[test]
    fn edits_are_timestamped_and_invalid_libraries_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = Engine::open(dir.path(), None).unwrap();
        let mut lib = engine.library().clone();
        lib.snippets[0].body = "changed".into();
        engine.set_library(lib).unwrap();
        assert!(engine.library().snippets[0].modified > 0);
        assert_eq!(engine.library().snippets[1].modified, 0);
        let mut bad = engine.library().clone();
        bad.snippets[0].abbreviations = vec![];
        assert!(engine.set_library(bad).is_err());
    }

    #[test]
    fn password_lock_cycle() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = Engine::open(dir.path(), None).unwrap();
        engine.set_password(Some("pw".into())).unwrap();
        assert!(Engine::is_locked_file(dir.path()));
        assert_eq!(Engine::open(dir.path(), None).err().as_deref(), Some(store::LOCKED));
        let mut reopened = Engine::open(dir.path(), Some("pw")).unwrap();
        assert!(reopened.has_password());
        reopened.set_password(None).unwrap();
        assert!(!Engine::is_locked_file(dir.path()));
    }

    #[test]
    fn folder_sync_between_two_devices() {
        let shared = tempfile::tempdir().unwrap();
        let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut a = Engine::open(a_dir.path(), None).unwrap();
        let mut lib = a.library().clone();
        lib.settings.sync_folder = Some(shared.path().display().to_string());
        a.set_library(lib).unwrap();
        a.sync().unwrap();

        let mut b = Engine::open(b_dir.path(), None).unwrap();
        let mut lib = a.library().clone();
        lib.snippets[0].body = "edited on B".into();
        b.set_library(lib).unwrap();
        b.sync().unwrap();

        assert!(a.sync().unwrap());
        assert_eq!(a.library().snippets[0].body, "edited on B");
    }

    #[test]
    fn backups_and_trash() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = Engine::open(dir.path(), None).unwrap();
        assert!(engine.backup_if_due().unwrap().is_some());
        assert!(engine.backup_if_due().unwrap().is_none());
        let id = engine.library().snippets[0].id;
        engine.trash(id).unwrap();
        assert_eq!(engine.library().trash.len(), 1);
        engine.restore(id).unwrap();
        assert!(engine.library().snippet(id).is_some());
    }
}
