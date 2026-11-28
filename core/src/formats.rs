//! Import/export: CSV (column mapping; covers aText and TextExpander CSV exports),
//! macOS Text Replacements (`.plist`), and espanso match files (`.yml`).
//! Importers return a standalone `Library`; callers merge it with `store::merge_import`.

use crate::model::{CaseMode, Group, Library, Snippet, TriggerMode};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Which CSV column holds what (0-based).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvMapping {
    pub has_header: bool,
    pub abbreviation: usize,
    pub content: usize,
    pub label: Option<usize>,
    pub group: Option<usize>,
}

fn reader(text: &str) -> csv::Reader<&[u8]> {
    csv::ReaderBuilder::new().has_headers(false).flexible(true).from_reader(text.as_bytes())
}

/// First rows of a CSV file, for the column-mapping dialog.
pub fn csv_preview(text: &str, rows: usize) -> Result<Vec<Vec<String>>, String> {
    reader(text)
        .records()
        .take(rows)
        .map(|r| r.map(|rec| rec.iter().map(str::to_string).collect()).map_err(|e| format!("Invalid CSV: {e}")))
        .collect()
}

fn empty_library() -> Library {
    let mut lib = Library::samples();
    lib.groups.clear();
    lib.snippets.clear();
    lib
}

fn group_named(lib: &mut Library, name: &str, symbol: &str) -> uuid::Uuid {
    if let Some(g) = lib.groups.iter().find(|g| g.name == name) {
        return g.id;
    }
    let g = Group::new(name, symbol);
    let id = g.id;
    lib.groups.push(g);
    id
}

pub fn import_csv(text: &str, map: &CsvMapping, default_group: &str) -> Result<Library, String> {
    let mut lib = empty_library();
    for (i, record) in reader(text).records().enumerate() {
        let rec = record.map_err(|e| format!("Invalid CSV: {e}"))?;
        if i == 0 && map.has_header {
            continue;
        }
        let col = |c: Option<usize>| c.and_then(|c| rec.get(c)).map(str::trim).unwrap_or("");
        let abbr = col(Some(map.abbreviation));
        if abbr.is_empty() {
            continue;
        }
        let group_name = Some(col(map.group)).filter(|g| !g.is_empty()).unwrap_or(default_group).to_string();
        let gid = group_named(&mut lib, &group_name, "gray");
        let group = lib.group(gid).cloned().expect("group just ensured");
        let label = Some(col(map.label)).filter(|l| !l.is_empty()).unwrap_or(abbr);
        let body = rec.get(map.content).unwrap_or("").to_string();
        lib.snippets.push(Snippet::new(&group, label, &abbr.replace(char::is_whitespace, ""), &body, TriggerMode::AnyDelimiter));
    }
    Ok(lib)
}

pub fn export_csv(lib: &Library) -> Result<String, String> {
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record(["abbreviation", "content", "label", "group"]).map_err(|e| e.to_string())?;
    for s in &lib.snippets {
        let group = lib.group(s.group_id).map_or("", |g| g.name.as_str());
        w.write_record([s.abbreviations.join(" ").as_str(), &s.body, &s.label, group]).map_err(|e| e.to_string())?;
    }
    String::from_utf8(w.into_inner().map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

#[derive(Debug, Serialize, Deserialize)]
struct Replacement {
    phrase: String,
    shortcut: String,
}

/// Imports the `.plist` produced by dragging entries out of System Settings → Keyboard → Text Replacements.
pub fn import_text_replacements(bytes: &[u8]) -> Result<Library, String> {
    let items: Vec<Replacement> = plist::from_bytes(bytes).map_err(|e| format!("Not a Text Replacements file: {e}"))?;
    let mut lib = empty_library();
    let gid = group_named(&mut lib, "Text Replacements", "purple");
    let group = lib.group(gid).cloned().expect("group just ensured");
    for r in items.into_iter().filter(|r| !r.shortcut.trim().is_empty()) {
        let body = r.phrase.replace('{', "{{");
        lib.snippets.push(Snippet::new(&group, &r.shortcut, r.shortcut.trim(), &body, TriggerMode::AnyDelimiter));
    }
    Ok(lib)
}

/// Exports plain-text snippets for macOS Text Replacements (fields can't be represented and are skipped).
pub fn export_text_replacements(lib: &Library) -> Result<Vec<u8>, String> {
    let items: Vec<Replacement> = lib
        .snippets
        .iter()
        .filter(|s| !s.body.contains('{') || s.body.contains("{{"))
        .flat_map(|s| {
            s.abbreviations
                .iter()
                .map(|a| Replacement { phrase: s.body.replace("{{", "{"), shortcut: format!("{}{a}", lib.settings.prefix) })
        })
        .collect();
    let mut out = Vec::new();
    plist::to_writer_xml(&mut out, &items).map_err(|e| e.to_string())?;
    Ok(out)
}

#[derive(Deserialize)]
struct EspansoFile {
    #[serde(default)]
    matches: Vec<EspansoMatch>,
    #[serde(default)]
    global_vars: Vec<EspansoVar>,
}

#[derive(Deserialize)]
struct EspansoMatch {
    trigger: Option<String>,
    #[serde(default)]
    triggers: Vec<String>,
    replace: Option<String>,
    #[serde(default)]
    word: bool,
    #[serde(default)]
    propagate_case: bool,
    label: Option<String>,
    #[serde(default)]
    vars: Vec<EspansoVar>,
}

#[derive(Deserialize, Clone)]
struct EspansoVar {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    params: HashMap<String, serde_yaml::Value>,
}

/// Imports an espanso match file. Triggers lose a leading `:` (SnipDesk's own prefix takes its place).
pub fn import_espanso(text: &str) -> Result<Library, String> {
    let file: EspansoFile = serde_yaml::from_str(text).map_err(|e| format!("Not an espanso match file: {e}"))?;
    let mut lib = empty_library();
    let gid = group_named(&mut lib, "espanso", "teal");
    let group = lib.group(gid).cloned().expect("group just ensured");
    let var_re = Regex::new(r"\{\{\s*([A-Za-z0-9_]+)\s*\}\}").expect("static regex");
    for m in file.matches {
        let Some(replace) = m.replace else { continue };
        let triggers: Vec<String> = m
            .trigger
            .into_iter()
            .chain(m.triggers)
            .map(|t| t.trim().trim_start_matches(':').to_string())
            .filter(|t| !t.is_empty() && !t.contains(char::is_whitespace))
            .collect();
        if triggers.is_empty() {
            continue;
        }
        let vars: HashMap<String, EspansoVar> =
            file.global_vars.iter().chain(&m.vars).map(|v| (v.name.clone(), v.clone())).collect();
        let body = convert_espanso_body(&replace, &vars, &var_re);
        let label = m.label.unwrap_or_else(|| triggers[0].clone());
        let trigger = if m.word { TriggerMode::AnyDelimiter } else { TriggerMode::Immediate };
        let mut s = Snippet::new(&group, &label, &triggers[0], &body, trigger);
        s.abbreviations = triggers;
        if m.propagate_case {
            s.case_mode = CaseMode::Adapt;
        }
        lib.snippets.push(s);
    }
    Ok(lib)
}

fn convert_espanso_body(replace: &str, vars: &HashMap<String, EspansoVar>, var_re: &Regex) -> String {
    let mut out = String::new();
    let mut last = 0;
    for caps in var_re.captures_iter(replace) {
        let whole = caps.get(0).expect("match");
        out.push_str(&replace[last..whole.start()].replace('{', "{{").replace("$|$", "{cursor}"));
        let name = &caps[1];
        let converted = match vars.get(name) {
            _ if name == "clipboard" => Some("{clipboard}".to_string()),
            Some(v) if v.kind == "clipboard" => Some("{clipboard}".to_string()),
            Some(v) if v.kind == "date" => {
                let format = v.params.get("format").and_then(|f| f.as_str()).unwrap_or("%Y-%m-%d");
                Some(format!("{{date:{}}}", strftime_to_ldml(format)))
            }
            Some(v) if v.kind == "shell" => v.params.get("cmd").and_then(|c| c.as_str()).map(|c| format!("{{shell:{c}}}")),
            _ => None,
        };
        out.push_str(&converted.unwrap_or_else(|| whole.as_str().replace('{', "{{")));
        last = whole.end();
    }
    out.push_str(&replace[last..].replace('{', "{{").replace("$|$", "{cursor}"));
    out
}

/// Converts common strftime codes to Unicode date patterns; literal text is quoted.
pub fn strftime_to_ldml(f: &str) -> String {
    let mut out = String::new();
    let mut literal = String::new();
    let flush = |lit: &mut String, out: &mut String| {
        if !lit.is_empty() {
            out.push('\'');
            out.push_str(&lit.replace('\'', "''"));
            out.push('\'');
            lit.clear();
        }
    };
    let mut chars = f.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            if c.is_ascii_alphabetic() {
                literal.push(c);
            } else {
                flush(&mut literal, &mut out);
                out.push(c);
            }
            continue;
        }
        let code = match chars.next() {
            Some('-') => chars.next().map(|n| (n, true)),
            Some(n) => Some((n, false)),
            None => None,
        };
        let Some((code, unpadded)) = code else { break };
        let token = match (code, unpadded) {
            ('Y', _) => "yyyy",
            ('y', _) => "yy",
            ('m', false) => "MM",
            ('m', true) => "M",
            ('d', false) => "dd",
            ('d', true) | ('e', _) => "d",
            ('H', false) => "HH",
            ('H', true) => "H",
            ('I', false) => "hh",
            ('I', true) => "h",
            ('M', _) => "mm",
            ('S', _) => "ss",
            ('p', _) => "a",
            ('A', _) => "EEEE",
            ('a', _) => "EEE",
            ('B', _) => "MMMM",
            ('b', _) | ('h', _) => "MMM",
            ('%', _) => "%",
            _ => "",
        };
        flush(&mut literal, &mut out);
        out.push_str(token);
    }
    flush(&mut literal, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;

    #[test]
    fn csv_round_trip_with_mapping() {
        let csv = "abbr,text,name,folder\nsig,\"Best,\nMo\",Signature,Mail\naddr,1 Main St,,\n";
        let preview = csv_preview(csv, 2).unwrap();
        assert_eq!(preview[1][1], "Best,\nMo");
        let map = CsvMapping { has_header: true, abbreviation: 0, content: 1, label: Some(2), group: Some(3) };
        let lib = import_csv(csv, &map, "Imported").unwrap();
        assert_eq!(lib.snippets.len(), 2);
        assert_eq!(lib.group(lib.snippets[0].group_id).unwrap().name, "Mail");
        assert_eq!(lib.group(lib.snippets[1].group_id).unwrap().name, "Imported");
        assert_eq!(lib.snippets[1].label, "addr");
        assert_eq!(store::validate(&lib), Ok(()));
        assert!(export_csv(&lib).unwrap().starts_with("abbreviation,content,label,group\nsig,\"Best,\nMo\",Signature,Mail"));
    }

    #[test]
    fn text_replacements_round_trip() {
        let mut lib = Library::samples();
        lib.snippets[0].body = "plain {{x}".into();
        let bytes = export_text_replacements(&lib).unwrap();
        let back = import_text_replacements(&bytes).unwrap();
        assert_eq!(back.snippets.len(), 1); // the other samples use fields
        assert_eq!(back.snippets[0].abbreviations, [";today"]);
        assert_eq!(back.snippets[0].body, "plain {{x}");
    }

    #[test]
    fn espanso_import_converts_vars() {
        let yaml = r#"
matches:
  - trigger: ":sig"
    replace: "Best,\nMo {literal}"
  - triggers: [":ty", ":thx"]
    replace: "Thanks!$|$"
    word: true
    propagate_case: true
  - trigger: ":now"
    replace: "It is {{time}} {{unknown}} {{clipboard}}"
    vars:
      - name: time
        type: date
        params:
          format: "%H:%M on %-d %B"
"#;
        let lib = import_espanso(yaml).unwrap();
        assert_eq!(lib.snippets[0].abbreviations, ["sig"]);
        assert_eq!(lib.snippets[0].body, "Best,\nMo {{literal}");
        assert_eq!(lib.snippets[1].abbreviations, ["ty", "thx"]);
        assert_eq!((lib.snippets[1].trigger, lib.snippets[1].case_mode), (TriggerMode::AnyDelimiter, CaseMode::Adapt));
        assert_eq!(lib.snippets[1].body, "Thanks!{cursor}");
        assert_eq!(lib.snippets[2].body, "It is {date:HH:mm 'on' d MMMM} {{{{unknown}} {clipboard}");
    }

    #[test]
    fn strftime_conversion() {
        assert_eq!(strftime_to_ldml("%Y-%m-%d"), "yyyy-MM-dd");
        assert_eq!(strftime_to_ldml("%A, %B %-d at %I:%M %p"), "EEEE, MMMM d 'at' hh:mm a");
    }
}
