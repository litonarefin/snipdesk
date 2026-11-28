//! `snipdesk://` links and command-line arguments (forwarded from a second instance).
//!
//! Links: `snipdesk://open`, `toggle`, `enable`, `disable`, `search`, `expand?abbr=sig`, `import?path=/x.json`.
//! CLI:   `snipdesk --toggle | --enable | --disable | --search | --expand sig | --import file.json`.

use crate::popups;
use crate::state::{with_engine, AppState};
use crate::tray;
use std::thread;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, PartialEq)]
pub enum Command {
    Open,
    Toggle,
    Enable(bool),
    Search,
    Expand(String),
    Import(String),
}

pub fn parse_url(url: &str) -> Option<Command> {
    let rest = url.strip_prefix("snipdesk://")?;
    let (action, query) = rest.split_once('?').unwrap_or((rest, ""));
    let param = |key: &str| {
        query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| percent_decode(v)))
    };
    Some(match action.trim_end_matches('/') {
        "open" | "" => Command::Open,
        "toggle" => Command::Toggle,
        "enable" => Command::Enable(true),
        "disable" => Command::Enable(false),
        "search" => Command::Search,
        "expand" => Command::Expand(param("abbr")?),
        "import" => Command::Import(param("path")?),
        _ => return None,
    })
}

pub fn parse_args(args: &[String]) -> Vec<Command> {
    let mut out = Vec::new();
    let mut it = args.iter().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--toggle" => out.push(Command::Toggle),
            "--enable" => out.push(Command::Enable(true)),
            "--disable" => out.push(Command::Enable(false)),
            "--search" => out.push(Command::Search),
            "--expand" => out.extend(it.next().map(|a| Command::Expand(a.clone()))),
            "--import" => out.extend(it.next().map(|p| Command::Import(p.clone()))),
            url if url.starts_with("snipdesk://") => out.extend(parse_url(url)),
            _ => {}
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let decoded = (bytes[i] == b'%')
            .then(|| Some((hex(*bytes.get(i + 1)?)? << 4) | hex(*bytes.get(i + 2)?)?))
            .flatten();
        match (decoded, bytes[i]) {
            (Some(b), _) => {
                out.push(b);
                i += 3;
            }
            (None, b'+') => {
                out.push(b' ');
                i += 1;
            }
            (None, b) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn run(app: &AppHandle, command: Command) {
    let state = app.state::<AppState>();
    match command {
        Command::Open => tray::show_main(app),
        Command::Toggle => tray::toggle_enabled(app),
        Command::Enable(on) => tray::set_enabled_setting(app, on),
        Command::Search => popups::open_palette(app, None),
        Command::Expand(abbr) => {
            let Ok(Some(id)) = with_engine(&state, |e| e.library().snippet_by_abbreviation(&abbr).map(|s| s.id)) else {
                let _ = app.emit("toast-error", format!("No snippet with abbreviation “{abbr}”."));
                return;
            };
            let app = app.clone();
            thread::spawn(move || {
                if let Err(e) = popups::run_insert_flow(&app, id, "", 0, None) {
                    let _ = app.emit("toast-error", e);
                }
            });
        }
        Command::Import(path) => {
            let result = crate::commands::import_path(app, std::path::Path::new(&path));
            match result {
                Ok(n) => {
                    let _ = app.emit("toast", format!("Imported {n} snippets"));
                    let _ = app.emit("library-changed", ());
                }
                Err(e) => {
                    let _ = app.emit("toast-error", e);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_links_and_args() {
        assert_eq!(parse_url("snipdesk://toggle"), Some(Command::Toggle));
        assert_eq!(parse_url("snipdesk://expand?abbr=my%20sig"), Some(Command::Expand("my sig".into())));
        assert_eq!(parse_url("snipdesk://import?path=%2Ftmp%2Fa.json"), Some(Command::Import("/tmp/a.json".into())));
        assert_eq!(parse_url("snipdesk://expand"), None);
        assert_eq!(parse_url("https://x"), None);
        let args: Vec<String> = ["app", "--expand", "sig", "--toggle", "snipdesk://search"].iter().map(|s| s.to_string()).collect();
        assert_eq!(parse_args(&args), vec![Command::Expand("sig".into()), Command::Toggle, Command::Search]);
    }
}
