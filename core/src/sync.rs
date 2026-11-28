//! Folder sync: merges two copies of the library (this device and the shared folder).
//! Last writer wins per snippet/group using `modified`; deletions travel as trash entries and tombstones.

use crate::model::{Library, Snippet, Trashed};
use std::collections::HashMap;
use uuid::Uuid;

/// Merges `remote` into `local`. Settings stay local (they are per device).
pub fn merge(local: &Library, remote: &Library) -> Library {
    let mut tombstones = local.tombstones.clone();
    for (id, at) in &remote.tombstones {
        let e = tombstones.entry(*id).or_insert(*at);
        *e = (*e).max(*at);
    }

    // Latest deletion time per id from both trashes.
    let mut deleted: HashMap<Uuid, &Trashed> = HashMap::new();
    for t in local.trash.iter().chain(&remote.trash) {
        let keep = deleted.get(&t.snippet.id).is_none_or(|old| old.deleted_at < t.deleted_at);
        if keep {
            deleted.insert(t.snippet.id, t);
        }
    }

    let snippets = newest(&local.snippets, &remote.snippets, |s| s.id, |s| s.modified)
        .into_iter()
        .filter(|s| {
            let gone_at = deleted.get(&s.id).map(|t| t.deleted_at).into_iter().chain(tombstones.get(&s.id).copied()).max();
            gone_at.is_none_or(|at| s.modified > at)
        })
        .collect::<Vec<Snippet>>();

    let live: std::collections::HashSet<Uuid> = snippets.iter().map(|s| s.id).collect();
    let trash = deleted
        .into_values()
        .filter(|t| !live.contains(&t.snippet.id) && !tombstones.contains_key(&t.snippet.id))
        .cloned()
        .collect();

    let mut groups = newest(&local.groups, &remote.groups, |g| g.id, |g| g.modified);
    if groups.is_empty() {
        groups = local.groups.clone();
    }
    let fallback = groups[0].id;
    let group_ids: std::collections::HashSet<Uuid> = groups.iter().map(|g| g.id).collect();
    let snippets = snippets
        .into_iter()
        .map(|mut s| {
            if !group_ids.contains(&s.group_id) {
                s.group_id = fallback;
            }
            s
        })
        .collect();

    Library { settings: local.settings.clone(), groups, snippets, trash, tombstones }
}

/// Union by id, keeping the copy with the larger `modified` (local wins ties). Local order first.
fn newest<T: Clone>(local: &[T], remote: &[T], id: impl Fn(&T) -> Uuid, modified: impl Fn(&T) -> i64) -> Vec<T> {
    let remote_by_id: HashMap<Uuid, &T> = remote.iter().map(|x| (id(x), x)).collect();
    let mut out: Vec<T> = local
        .iter()
        .map(|l| match remote_by_id.get(&id(l)) {
            Some(r) if modified(r) > modified(l) => (*r).clone(),
            _ => l.clone(),
        })
        .collect();
    let local_ids: std::collections::HashSet<Uuid> = local.iter().map(&id).collect();
    out.extend(remote.iter().filter(|r| !local_ids.contains(&id(r))).cloned());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Snippet, TriggerMode};
    use crate::store;

    #[test]
    fn newer_edit_wins_and_new_items_are_added() {
        let base = Library::samples();
        let mut local = base.clone();
        let mut remote = base.clone();
        local.snippets[0].body = "local".into();
        local.snippets[0].modified = 10;
        remote.snippets[0].body = "remote".into();
        remote.snippets[0].modified = 20;
        remote.snippets.push(Snippet::new(&remote.groups[0], "New", "new", "n", TriggerMode::Space));
        let merged = merge(&local, &remote);
        assert_eq!(merged.snippets[0].body, "remote");
        assert_eq!(merged.snippets.len(), base.snippets.len() + 1);
        assert_eq!(store::validate(&merged), Ok(()));
    }

    #[test]
    fn deletions_propagate_unless_edited_later() {
        let base = Library::samples();
        let id = base.snippets[1].id;
        let mut local = base.clone();
        store::trash(&mut local, id, 50);
        let remote = base.clone();
        let merged = merge(&local, &remote);
        assert!(merged.snippet(id).is_none());
        assert_eq!(merged.trash.len(), 1);

        let mut edited = base.clone();
        edited.snippets[1].modified = 60;
        let merged = merge(&local, &edited);
        assert!(merged.snippet(id).is_some());
        assert!(merged.trash.is_empty());
    }

    #[test]
    fn tombstones_remove_everywhere() {
        let base = Library::samples();
        let id = base.snippets[2].id;
        let mut remote = base.clone();
        store::trash(&mut remote, id, 5);
        store::empty_trash(&mut remote, 6);
        let merged = merge(&base, &remote);
        assert!(merged.snippet(id).is_none());
        assert!(merged.trash.is_empty());
        assert!(merged.tombstones.contains_key(&id));
    }
}
