//! Data model shared with the UI over JSON (camelCase keys).
//! Every field added after v0.1 has a default so older library files keep loading.

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// When a snippet fires after its abbreviation has been typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TriggerMode {
    /// Expand as soon as the last character of the abbreviation is typed.
    #[default]
    Immediate,
    /// Expand when a space follows the abbreviation.
    Space,
    /// Expand when one of the configured delimiters follows the abbreviation.
    AnyDelimiter,
}

/// How letter case is compared and carried into the expansion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum CaseMode {
    #[default]
    Insensitive,
    Sensitive,
    /// Match regardless of case and mirror it: `Thx` → `Thanks`, `THX` → `THANKS`.
    Adapt,
}

/// What a snippet's body contains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ContentType {
    #[default]
    Text,
    /// HTML pasted as rich text (with a plain-text fallback).
    Html,
    /// A `data:image/...;base64,` URL pasted as an image.
    Picture,
    /// File paths, one per line, pasted as file attachments.
    File,
}

/// Parses a file snippet's rendered body: one path per line, blank lines skipped,
/// a leading `~` resolved against `home` when given.
pub fn attachment_paths(body: &str, home: Option<&Path>) -> Vec<PathBuf> {
    body.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| match (home, line.strip_prefix('~')) {
            (Some(home), Some("")) => home.to_path_buf(),
            (Some(home), Some(rest)) if rest.starts_with(['/', '\\']) => home.join(&rest[1..]),
            _ => PathBuf::from(line),
        })
        .collect()
}

/// Where expansion is allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ScopeMode {
    /// Everywhere except the listed apps.
    #[default]
    AllExcept,
    /// Only in the listed apps.
    Only,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AppScope {
    pub mode: ScopeMode,
    pub apps: Vec<String>,
}

/// A single abbreviation → expansion pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub id: Uuid,
    pub group_id: Uuid,
    #[serde(default)]
    pub label: String,
    /// One or more abbreviations; v0.1 files used a single `abbreviation` string.
    #[serde(alias = "abbreviation", deserialize_with = "one_or_many")]
    pub abbreviations: Vec<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub content_type: ContentType,
    #[serde(default)]
    pub trigger: TriggerMode,
    /// Re-type the delimiter that triggered the expansion (aText: "keep delimiter").
    #[serde(default = "yes")]
    pub keep_delimiter: bool,
    #[serde(default)]
    pub case_mode: CaseMode,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub note: String,
    /// Global shortcut that inserts this snippet directly (e.g. `CmdOrCtrl+Alt+1`).
    #[serde(default)]
    pub hotkey: Option<String>,
    /// Unix seconds of the last edit; drives folder-sync merges.
    #[serde(default)]
    pub modified: i64,
}

/// A named collection of snippets that can be switched on or off as a whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: Uuid,
    pub name: String,
    #[serde(default = "yes")]
    pub is_enabled: bool,
    /// Group colour: a macOS system colour name (blue, purple, pink, red, orange, yellow, green, mint, teal, cyan, indigo, brown, gray).
    #[serde(default = "default_symbol")]
    pub symbol: String,
    /// Typed between the global prefix and each abbreviation of this group.
    #[serde(default)]
    pub prefix: String,
    /// Global shortcut that opens the search palette filtered to this group.
    #[serde(default)]
    pub hotkey: Option<String>,
    /// Overrides the global app scope for this group's snippets.
    #[serde(default)]
    pub scope: Option<AppScope>,
    #[serde(default)]
    pub modified: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Autocorrect {
    /// `hello. world` → `hello. World`.
    pub capitalize_sentences: bool,
    /// `THis` → `This`.
    pub fix_double_caps: bool,
    /// Words ending in `.` that don't end a sentence.
    pub sentence_exceptions: Vec<String>,
}

impl Default for Autocorrect {
    fn default() -> Self {
        Autocorrect {
            capitalize_sentences: false,
            fix_double_caps: false,
            sentence_exceptions: ["e.g.", "i.e.", "etc.", "vs.", "Mr.", "Mrs.", "Ms.", "Dr.", "St.", "approx."]
                .iter()
                .map(|s| s.to_string())
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Hotkeys {
    /// Search and insert a snippet without typing its abbreviation.
    pub search: Option<String>,
    /// Turn expansion on or off.
    pub toggle: Option<String>,
    /// Create a snippet from the selected text.
    pub from_selection: Option<String>,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Hotkeys {
            search: Some("CmdOrCtrl+Shift+Space".into()),
            toggle: None,
            from_selection: Some("CmdOrCtrl+Shift+S".into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupSettings {
    pub enabled: bool,
    pub interval_hours: u32,
    pub keep: u32,
}

impl Default for BackupSettings {
    fn default() -> Self {
        BackupSettings { enabled: true, interval_hours: 24, keep: 30 }
    }
}

/// Per-app workarounds for apps that drop or reorder synthetic keystrokes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AppCompat {
    pub app: String,
    /// Paste even short expansions instead of typing them.
    pub always_paste: bool,
    /// Pause between synthetic keystrokes.
    pub key_delay_ms: u32,
    /// Extra wait after pasting before restoring the clipboard.
    pub paste_delay_ms: u32,
    /// Erase with Left arrow + Shift-selection + Delete instead of Backspace.
    pub left_delete: bool,
    /// Paste rich text with "Paste and Match Style".
    pub paste_match_style: bool,
}

/// Global preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub enabled: bool,
    pub prefix: String,
    pub word_boundary: bool,
    pub sound: bool,
    /// Characters that complete an "any delimiter" abbreviation.
    pub delimiters: String,
    /// Typing Space while holding Shift never triggers an expansion.
    pub shift_space_suppresses: bool,
    pub app_mode: ScopeMode,
    /// Used when `app_mode` is `AllExcept`.
    pub disabled_apps: Vec<String>,
    /// Used when `app_mode` is `Only`.
    pub enabled_apps: Vec<String>,
    /// Never expand in windows whose title contains one of these.
    pub excluded_titles: Vec<String>,
    pub autocorrect: Autocorrect,
    /// Allow `{shell:...}` fields to run commands.
    pub allow_scripts: bool,
    pub hotkeys: Hotkeys,
    pub backup: BackupSettings,
    /// Folder (Dropbox, OneDrive, iCloud Drive, network share) holding the shared library.
    pub sync_folder: Option<String>,
    pub compat: Vec<AppCompat>,
}

pub const DEFAULT_DELIMITERS: &str = " \t\n.,;:!?()[]{}<>\"'/\\-";

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: true,
            prefix: ";".into(),
            word_boundary: true,
            sound: false,
            delimiters: DEFAULT_DELIMITERS.into(),
            shift_space_suppresses: false,
            app_mode: ScopeMode::AllExcept,
            disabled_apps: DEFAULT_DISABLED_APPS.iter().map(|s| s.to_string()).collect(),
            enabled_apps: Vec::new(),
            excluded_titles: Vec::new(),
            autocorrect: Autocorrect::default(),
            allow_scripts: false,
            hotkeys: Hotkeys::default(),
            backup: BackupSettings::default(),
            sync_folder: None,
            compat: Vec::new(),
        }
    }
}

/// Password managers and terminals, where expansion is risky or unwanted.
/// Entries are app names (macOS) or executable names without extension (Windows), matched ignoring case.
pub const DEFAULT_DISABLED_APPS: &[&str] = &[
    "1Password", "Bitwarden", "KeePassXC", "KeePass", "Keychain Access", "Passwords", "Terminal", "iTerm2",
    "Warp", "Ghostty", "kitty", "Alacritty", "WindowsTerminal", "cmd", "powershell", "pwsh",
];

/// A deleted snippet kept so it can be restored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trashed {
    pub snippet: Snippet,
    pub deleted_at: i64,
}

/// The whole on-disk document, also used for import and export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    #[serde(default)]
    pub settings: Settings,
    pub groups: Vec<Group>,
    pub snippets: Vec<Snippet>,
    #[serde(default)]
    pub trash: Vec<Trashed>,
    /// Ids permanently deleted (trash emptied), with the time; lets folder sync propagate deletions.
    #[serde(default)]
    pub tombstones: HashMap<Uuid, i64>,
}

fn yes() -> bool {
    true
}

fn default_symbol() -> String {
    "blue".into()
}

fn one_or_many<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(s) => vec![s],
        OneOrMany::Many(v) => v,
    })
}

impl Group {
    pub fn new(name: &str, symbol: &str) -> Self {
        Group {
            id: Uuid::new_v4(),
            name: name.into(),
            is_enabled: true,
            symbol: symbol.into(),
            prefix: String::new(),
            hotkey: None,
            scope: None,
            modified: 0,
        }
    }
}

impl Snippet {
    pub fn new(group: &Group, label: &str, abbreviation: &str, body: &str, trigger: TriggerMode) -> Self {
        Snippet {
            id: Uuid::new_v4(),
            group_id: group.id,
            label: label.into(),
            abbreviations: vec![abbreviation.into()],
            body: body.into(),
            content_type: ContentType::Text,
            trigger,
            keep_delimiter: true,
            case_mode: CaseMode::Insensitive,
            tags: Vec::new(),
            note: String::new(),
            hotkey: None,
            modified: 0,
        }
    }
}

impl Settings {
    /// Whether `c` completes an abbreviation for `trigger`.
    pub fn accepts(&self, trigger: TriggerMode, c: char) -> bool {
        match trigger {
            TriggerMode::Immediate => false,
            TriggerMode::Space => c == ' ',
            TriggerMode::AnyDelimiter => {
                let set = if self.delimiters.is_empty() { DEFAULT_DELIMITERS } else { &self.delimiters };
                set.contains(c)
            }
        }
    }
}

fn eq_name(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

impl AppScope {
    fn allows(&self, app: Option<&str>) -> bool {
        let listed = app.is_some_and(|a| self.apps.iter().any(|x| eq_name(x, a)));
        match self.mode {
            ScopeMode::AllExcept => !listed,
            // Unknown app (e.g. Linux): an allow-list can't be honoured, so stay permissive.
            ScopeMode::Only => app.is_none() || listed,
        }
    }
}

impl Library {
    /// Starter content shown on first launch.
    /// Ids are fixed so two fresh installs share the same samples instead of clashing in folder sync.
    pub fn samples() -> Self {
        let mut general = Group::new("General", "blue");
        general.id = Uuid::from_u128(0x5d1b_0000_0000_4000_8000_0000_0000_0001);
        let mut work = Group::new("Work", "orange");
        work.id = Uuid::from_u128(0x5d1b_0000_0000_4000_8000_0000_0000_0002);
        let mut thx = Snippet::new(
            &work,
            "Thanks reply",
            "thx",
            "Hi {input:Name},\n\nThank you for reaching out! {cursor}\n\nBest regards,",
            TriggerMode::Space,
        );
        thx.case_mode = CaseMode::Adapt;
        let snippets = vec![
            Snippet::new(&general, "Today's date", "today", "{date:MMMM do, yyyy}", TriggerMode::Immediate),
            Snippet::new(&general, "Timestamp", "now", "{date:yyyy-MM-dd HH:mm}", TriggerMode::Immediate),
            Snippet::new(&general, "Quote clipboard", "quote", "“{clipboard|trim}”", TriggerMode::Immediate),
            Snippet::new(&work, "Due next week", "due", "Due: {date+5bd:EEEE, MMM d}", TriggerMode::Space),
            thx,
        ];
        let snippets = snippets
            .into_iter()
            .zip(1u128..)
            .map(|(s, n)| Snippet { id: Uuid::from_u128(0x5d1b_0000_0000_4000_8000_0001_0000_0000 + n), ..s })
            .collect();
        Library {
            settings: Settings::default(),
            groups: vec![general, work],
            snippets,
            trash: Vec::new(),
            tombstones: HashMap::new(),
        }
    }

    pub fn group(&self, id: Uuid) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// Snippets in enabled groups, paired with their group.
    pub fn active_snippets(&self) -> impl Iterator<Item = (&Snippet, &Group)> {
        self.snippets.iter().filter_map(move |s| self.group(s.group_id).filter(|g| g.is_enabled).map(|g| (s, g)))
    }

    pub fn snippet(&self, id: Uuid) -> Option<&Snippet> {
        self.snippets.iter().find(|s| s.id == id)
    }

    /// Finds a snippet by any of its abbreviations (ignoring case and prefixes).
    pub fn snippet_by_abbreviation(&self, abbr: &str) -> Option<&Snippet> {
        self.snippets.iter().find(|s| s.abbreviations.iter().any(|a| a.eq_ignore_ascii_case(abbr)))
    }

    /// Whether `snippet` may expand in `app` (name, if known) / window `title` (if known).
    pub fn allowed_in(&self, snippet: &Snippet, app: Option<&str>, title: Option<&str>) -> bool {
        let s = &self.settings;
        if let Some(title) = title {
            let lower = title.to_lowercase();
            if s.excluded_titles.iter().any(|t| !t.trim().is_empty() && lower.contains(&t.trim().to_lowercase())) {
                return false;
            }
        }
        if let Some(scope) = self.group(snippet.group_id).and_then(|g| g.scope.as_ref()) {
            return scope.allows(app);
        }
        let global = match s.app_mode {
            ScopeMode::AllExcept => AppScope { mode: ScopeMode::AllExcept, apps: s.disabled_apps.clone() },
            ScopeMode::Only => AppScope { mode: ScopeMode::Only, apps: s.enabled_apps.clone() },
        };
        global.allows(app)
    }

    /// Compatibility overrides for `app`, if any.
    pub fn compat_for(&self, app: Option<&str>) -> Option<&AppCompat> {
        let app = app?;
        self.settings.compat.iter().find(|c| eq_name(&c.app, app))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_paths_one_per_line_with_home() {
        let home = std::path::Path::new("/home/me");
        let body = "  /tmp/a.pdf \n\n~/Docs/b c.txt\r\n~\nrelative.txt\n";
        assert_eq!(
            attachment_paths(body, Some(home)),
            vec![
                std::path::PathBuf::from("/tmp/a.pdf"),
                home.join("Docs/b c.txt"),
                home.to_path_buf(),
                std::path::PathBuf::from("relative.txt"),
            ]
        );
        assert_eq!(attachment_paths("~/x", None), vec![std::path::PathBuf::from("~/x")]);
        assert!(attachment_paths(" \n ", Some(home)).is_empty());
    }

    #[test]
    fn file_content_type_round_trips() {
        let json = serde_json::to_string(&ContentType::File).unwrap();
        assert_eq!(json, "\"file\"");
        assert_eq!(serde_json::from_str::<ContentType>(&json).unwrap(), ContentType::File);
    }

    #[test]
    fn loads_v1_files_with_single_abbreviation() {
        let json = r#"{"groups":[{"id":"6f1c9a8e-0000-4000-8000-000000000001","name":"G"}],
            "snippets":[{"id":"6f1c9a8e-0000-4000-8000-000000000002","groupId":"6f1c9a8e-0000-4000-8000-000000000001",
            "abbreviation":"sig","body":"x"}]}"#;
        let lib: Library = serde_json::from_str(json).unwrap();
        assert_eq!(lib.snippets[0].abbreviations, vec!["sig"]);
        assert!(lib.snippets[0].keep_delimiter);
        assert_eq!(lib.settings.prefix, ";");
    }

    #[test]
    fn app_scope_rules() {
        let mut lib = Library::samples();
        let s = lib.snippets[0].clone();
        assert!(!lib.allowed_in(&s, Some("terminal"), None));
        assert!(lib.allowed_in(&s, Some("TextEdit"), None));
        assert!(lib.allowed_in(&s, None, None));

        lib.settings.excluded_titles = vec!["Password".into()];
        assert!(!lib.allowed_in(&s, Some("Safari"), Some("Change password – Bank")));

        lib.settings.app_mode = ScopeMode::Only;
        lib.settings.enabled_apps = vec!["Mail".into()];
        assert!(lib.allowed_in(&s, Some("mail"), None));
        assert!(!lib.allowed_in(&s, Some("Safari"), None));

        lib.groups[0].scope = Some(AppScope { mode: ScopeMode::AllExcept, apps: vec![] });
        assert!(lib.allowed_in(&s, Some("Safari"), None));
    }
}
