//! Renders a snippet and types/pastes it into the focused app.

use crate::state::{lock, with_engine, AppState};
use base64::Engine as _;
use expand_core::model::{attachment_paths, ContentType};
use expand_core::template::{Action, NamedKey, Rendered};
use expand_core::Env;
use keyhook::{Injector, Key, Options, Step};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

const SCRIPT_TIMEOUT: Duration = Duration::from_secs(10);
const SCRIPT_POLL: Duration = Duration::from_millis(20);

/// What to insert and how much typed text to replace.
pub struct Request<'a> {
    pub snippet_id: Uuid,
    /// The abbreviation as typed ("" from palette/hotkeys).
    pub typed: &'a str,
    /// Characters already erased (counted for stats).
    pub replaced_chars: usize,
    /// Delimiter to re-type after the expansion.
    pub trailing: Option<char>,
    pub values: &'a HashMap<String, String>,
}

/// Options for the frontmost app from the library's compatibility list.
pub fn options_for(state: &AppState, app: Option<&str>) -> Options {
    with_engine(state, |e| {
        e.library().compat_for(app).map(|c| Options {
            key_delay_ms: c.key_delay_ms,
            paste_delay_ms: c.paste_delay_ms,
            always_paste: c.always_paste,
            left_delete: c.left_delete,
            paste_match_style: c.paste_match_style,
        })
    })
    .ok()
    .flatten()
    .unwrap_or_default()
}

pub fn injector(state: &AppState) -> Result<std::sync::Arc<Injector>, String> {
    lock(&state.injector).clone().ok_or_else(|| "Typing isn't available yet — check permissions.".to_string())
}

/// Renders and inserts a snippet. The abbreviation must already be erased.
pub fn insert(state: &AppState, req: &Request, opts: &Options) -> Result<(), String> {
    let injector = injector(state)?;
    let clipboard: Vec<String> = {
        let current = injector.clipboard_text().unwrap_or_default();
        std::iter::once(current).chain(lock(&state.clipboard_history).iter().skip(1).cloned()).collect()
    };
    let runner = |cmd: &str| run_shell(cmd);
    let env = Env { clipboard: &clipboard, values: req.values, run_script: Some(&runner) };
    let (rendered, content_type) = with_engine(state, |e| {
        let kind = e.library().snippet(req.snippet_id).map(|s| s.content_type).unwrap_or_default();
        e.expand(req.snippet_id, req.typed, req.replaced_chars, &env).map(|r| (r, kind))
    })??;

    state.pasting.store(true, Ordering::SeqCst);
    let result = match content_type {
        ContentType::Text => play_text(&injector, &rendered, req.trailing, opts),
        ContentType::Html => injector.paste_html(&rendered.text, &html_to_plain(&rendered.text), opts),
        ContentType::Picture => paste_picture(&injector, &rendered.text, opts),
        ContentType::File => resolve_attachments(&rendered.text).and_then(|files| injector.paste_files(&files, opts)),
    };
    state.pasting.store(false, Ordering::SeqCst);
    if content_type != ContentType::Text {
        if let Some(c) = req.trailing {
            injector.play(&[Step::Text(c.to_string())], 0, opts)?;
        }
    }
    result
}

fn play_text(injector: &Injector, rendered: &Rendered, trailing: Option<char>, opts: &Options) -> Result<(), String> {
    let mut steps: Vec<Step> = rendered
        .actions
        .iter()
        .map(|a| match a {
            Action::Text(t) => Step::Text(t.clone()),
            Action::Key(k) => Step::Key(key(*k)),
            Action::Delay(ms) => Step::Delay(*ms),
        })
        .collect();
    let mut caret_chars = rendered.caret_back;
    if let Some(c) = trailing {
        match steps.last_mut() {
            Some(Step::Text(t)) => t.push(c),
            _ => steps.push(Step::Text(c.to_string())),
        }
        if caret_chars > 0 {
            caret_chars += 1;
        }
    }
    let caret = graphemes_from_end(&rendered.text, trailing, caret_chars);
    injector.play(&steps, caret, opts)
}

fn key(k: NamedKey) -> Key {
    match k {
        NamedKey::Tab => Key::Tab,
        NamedKey::Enter => Key::Enter,
        NamedKey::Escape => Key::Escape,
        NamedKey::Backspace => Key::Backspace,
        NamedKey::Delete => Key::Delete,
        NamedKey::Left => Key::Left,
        NamedKey::Right => Key::Right,
        NamedKey::Up => Key::Up,
        NamedKey::Down => Key::Down,
        NamedKey::Home => Key::Home,
        NamedKey::End => Key::End,
        NamedKey::Space => Key::Space,
    }
}

/// The core counts characters (Unicode scalars); the Left arrow moves by user-perceived character.
fn graphemes_from_end(text: &str, trailing: Option<char>, chars: usize) -> usize {
    if chars == 0 {
        return 0;
    }
    let full: String = text.chars().chain(trailing).collect();
    let start = full.char_indices().rev().nth(chars.saturating_sub(1)).map_or(0, |(i, _)| i);
    full[start..].graphemes(true).count()
}

/// Strips tags and decodes the basic entities, for the plain-text fallback of rich snippets.
pub fn html_to_plain(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut tag = String::new();
    for c in html.chars() {
        match (in_tag, c) {
            (false, '<') => {
                in_tag = true;
                tag.clear();
            }
            (true, '>') => {
                in_tag = false;
                let name = tag.trim_start_matches('/').split_whitespace().next().unwrap_or("").to_ascii_lowercase();
                if matches!(name.as_str(), "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3") && !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
            }
            (true, _) => tag.push(c),
            (false, _) => out.push(c),
        }
    }
    out.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&").trim_end().to_string()
}

fn paste_picture(injector: &Injector, data_url: &str, opts: &Options) -> Result<(), String> {
    let b64 = data_url.split_once(";base64,").map(|(_, d)| d).ok_or("This picture snippet has no image data.")?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|e| format!("Bad image data: {e}"))?;
    let image = image::load_from_memory(&bytes).map_err(|e| format!("Couldn’t read this picture ({e}). Open the snippet and choose the picture again."))?.to_rgba8();
    let (w, h) = image.dimensions();
    injector.paste_image(w as usize, h as usize, image.into_raw(), opts)
}

/// Turns a file snippet's rendered body into existing absolute paths.
fn resolve_attachments(text: &str) -> Result<Vec<PathBuf>, String> {
    let files = attachment_paths(text, std::env::home_dir().as_deref());
    if files.is_empty() {
        return Err("This file snippet has no files.".into());
    }
    if let Some(rel) = files.iter().find(|p| !p.is_absolute()) {
        return Err(format!("“{}” isn't a full path. Choose the file again.", rel.display()));
    }
    let missing: Vec<String> = files.iter().filter(|p| !p.exists()).map(|p| p.display().to_string()).collect();
    if !missing.is_empty() {
        return Err(format!("Can't find {}.", missing.join(", ")));
    }
    Ok(files)
}

/// Runs a `{shell:...}` command with a timeout and returns stdout.
pub fn run_shell(cmd: &str) -> Result<String, String> {
    let mut child = if cfg!(windows) {
        Command::new("cmd").args(["/C", cmd]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
    } else {
        Command::new("sh").args(["-c", cmd]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
    }
    .map_err(|e| format!("Couldn't run script: {e}"))?;
    // Read stdout while the script runs: a full pipe (~64 KB) would otherwise block it until the timeout.
    let mut stdout = child.stdout.take().ok_or("Couldn't read the script's output")?;
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        stdout.read_to_string(&mut out).map(|_| out)
    });
    let started = Instant::now();
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(_) => break,
            None if started.elapsed() > SCRIPT_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Script timed out".into());
            }
            None => std::thread::sleep(SCRIPT_POLL),
        }
    }
    reader.join().map_err(|_| "Couldn't read the script's output".to_string())?.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_attachments_and_reports_missing() {
        let dir = std::env::temp_dir();
        let found = resolve_attachments(&format!("{}\n", dir.display())).unwrap();
        assert_eq!(found, vec![dir.clone()]);

        let missing = dir.join("snipdesk-no-such-file.pdf");
        let err = resolve_attachments(&format!("{}\n{}", dir.display(), missing.display())).unwrap_err();
        assert!(err.contains("snipdesk-no-such-file.pdf"), "{err}");

        assert!(resolve_attachments("relative.txt").unwrap_err().contains("full path"));
        assert!(resolve_attachments("  \n").unwrap_err().contains("no files"));
    }

    #[test]
    fn counts_graphemes_not_scalars() {
        assert_eq!(graphemes_from_end("abc", None, 2), 2);
        assert_eq!(graphemes_from_end("hi e\u{301}", Some('!'), 3), 2);
        assert_eq!(graphemes_from_end("x", None, 0), 0);
    }

    #[test]
    fn strips_html() {
        assert_eq!(html_to_plain("<p>Hi <b>there</b></p><p>A &amp; B</p>"), "Hi there\nA & B");
    }

    #[test]
    fn shell_runs_and_times_out() {
        assert_eq!(run_shell("echo hi").unwrap().trim(), "hi");
    }

    #[test]
    fn shell_returns_output_larger_than_the_pipe_buffer() {
        let cmd = if cfg!(windows) { "for /L %i in (1,1,20000) do @echo 0123456789" } else { "yes 0123456789 | head -n 20000" };
        let started = Instant::now();
        let out = run_shell(cmd).unwrap();
        assert_eq!(out.lines().count(), 20000);
        assert!(started.elapsed() < SCRIPT_TIMEOUT, "blocked on a full pipe");
    }
}
