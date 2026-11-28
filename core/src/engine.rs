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
    /// Set when the password changed since the shared copy was last written: holds the password
    /// that copy was written with, so the next sync can read it and must rewrite it.
    remote_written_with: Option<Option<String>>,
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
        Ok(Engine { dir: dir.to_path_buf(), library, stats, matcher: Matcher::default(), password, remote_written_with: None })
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
        let previous = std::mem::replace(&mut self.password, password);
        if self.remote_written_with.is_none() {
            self.remote_written_with = Some(previous);
        }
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
        let mut lib = store::read_json::<Library>(path, self.password.as_deref())?.ok_or("Backup not found.")?;
        store::validate(&lib)?;
        self.backup_now()?;
        mark_restored(&self.library, &mut lib, now_secs());
        self.library = lib;
        self.matcher.reset();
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
        let remote = match &self.remote_written_with {
            // The shared copy may still use the old password (or none); fall back to the current one.
            Some(old) => store::read_json::<Library>(&remote_path, old.as_deref())
                .or_else(|_| store::read_json::<Library>(&remote_path, self.password.as_deref()))?,
            None => store::read_json::<Library>(&remote_path, self.password.as_deref())?,
        };
        let merged = match &remote {
            Some(r) => sync::merge(&self.library, r),
            None => self.library.clone(),
        };
        store::validate(&merged)?;
        let changed = merged != self.library;
        if self.remote_written_with.is_some() || remote.as_ref().is_none_or(|r| !same_content(r, &merged)) {
            store::write_json(&remote_path, &merged, self.password.as_deref())?;
            self.remote_written_with = None;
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

/// Makes a restored backup win the next folder sync: everything in it is stamped `now`, and what was
/// live before but isn't in the backup gets a tombstone (or, if the backup has it in the trash, a fresh
/// deletion time) so the shared copy can't bring it back.
fn mark_restored(before: &Library, restored: &mut Library, now: i64) {
    for s in &mut restored.snippets {
        s.modified = now;
    }
    for g in &mut restored.groups {
        g.modified = now;
    }
    for s in &before.snippets {
        if restored.snippet(s.id).is_some() {
            continue;
        }
        match restored.trash.iter_mut().find(|t| t.snippet.id == s.id) {
            Some(t) => t.deleted_at = now,
            None => {
                restored.tombstones.insert(s.id, now);
            }
        }
    }
    for g in &before.groups {
        if restored.group(g.id).is_none() {
            restored.tombstones.insert(g.id, now);
        }
    }
}

/// Sets `modified = now` on snippets and groups that differ from the previous version, and leaves a
/// tombstone for groups that were removed so folder sync doesn't bring them back.
fn stamp_changes(old: &Library, new: &mut Library, now: i64) {
    for g in &old.groups {
        if new.group(g.id).is_none() {
            new.tombstones.insert(g.id, now);
        }
    }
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

    fn synced_engine(dir: &Path, shared: &Path) -> Engine {
        let mut e = Engine::open(dir, None).unwrap();
        let mut lib = e.library().clone();
        lib.settings.sync_folder = Some(shared.display().to_string());
        e.set_library(lib).unwrap();
        e
    }

    #[test]
    fn two_fresh_installs_sync() {
        let shared = tempfile::tempdir().unwrap();
        let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut a = synced_engine(a_dir.path(), shared.path());
        let mut b = synced_engine(b_dir.path(), shared.path());
        a.sync().unwrap();
        b.sync().unwrap();
        assert_eq!(b.library().snippets.len(), Library::samples().snippets.len());
    }

    #[test]
    fn deleted_group_does_not_come_back_through_sync() {
        let shared = tempfile::tempdir().unwrap();
        let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut a = synced_engine(a_dir.path(), shared.path());
        let mut b = synced_engine(b_dir.path(), shared.path());
        a.sync().unwrap();
        b.sync().unwrap();
        let mut lib = a.library().clone();
        let work = lib.groups[1].id;
        let fallback = lib.groups[0].id;
        lib.groups.retain(|g| g.id != work);
        for s in &mut lib.snippets {
            s.group_id = fallback;
        }
        a.set_library(lib).unwrap();
        a.sync().unwrap();
        b.sync().unwrap();
        a.sync().unwrap();
        assert!(a.library().group(work).is_none());
        assert!(b.library().group(work).is_none());
    }

    #[test]
    fn restored_backup_wins_the_next_sync() {
        let shared = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut a = synced_engine(dir.path(), shared.path());
        a.sync().unwrap();
        let backup = a.backup_now().unwrap();
        let original = a.library().snippets[0].body.clone();
        let mut lib = a.library().clone();
        lib.snippets[0].body = "after backup".into();
        let extra = crate::model::Snippet::new(&lib.groups[0], "Extra", "extra", "x", crate::model::TriggerMode::Space);
        let extra_id = extra.id;
        lib.snippets.push(extra);
        lib.groups.push(crate::model::Group::new("Later", "red"));
        a.set_library(lib).unwrap();
        a.sync().unwrap();

        a.restore_backup(&backup).unwrap();
        a.sync().unwrap();
        assert_eq!(a.library().snippets[0].body, original);
        assert!(a.library().snippet(extra_id).is_none());
        assert!(a.library().groups.iter().all(|g| g.name != "Later"));
    }

    #[test]
    fn setting_or_changing_the_password_rewrites_the_shared_copy() {
        let shared = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut a = synced_engine(dir.path(), shared.path());
        a.sync().unwrap();
        let remote = a.sync_file().unwrap();
        assert!(!store::is_encrypted_file(&remote));
        a.set_password(Some("pw".into())).unwrap();
        a.sync().unwrap();
        assert!(store::is_encrypted_file(&remote));
        a.set_password(Some("pw2".into())).unwrap();
        a.sync().unwrap();
        assert!(store::read_json::<Library>(&remote, Some("pw2")).is_ok());
        a.set_password(None).unwrap();
        a.sync().unwrap();
        assert!(!store::is_encrypted_file(&remote));
    }
}
