//! Validation, atomic persistence (optionally encrypted), trash, duplicates and import merging.

use crate::crypto;
use crate::model::{Group, Library, Trashed};
use serde::{de::DeserializeOwned, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;
use uuid::Uuid;

/// The text a user actually types for an abbreviation (group prefix + abbreviation), for comparisons.
pub(crate) fn typed_key(lib: &Library, group_id: Uuid, abbr: &str) -> String {
    let prefix = lib.group(group_id).map_or("", |g| g.prefix.as_str());
    format!("{prefix}{}", abbr.trim()).to_lowercase()
}

/// Checks the invariants the matcher and UI rely on.
pub fn validate(lib: &Library) -> Result<(), String> {
    if lib.groups.is_empty() {
        return Err("The library needs at least one group.".into());
    }
    let group_ids: HashSet<Uuid> = lib.groups.iter().map(|g| g.id).collect();
    let mut seen = HashSet::new();
    for s in &lib.snippets {
        if !group_ids.contains(&s.group_id) {
            return Err(format!("Snippet “{}” points to a missing group.", s.label));
        }
        if s.abbreviations.iter().all(|a| a.trim().is_empty()) && s.hotkey.is_none() {
            return Err(format!("Snippet “{}” needs an abbreviation or a hotkey.", s.label));
        }
        for abbr in s.abbreviations.iter().map(|a| a.trim()).filter(|a| !a.is_empty()) {
            if abbr.chars().any(char::is_whitespace) {
                return Err(format!("Abbreviation “{abbr}” can't contain spaces."));
            }
            if !seen.insert(typed_key(lib, s.group_id, abbr)) {
                return Err(format!("Abbreviation “{abbr}” is used more than once."));
            }
        }
    }
    if lib.settings.prefix.chars().any(char::is_whitespace) || lib.groups.iter().any(|g| g.prefix.chars().any(char::is_whitespace)) {
        return Err("Prefixes can't contain spaces.".into());
    }
    Ok(())
}

/// Reads JSON (plain or encrypted) from `path`; `None` when the file doesn't exist.
pub fn read_json<T: DeserializeOwned>(path: &Path, password: Option<&str>) -> Result<Option<T>, String> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Couldn't read {}: {e}", path.display())),
    };
    let plain = if crypto::is_encrypted(&bytes) {
        let pw = password.ok_or(LOCKED)?;
        crypto::decrypt(&bytes, pw)?
    } else {
        bytes
    };
    serde_json::from_slice(&plain).map(Some).map_err(|e| format!("{} is not valid: {e}", path.display()))
}

/// Error text returned when an encrypted file is read without a password.
pub const LOCKED: &str = "LOCKED";

/// Whether the file at `path` is encrypted.
pub fn is_encrypted_file(path: &Path) -> bool {
    fs::read(path).map(|b| crypto::is_encrypted(&b)).unwrap_or(false)
}

/// Writes JSON through a temp file + rename so a crash never leaves a half-written file.
pub fn write_json<T: Serialize>(path: &Path, value: &T, password: Option<&str>) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    }
    let text = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let bytes = match password {
        Some(pw) => crypto::encrypt(&text, pw)?,
        None => text,
    };
    let tmp = path.with_extension("tmp");
    let write = |tmp: &Path| -> std::io::Result<()> {
        let mut file = fs::File::create(tmp)?;
        file.write_all(&bytes)?;
        file.sync_all() // the data must be on disk before the rename makes it the real file
    };
    write(&tmp).map_err(|e| format!("Couldn't write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("Couldn't save {}: {e}", path.display()))?;
    // Persist the rename itself; best effort, since not every file system allows syncing a folder.
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        let _ = fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

/// Returns `current` plus the snippets of `incoming`, matching groups by name and skipping
/// abbreviations that already exist. Imported items get fresh ids. Settings are kept.
pub fn merge_import(current: &Library, incoming: &Library, now: i64) -> (Library, usize) {
    let mut merged = current.clone();
    let mut added = 0;
    for snippet in &incoming.snippets {
        let source = incoming.group(snippet.group_id);
        let name = source.map_or("Imported", |g| g.name.as_str());
        let group_id = match merged.groups.iter().find(|g| g.name == name) {
            Some(g) => g.id,
            None => {
                let mut group = Group::new(name, source.map_or("gray", |g| g.symbol.as_str()));
                group.prefix = source.map(|g| g.prefix.clone()).unwrap_or_default();
                let id = group.id;
                merged.groups.push(group);
                id
            }
        };
        let taken: HashSet<String> = merged
            .snippets
            .iter()
            .flat_map(|s| s.abbreviations.iter().map(|a| typed_key(&merged, s.group_id, a)))
            .collect();
        let abbreviations: Vec<String> = snippet
            .abbreviations
            .iter()
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty() && !a.chars().any(char::is_whitespace))
            .filter(|a| !taken.contains(&typed_key(&merged, group_id, a)))
            .collect();
        if abbreviations.is_empty() {
            continue;
        }
        let mut copy = snippet.clone();
        copy.id = Uuid::new_v4();
        copy.group_id = group_id;
        copy.abbreviations = abbreviations;
        copy.modified = now;
        merged.snippets.push(copy);
        added += 1;
    }
    (merged, added)
}

/// Moves a snippet into the trash.
pub fn trash(lib: &mut Library, id: Uuid, now: i64) -> bool {
    let Some(index) = lib.snippets.iter().position(|s| s.id == id) else { return false };
    let snippet = lib.snippets.remove(index);
    lib.trash.push(Trashed { snippet, deleted_at: now });
    true
}

/// Restores a trashed snippet; its group is recreated as "Restored" if it no longer exists.
pub fn restore(lib: &mut Library, id: Uuid, now: i64) -> bool {
    let Some(index) = lib.trash.iter().position(|t| t.snippet.id == id) else { return false };
    let mut snippet = lib.trash.remove(index).snippet;
    if lib.group(snippet.group_id).is_none() {
        snippet.group_id = match lib.groups.iter().find(|g| g.name == "Restored") {
            Some(g) => g.id,
            None => {
                let g = Group::new("Restored", "green");
                let id = g.id;
                lib.groups.push(g);
                id
            }
        };
    }
    snippet.modified = now;
    lib.snippets.push(snippet);
    true
}

/// Permanently deletes everything in the trash, leaving tombstones for folder sync.
pub fn empty_trash(lib: &mut Library, now: i64) {
    for t in lib.trash.drain(..) {
        lib.tombstones.insert(t.snippet.id, now);
    }
}

/// Groups of snippet ids that share an abbreviation or have identical content.
pub fn duplicates(lib: &Library) -> Vec<Vec<Uuid>> {
    let mut by_body: HashMap<&str, Vec<Uuid>> = HashMap::new();
    for s in lib.snippets.iter().filter(|s| !s.body.trim().is_empty()) {
        by_body.entry(s.body.trim()).or_default().push(s.id);
    }
    let mut groups: Vec<Vec<Uuid>> = by_body.into_values().filter(|ids| ids.len() > 1).collect();
    groups.sort();
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Snippet, TriggerMode};

    #[test]
    fn samples_are_valid() {
        assert_eq!(validate(&Library::samples()), Ok(()));
    }

    #[test]
    fn rejects_bad_abbreviations() {
        let mut lib = Library::samples();
        lib.snippets[1].abbreviations = vec!["TODAY".into()];
        assert!(validate(&lib).unwrap_err().contains("more than once"));
        lib.snippets[1].abbreviations = vec![" ".into()];
        assert!(validate(&lib).unwrap_err().contains("needs an abbreviation"));
        lib.snippets[1].hotkey = Some("CmdOrCtrl+1".into());
        assert_eq!(validate(&lib), Ok(()));
        lib.snippets[1].abbreviations = vec!["a b".into()];
        assert!(validate(&lib).unwrap_err().contains("spaces"));
    }

    #[test]
    fn same_abbreviation_is_fine_under_different_group_prefixes() {
        let mut lib = Library::samples();
        lib.groups[1].prefix = "w".into();
        lib.snippets[3].abbreviations = vec!["today".into()]; // in group 1
        assert_eq!(validate(&lib), Ok(()));
    }

    #[test]
    fn json_round_trips_plain_and_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/library.json");
        let lib = Library::samples();
        write_json(&path, &lib, None).unwrap();
        assert_eq!(read_json::<Library>(&path, None).unwrap(), Some(lib.clone()));
        write_json(&path, &lib, Some("pw")).unwrap();
        assert!(is_encrypted_file(&path));
        assert_eq!(read_json::<Library>(&path, None).unwrap_err(), LOCKED);
        assert!(read_json::<Library>(&path, Some("wrong")).is_err());
        assert_eq!(read_json::<Library>(&path, Some("pw")).unwrap(), Some(lib));
        assert_eq!(read_json::<Library>(&dir.path().join("missing.json"), None).unwrap(), None);
    }

    #[test]
    fn merge_skips_duplicates_and_reuses_groups_by_name() {
        let current = Library::samples();
        let mut incoming = Library::samples();
        let extra = Snippet::new(&incoming.groups[1], "Address", "addr", "1 Main St", TriggerMode::Space);
        incoming.snippets.push(extra);
        let (merged, added) = merge_import(&current, &incoming, 7);
        assert_eq!(added, 1);
        assert_eq!(merged.groups.len(), current.groups.len());
        let addr = merged.snippets.iter().find(|s| s.abbreviations == ["addr"]).unwrap();
        assert_eq!((addr.group_id, addr.modified), (current.groups[1].id, 7));
        assert_eq!(validate(&merged), Ok(()));
    }

    #[test]
    fn trash_restore_and_empty() {
        let mut lib = Library::samples();
        let id = lib.snippets[0].id;
        assert!(trash(&mut lib, id, 10));
        assert!(lib.snippet(id).is_none());
        assert!(restore(&mut lib, id, 11));
        assert!(lib.snippet(id).is_some());
        trash(&mut lib, id, 12);
        lib.groups.retain(|g| g.name != "General");
        empty_trash(&mut lib, 13);
        assert!(lib.trash.is_empty());
        assert_eq!(lib.tombstones.get(&id), Some(&13));
    }

    #[test]
    fn restore_recreates_missing_group() {
        let mut lib = Library::samples();
        let id = lib.snippets[0].id;
        trash(&mut lib, id, 1);
        lib.groups.retain(|g| g.name != "General");
        restore(&mut lib, id, 2);
        assert_eq!(lib.group(lib.snippet(id).unwrap().group_id).unwrap().name, "Restored");
    }

    #[test]
    fn finds_duplicate_content() {
        let mut lib = Library::samples();
        let mut copy = lib.snippets[0].clone();
        copy.id = Uuid::new_v4();
        copy.abbreviations = vec!["today2".into()];
        lib.snippets.push(copy.clone());
        assert_eq!(duplicates(&lib).len(), 1);
        assert!(duplicates(&lib)[0].contains(&copy.id));
    }
}
