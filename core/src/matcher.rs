//! Rolling keystroke buffer that detects typed abbreviations and autocorrect opportunities.

use crate::model::{CaseMode, Group, Library, TriggerMode};
use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use uuid::Uuid;

const MAX_BUFFER: usize = 96;

/// A detected abbreviation, ready to be rendered and injected.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Match {
    pub snippet_id: Uuid,
    /// Characters to erase: prefixes + abbreviation + delimiter (if any).
    pub delete_count: usize,
    /// Delimiter that completed the abbreviation.
    pub delimiter: Option<char>,
    /// Whether to type the delimiter again after the expansion.
    pub retype_delimiter: bool,
    /// The abbreviation exactly as typed, without prefixes.
    pub typed: String,
}

/// A small fix-up from autocorrect: erase `delete_count` characters, then type `text`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Correction {
    pub delete_count: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Snippet(Match),
    Correction(Correction),
}

#[derive(Debug, Default)]
pub struct Matcher {
    buffer: VecDeque<char>,
}

impl Matcher {
    /// Feeds typed text (usually one character). `shift` tells whether Shift was held.
    pub fn feed(&mut self, input: &str, shift: bool, lib: &Library) -> Option<Hit> {
        for c in input.chars() {
            let c = if c == '\r' { '\n' } else { c };
            if c.is_control() && c != '\n' && c != '\t' {
                self.reset();
                continue;
            }
            self.buffer.push_back(c);
            if self.buffer.len() > MAX_BUFFER {
                self.buffer.pop_front();
            }
            let suppress_space = shift && c == ' ' && lib.settings.shift_space_suppresses;
            if let Some(found) = (!suppress_space).then(|| self.find(lib)).flatten() {
                self.reset();
                return Some(Hit::Snippet(found));
            }
            if let Some(fix) = self.autocorrect(lib) {
                // Keep the corrected text in the buffer so later abbreviations still see it.
                for _ in 0..fix.delete_count {
                    self.buffer.pop_back();
                }
                self.buffer.extend(fix.text.chars());
                return Some(Hit::Correction(fix));
            }
            if c == '\n' {
                self.reset();
            }
        }
        None
    }

    pub fn backspace(&mut self) {
        self.buffer.pop_back();
    }

    pub fn reset(&mut self) {
        self.buffer.clear();
    }

    /// The word currently being typed (letters/digits after the last delimiter) — used by
    /// "search by last typed letters".
    pub fn current_word(&self) -> String {
        let word: Vec<char> = self.buffer.iter().rev().take_while(|c| !c.is_whitespace()).copied().collect();
        word.into_iter().rev().collect()
    }

    fn find(&mut self, lib: &Library) -> Option<Match> {
        let buf: &[char] = self.buffer.make_contiguous();
        let last = *buf.last()?;
        let global = lib.settings.prefix.as_str();
        let global_len = global.chars().count();
        let groups: HashMap<Uuid, &Group> = lib.groups.iter().filter(|g| g.is_enabled).map(|g| (g.id, g)).collect();
        let mut best: Option<(usize, Match)> = None;

        for snippet in &lib.snippets {
            let Some(group) = groups.get(&snippet.group_id) else { continue };
            let (head_len, delimiter) = match snippet.trigger {
                TriggerMode::Immediate => (buf.len(), None),
                t if lib.settings.accepts(t, last) => (buf.len() - 1, Some(last)),
                _ => continue,
            };
            let case_sensitive = snippet.case_mode == CaseMode::Sensitive;
            let prefix_len = global_len + group.prefix.chars().count();
            for abbr in snippet.abbreviations.iter().filter(|a| !a.is_empty()) {
                // Compare backwards from the newest character: most snippets fail on the first one.
                let key = abbr.chars().rev().chain(group.prefix.chars().rev()).chain(global.chars().rev());
                let Some(key_len) = ends_with(&buf[..head_len], key, case_sensitive) else { continue };
                if best.as_ref().is_some_and(|(len, _)| *len >= key_len) {
                    continue;
                }
                let start = head_len - key_len;
                if lib.settings.word_boundary && start > 0 && buf[start - 1].is_alphanumeric() {
                    continue;
                }
                let found = Match {
                    snippet_id: snippet.id,
                    delete_count: key_len + usize::from(delimiter.is_some()),
                    delimiter,
                    retype_delimiter: snippet.keep_delimiter,
                    typed: buf[start + prefix_len..head_len].iter().collect(),
                };
                best = Some((key_len, found));
            }
        }
        best.map(|(_, m)| m)
    }

    fn autocorrect(&self, lib: &Library) -> Option<Correction> {
        let ac = &lib.settings.autocorrect;
        let buf: Vec<char> = self.buffer.iter().copied().collect();
        let last = *buf.last()?;
        if ac.fix_double_caps && !last.is_alphanumeric() {
            if let Some(fix) = double_caps(&buf) {
                return Some(fix);
            }
        }
        if ac.capitalize_sentences && last.is_lowercase() {
            return capitalize_sentence(&buf, &ac.sentence_exceptions);
        }
        None
    }
}

/// `THis ` → `This `: a word of 3+ letters starting with exactly two capitals.
fn double_caps(buf: &[char]) -> Option<Correction> {
    let delim = *buf.last()?;
    let body = &buf[..buf.len() - 1];
    let start = body.iter().rposition(|c| !c.is_alphabetic()).map_or(0, |i| i + 1);
    let word = &body[start..];
    let ok = word.len() >= 3
        && word[0].is_uppercase()
        && word[1].is_uppercase()
        && word[2..].iter().all(|c| c.is_lowercase());
    // Only when we saw the whole word (it starts after a boundary we know about).
    if !ok || start == 0 {
        return None;
    }
    let fixed: String = std::iter::once(word[0]).chain(word[1].to_lowercase()).chain(word[2..].iter().copied()).chain([delim]).collect();
    Some(Correction { delete_count: word.len() + 1, text: fixed })
}

/// `end. new` → `end. New` when the first letter of a sentence is typed in lower case.
fn capitalize_sentence(buf: &[char], exceptions: &[String]) -> Option<Correction> {
    let letter = *buf.last()?;
    let before = &buf[..buf.len() - 1];
    // The letter must start a word: preceded by whitespace…
    let ws_start = before.iter().rposition(|c| !c.is_whitespace())? + 1;
    if ws_start == before.len() {
        return None;
    }
    // …which follows a sentence-ending mark.
    let mark = before[ws_start - 1];
    if !matches!(mark, '.' | '!' | '?') {
        return None;
    }
    if mark == '.' {
        let word_start = before[..ws_start].iter().rposition(|c| c.is_whitespace()).map_or(0, |i| i + 1);
        let word: String = before[word_start..ws_start].iter().collect();
        if exceptions.iter().any(|e| e.eq_ignore_ascii_case(&word)) || word.matches('.').count() > 1 {
            return None;
        }
    }
    Some(Correction { delete_count: 1, text: letter.to_uppercase().collect() })
}

fn char_eq(x: char, y: char, case_sensitive: bool) -> bool {
    x == y
        || (!case_sensitive
            && if x.is_ascii() && y.is_ascii() { x.eq_ignore_ascii_case(&y) } else { x.to_lowercase().eq(y.to_lowercase()) })
}

/// If `buf` ends with `key_rev` (given newest character first), returns the key's length.
fn ends_with(buf: &[char], key_rev: impl Iterator<Item = char>, case_sensitive: bool) -> Option<usize> {
    let mut len = 0;
    for k in key_rev {
        len += 1;
        let &c = buf.len().checked_sub(len).and_then(|i| buf.get(i))?;
        if !char_eq(c, k, case_sensitive) {
            return None;
        }
    }
    Some(len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Group, Settings, Snippet};

    fn lib_with(snippets: Vec<(&str, TriggerMode, CaseMode)>, prefix: &str) -> Library {
        let group = Group::new("G", "📁");
        let snippets = snippets
            .into_iter()
            .map(|(abbr, trigger, case_mode)| {
                let mut s = Snippet::new(&group, abbr, abbr, "x", trigger);
                s.case_mode = case_mode;
                s
            })
            .collect();
        let mut lib = Library::samples();
        lib.settings = Settings { prefix: prefix.into(), ..Settings::default() };
        lib.groups = vec![group];
        lib.snippets = snippets;
        lib
    }

    fn type_all(m: &mut Matcher, lib: &Library, text: &str) -> Option<Hit> {
        text.chars().find_map(|c| m.feed(&c.to_string(), false, lib))
    }

    fn snippet_hit(h: Option<Hit>) -> Option<Match> {
        match h {
            Some(Hit::Snippet(m)) => Some(m),
            _ => None,
        }
    }

    #[test]
    fn immediate_trigger_matches_prefix_and_abbreviation() {
        let lib = lib_with(vec![("sig", TriggerMode::Immediate, CaseMode::Insensitive)], ";");
        let found = snippet_hit(type_all(&mut Matcher::default(), &lib, "hello ;sig")).unwrap();
        assert_eq!((found.delete_count, found.delimiter, found.typed.as_str()), (4, None, "sig"));
        assert!(type_all(&mut Matcher::default(), &lib, "sig").is_none());
    }

    #[test]
    fn delimiter_triggers_and_keep_flag() {
        let mut lib = lib_with(vec![("brb", TriggerMode::AnyDelimiter, CaseMode::Insensitive)], "");
        let found = snippet_hit(type_all(&mut Matcher::default(), &lib, "brb.")).unwrap();
        assert_eq!((found.delimiter, found.retype_delimiter, found.delete_count), (Some('.'), true, 4));
        lib.snippets[0].keep_delimiter = false;
        assert!(!snippet_hit(type_all(&mut Matcher::default(), &lib, "brb ")).unwrap().retype_delimiter);
        lib.settings.delimiters = " ".into();
        assert!(type_all(&mut Matcher::default(), &lib, "brb.").is_none());
    }

    #[test]
    fn multiple_abbreviations_and_group_prefix() {
        let mut lib = lib_with(vec![("addr", TriggerMode::Space, CaseMode::Insensitive)], "");
        lib.snippets[0].abbreviations.push("ad".into());
        assert_eq!(snippet_hit(type_all(&mut Matcher::default(), &lib, "ad ")).unwrap().typed, "ad");
        assert_eq!(snippet_hit(type_all(&mut Matcher::default(), &lib, "addr ")).unwrap().typed, "addr");
        lib.groups[0].prefix = "w.".into();
        assert!(type_all(&mut Matcher::default(), &lib, "addr ").is_none());
        assert_eq!(snippet_hit(type_all(&mut Matcher::default(), &lib, "w.addr ")).unwrap().delete_count, 7);
    }

    #[test]
    fn shift_space_can_suppress_expansion() {
        let mut lib = lib_with(vec![("thx", TriggerMode::Space, CaseMode::Insensitive)], "");
        lib.settings.shift_space_suppresses = true;
        let mut m = Matcher::default();
        type_all(&mut m, &lib, "thx");
        assert!(m.feed(" ", true, &lib).is_none());
        let mut m = Matcher::default();
        type_all(&mut m, &lib, "thx");
        assert!(m.feed(" ", false, &lib).is_some());
    }

    #[test]
    fn word_boundary_case_and_longest_match() {
        let lib = lib_with(vec![("ty", TriggerMode::Space, CaseMode::Insensitive)], "");
        assert!(type_all(&mut Matcher::default(), &lib, "pretty ").is_none());
        assert!(type_all(&mut Matcher::default(), &lib, "so ty ").is_some());
        let lib = lib_with(vec![("Sig", TriggerMode::Immediate, CaseMode::Sensitive)], "");
        assert!(type_all(&mut Matcher::default(), &lib, "sig").is_none());
        let lib = lib_with(
            vec![("ad", TriggerMode::Space, CaseMode::Insensitive), ("addr", TriggerMode::Space, CaseMode::Insensitive)],
            "",
        );
        assert_eq!(snippet_hit(type_all(&mut Matcher::default(), &lib, "addr ")).unwrap().typed, "addr");
    }

    #[test]
    fn buffer_editing_and_disabled_groups() {
        let mut lib = lib_with(vec![("sig", TriggerMode::Immediate, CaseMode::Insensitive)], "");
        let mut m = Matcher::default();
        type_all(&mut m, &lib, "sx");
        m.backspace();
        assert!(type_all(&mut m, &lib, "ig").is_some());
        type_all(&mut m, &lib, "si\r");
        assert!(type_all(&mut m, &lib, "g").is_none());
        lib.groups[0].is_enabled = false;
        assert!(type_all(&mut Matcher::default(), &lib, "sig").is_none());
    }

    #[test]
    fn autocorrect_double_caps_and_sentences() {
        let mut lib = lib_with(vec![], "");
        lib.settings.autocorrect.fix_double_caps = true;
        lib.settings.autocorrect.capitalize_sentences = true;
        let fix = |text: &str| match type_all(&mut Matcher::default(), &lib, text) {
            Some(Hit::Correction(c)) => Some(c),
            _ => None,
        };
        assert_eq!(fix("so THis "), Some(Correction { delete_count: 5, text: "This ".into() }));
        assert_eq!(fix("so THE "), None);
        assert_eq!(fix("so OK "), None);
        assert_eq!(fix("done. next"), Some(Correction { delete_count: 1, text: "N".into() }));
        assert_eq!(fix("see e.g. this"), None);
        assert_eq!(fix("version 1.5 x"), None);
    }

    #[test]
    fn current_word_tracks_typing() {
        let lib = lib_with(vec![], "");
        let mut m = Matcher::default();
        type_all(&mut m, &lib, "hello ;ad");
        assert_eq!(m.current_word(), ";ad");
    }
}
