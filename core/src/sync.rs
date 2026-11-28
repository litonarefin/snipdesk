//! Folder sync: merges two copies of the library (this device and the shared folder).
//! Last writer wins per snippet/group using `modified`; deletions travel as trash entries and tombstones.

use crate::model::{Library, Snippet, Trashed};
use crate::store;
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
    let mut trash: Vec<Trashed> = deleted
        .into_values()
        .filter(|t| !live.contains(&t.snippet.id) && !tombstones.contains_key(&t.snippet.id))
        .cloned()
        .collect();

    // Groups share the tombstone map with snippets (ids never collide); a deletion wins unless edited later.
    let all_groups = newest(&local.groups, &remote.groups, |g| g.id, |g| g.modified);
    let mut groups: Vec<_> =
        all_groups.iter().filter(|g| tombstones.get(&g.id).is_none_or(|at| g.modified > *at)).cloned().collect();
    if groups.is_empty() {
        groups = if all_groups.is_empty() { local.groups.clone() } else { all_groups };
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

    let mut merged = Library { settings: local.settings.clone(), groups, snippets, trash: Vec::new(), tombstones };
    trash.extend(resolve_abbreviation_clashes(&mut merged));
    merged.trash = trash;
    merged
}

/// Two devices can give different snippets the same abbreviation. The newer snippet (by `modified`,
/// then by id so both devices agree) keeps it; the other loses that abbreviation, and goes to the
/// trash if it has nothing left to trigger it. Returns the snippets moved to the trash.
fn resolve_abbreviation_clashes(lib: &mut Library) -> Vec<Trashed> {
    let mut order: Vec<usize> = (0..lib.snippets.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&lib.snippets[a], &lib.snippets[b]);
        b.modified.cmp(&a.modified).then(a.id.cmp(&b.id))
    });
    // Typed key -> `modified` of the snippet that keeps it.
    let mut taken: HashMap<String, i64> = HashMap::new();
    let mut kept: Vec<(Vec<String>, i64)> = vec![(Vec::new(), 0); lib.snippets.len()];
    for i in order {
        let s = &lib.snippets[i];
        let mut lost_to = i64::MIN;
        let abbreviations = s
            .abbreviations
            .iter()
            .filter(|a| {
                if a.trim().is_empty() {
                    return true;
                }
                match taken.get(&store::typed_key(lib, s.group_id, a)) {
                    Some(&winner) => {
                        lost_to = lost_to.max(winner);
                        false
                    }
                    None => {
                        taken.insert(store::typed_key(lib, s.group_id, a), s.modified);
                        true
                    }
                }
            })
            .cloned()
            .collect();
        kept[i] = (abbreviations, lost_to);
    }
    let mut trashed = Vec::new();
    let snippets = std::mem::take(&mut lib.snippets);
    for (mut s, (abbreviations, lost_to)) in snippets.into_iter().zip(kept) {
        if abbreviations.len() == s.abbreviations.len() {
            lib.snippets.push(s);
        } else if abbreviations.iter().all(|a| a.trim().is_empty()) && s.hotkey.is_none() {
            // Deleted as of the winner's edit, so every device produces the same trash entry.
            trashed.push(Trashed { deleted_at: lost_to.max(s.modified), snippet: s });
        } else {
            s.abbreviations = abbreviations;
            lib.snippets.push(s);
        }
    }
    trashed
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

    #[test]
    fn two_fresh_installs_merge_cleanly() {
        let merged = merge(&Library::samples(), &Library::samples());
        assert_eq!(merged.snippets.len(), Library::samples().snippets.len());
        assert_eq!(merged.groups.len(), Library::samples().groups.len());
        assert_eq!(store::validate(&merged), Ok(()));
    }

    #[test]
    fn abbreviation_clash_keeps_newer_and_is_the_same_on_both_devices() {
        let base = Library::samples();
        let mut a = base.clone();
        let mut b = base.clone();
        let mut old = Snippet::new(&a.groups[0], "Old", "addr", "old", TriggerMode::Space);
        old.modified = 10;
        a.snippets.push(old.clone());
        let mut new = Snippet::new(&b.groups[0], "New", "addr", "new", TriggerMode::Space);
        new.abbreviations.push("home".into());
        new.modified = 20;
        b.snippets.push(new.clone());
        // A snippet keeps its other abbreviations when only one clashes.
        let mut partial = Snippet::new(&b.groups[0], "Partial", "today", "p", TriggerMode::Space);
        partial.abbreviations.push("tdy".into());
        partial.modified = 30;
        b.snippets.push(partial.clone());

        for merged in [merge(&a, &b), merge(&b, &a)] {
            assert_eq!(store::validate(&merged), Ok(()));
            assert_eq!(merged.snippet(new.id).unwrap().abbreviations, ["addr", "home"]);
            assert!(merged.snippet(old.id).is_none());
            assert!(merged.trash.iter().any(|t| t.snippet.id == old.id));
            // "today" belongs to the sample (older, modified 0)... newer wins, so the sample loses it.
            assert_eq!(merged.snippet(partial.id).unwrap().abbreviations, ["today", "tdy"]);
            assert!(merged.snippet(base.snippets[0].id).is_none());
        }
        let ids = |l: &Library| {
            let mut v: Vec<Uuid> = l.snippets.iter().map(|s| s.id).collect();
            v.sort();
            v
        };
        assert_eq!(ids(&merge(&a, &b)), ids(&merge(&b, &a)));
    }

    #[test]
    fn deleted_groups_stay_deleted() {
        let base = Library::samples();
        let work = base.groups[1].id;
        let mut local = base.clone();
        local.groups.retain(|g| g.id != work);
        for s in &mut local.snippets {
            s.group_id = base.groups[0].id;
        }
        local.tombstones.insert(work, 5);
        for merged in [merge(&local, &base), merge(&base, &local)] {
            assert!(merged.group(work).is_none());
            assert_eq!(store::validate(&merged), Ok(()));
        }
        // A group edited after the deletion survives it.
        let mut edited = base.clone();
        edited.groups[1].modified = 6;
        assert!(merge(&local, &edited).group(work).is_some());
    }
}
