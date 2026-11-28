//! Snippet templates: `{field:arg|filter:arg}` placeholders rendered into keyboard actions.
//!
//! Fields
//! - `{date}` `{time}` `{utc}` with operations and a format, e.g. `{date+5bd@monthend~15m:EEEE do}`:
//!   offsets `+N`/`-N` in `m` minutes, `h` hours, `d` days, `bd` business days, `w` weeks, `M` months, `y` years;
//!   anchors `@weekstart @weekend @monthstart @monthend @yearstart @yearend`; rounding `~Nm` / `~Nh`.
//! - `{clipboard}` / `{clipboard:2}` (clipboard history, 0 = current), `{cursor}`
//! - `{snippet:abbr}` inserts another snippet; `{key:tab}` / `{key:enter*2}` presses keys; `{delay:300}` waits (ms)
//! - Fill-in: `{input:Name=default}`, `{choice:Name=a,b,c}`, `{multi:Name=a,b,c}`, `{number:Name=1}`,
//!   `{dateinput:Name}` — fields with the same name share one value
//! - `{calc:qty * price}` (uses fill-in values), `{random:a,b,c}`, `{shell:command}` (only when scripts are allowed)
//!
//! Filters (chain with `|`): `upper lower title capitalize trim`, `replace:from:to`, `sub:regex:with`,
//! `extract:regex`, `default:text`. `{{` is a literal `{`. Unknown fields stay as typed so mistakes are visible.

use crate::calc;
use crate::datefmt;
use crate::model::{CaseMode, Library};
use chrono::{Datelike, Duration, Months, NaiveDate, NaiveDateTime, Timelike, Weekday};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX_NESTING: usize = 4;
const MAX_DELAY_MS: u64 = 10_000;
const MAX_KEY_REPEAT: usize = 50;

/// A key the injector can press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NamedKey {
    Tab,
    Enter,
    Escape,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Space,
}

impl NamedKey {
    fn parse(s: &str) -> Option<NamedKey> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "tab" => NamedKey::Tab,
            "enter" | "return" => NamedKey::Enter,
            "esc" | "escape" => NamedKey::Escape,
            "backspace" => NamedKey::Backspace,
            "delete" | "del" => NamedKey::Delete,
            "left" => NamedKey::Left,
            "right" => NamedKey::Right,
            "up" => NamedKey::Up,
            "down" => NamedKey::Down,
            "home" => NamedKey::Home,
            "end" => NamedKey::End,
            "space" => NamedKey::Space,
            _ => return None,
        })
    }
}

/// One step of an expansion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum Action {
    Text(String),
    Key(NamedKey),
    Delay(u64),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rendered {
    /// All text actions joined: used for previews, stats and rich-text fallbacks.
    pub text: String,
    pub actions: Vec<Action>,
    /// Characters to move left after everything is inserted (for `{cursor}`); 0 if keys follow the cursor.
    pub caret_back: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldKind {
    Input,
    Choice,
    Multi,
    Number,
    Date,
}

/// A fill-in field the user completes before the snippet is inserted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormField {
    pub name: String,
    pub kind: FieldKind,
    pub options: Vec<String>,
    pub default: String,
}

/// Runs a `{shell:...}` command and returns its output.
pub type ScriptRunner<'a> = &'a dyn Fn(&str) -> Result<String, String>;

pub struct Context<'a> {
    pub now: NaiveDateTime,
    pub utc_now: NaiveDateTime,
    /// Index 0 is the current clipboard.
    pub clipboard: &'a [String],
    pub case_mode: CaseMode,
    pub typed: &'a str,
    pub values: &'a HashMap<String, String>,
    pub library: Option<&'a Library>,
    /// Runs `{shell:...}`; `None` means scripts are not allowed.
    pub run_script: Option<ScriptRunner<'a>>,
    /// Escape field output as HTML (rich-text snippets).
    pub html: bool,
    pub seed: u64,
}

impl<'a> Context<'a> {
    /// A context with no clipboard, values, library or scripts — handy for previews and tests.
    pub fn basic(now: NaiveDateTime, values: &'a HashMap<String, String>) -> Context<'a> {
        Context {
            now,
            utc_now: now,
            clipboard: &[],
            case_mode: CaseMode::Insensitive,
            typed: "",
            values,
            library: None,
            run_script: None,
            html: false,
            seed: 0x9E37_79B9_7F4A_7C15,
        }
    }
}

// ---------- parsing ----------

enum Piece<'b> {
    Literal(&'b str),
    Escaped,
    Field { raw: &'b str, inner: &'b str },
}

fn pieces(body: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(open) = rest.find('{') {
        if open > 0 {
            out.push(Piece::Literal(&rest[..open]));
        }
        let tail = &rest[open..];
        if let Some(after) = tail.strip_prefix("{{") {
            out.push(Piece::Escaped);
            rest = after;
            continue;
        }
        let Some(close) = tail.find('}') else {
            out.push(Piece::Literal(tail));
            return out;
        };
        out.push(Piece::Field { raw: &tail[..=close], inner: &tail[1..close] });
        rest = &tail[close + 1..];
    }
    if !rest.is_empty() {
        out.push(Piece::Literal(rest));
    }
    out
}

/// Splits on `sep` unless escaped with a backslash; unescapes `\sep`.
fn split_unescaped(s: &str, sep: char) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&sep) {
            parts.last_mut().unwrap().push(sep);
            chars.next();
        } else if c == sep {
            parts.push(String::new());
        } else {
            parts.last_mut().unwrap().push(c);
        }
    }
    parts
}

struct FieldSpec {
    name: String,
    arg: Option<String>,
    filters: Vec<String>,
}

fn parse_field(inner: &str) -> FieldSpec {
    let mut parts = split_unescaped(inner, '|').into_iter();
    let head = parts.next().unwrap_or_default();
    let (name, arg) = match head.split_once(':') {
        Some((n, a)) => (n.trim().to_string(), Some(a.to_string())),
        None => (head.trim().to_string(), None),
    };
    FieldSpec { name, arg, filters: parts.collect() }
}

/// `Name=default` → ("Name", "default").
fn name_default(arg: &str) -> (String, String) {
    match arg.split_once('=') {
        Some((n, d)) => (n.trim().to_string(), d.to_string()),
        None => (arg.trim().to_string(), String::new()),
    }
}

fn options(list: &str) -> Vec<String> {
    split_unescaped(list, ',').into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

fn form_field(spec: &FieldSpec) -> Option<FormField> {
    let kind = match spec.name.as_str() {
        "input" => FieldKind::Input,
        "choice" => FieldKind::Choice,
        "multi" => FieldKind::Multi,
        "number" => FieldKind::Number,
        "dateinput" => FieldKind::Date,
        _ => return None,
    };
    let (name, rest) = name_default(spec.arg.as_deref()?);
    if name.is_empty() {
        return None;
    }
    let (opts, default) = match kind {
        FieldKind::Choice => {
            let o = options(&rest);
            let d = o.first().cloned().unwrap_or_default();
            (o, d)
        }
        FieldKind::Multi => (options(&rest), String::new()),
        _ => (Vec::new(), rest),
    };
    Some(FormField { name, kind, options: opts, default })
}

/// Fill-in fields the user must complete, in order of first appearance (nested snippets included).
pub fn form_fields(body: &str, library: Option<&Library>) -> Vec<FormField> {
    let mut out = Vec::new();
    collect_fields(body, library, 0, &mut out);
    out
}

fn collect_fields(body: &str, library: Option<&Library>, depth: usize, out: &mut Vec<FormField>) {
    for piece in pieces(body) {
        let Piece::Field { inner, .. } = piece else { continue };
        let spec = parse_field(inner);
        if let Some(field) = form_field(&spec) {
            if !out.iter().any(|f| f.name == field.name) {
                out.push(field);
            }
        } else if spec.name == "snippet" && depth < MAX_NESTING {
            if let Some(nested) = spec.arg.as_deref().and_then(|a| library?.snippet_by_abbreviation(a.trim())) {
                collect_fields(&nested.body, library, depth + 1, out);
            }
        }
    }
}

// ---------- rendering ----------

struct Out {
    actions: Vec<Action>,
    /// Index into `actions` and char offset where `{cursor}` was placed.
    cursor: Option<usize>,
}

impl Out {
    fn text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        // A new action starts right at the cursor so the caret position stays exact.
        let at_cursor = self.cursor == Some(self.actions.len());
        if let (false, Some(Action::Text(last))) = (at_cursor, self.actions.last_mut()) {
            last.push_str(s);
            return;
        }
        self.actions.push(Action::Text(s.to_string()));
    }
}

pub fn render(body: &str, ctx: &Context) -> Rendered {
    let mut out = Out { actions: Vec::new(), cursor: None };
    let mut rng = ctx.seed;
    render_into(body, ctx, 0, &mut out, &mut rng);
    finish(out, ctx)
}

fn render_into(body: &str, ctx: &Context, depth: usize, out: &mut Out, rng: &mut u64) {
    for piece in pieces(body) {
        match piece {
            Piece::Literal(s) => out.text(s),
            Piece::Escaped => out.text("{"),
            Piece::Field { raw, inner } => {
                let spec = parse_field(inner);
                match spec.name.as_str() {
                    "cursor" if out.cursor.is_none() && depth == 0 => out.cursor = Some(out.actions.len()),
                    "cursor" => {}
                    "key" => push_keys(spec.arg.as_deref(), raw, out),
                    "delay" => match spec.arg.as_deref().and_then(|a| a.trim().parse::<u64>().ok()) {
                        Some(ms) => out.actions.push(Action::Delay(ms.min(MAX_DELAY_MS))),
                        None => out.text(raw),
                    },
                    "snippet" if depth < MAX_NESTING => {
                        match spec.arg.as_deref().and_then(|a| ctx.library?.snippet_by_abbreviation(a.trim())) {
                            Some(nested) => render_into(&nested.body, ctx, depth + 1, out, rng),
                            None => out.text(raw),
                        }
                    }
                    _ => match value(&spec, ctx, rng) {
                        Some(v) => {
                            let v = apply_filters(v, &spec.filters);
                            out.text(&if ctx.html { escape_html(&v) } else { v });
                        }
                        None => out.text(raw),
                    },
                }
            }
        }
    }
}

fn push_keys(arg: Option<&str>, raw: &str, out: &mut Out) {
    let Some(arg) = arg else { return out.text(raw) };
    let (name, count) = match arg.split_once('*') {
        Some((n, c)) => (n, c.trim().parse::<usize>().unwrap_or(1)),
        None => (arg, 1),
    };
    match NamedKey::parse(name) {
        Some(key) => {
            for _ in 0..count.clamp(1, MAX_KEY_REPEAT) {
                out.actions.push(Action::Key(key));
            }
        }
        None => out.text(raw),
    }
}

fn value(spec: &FieldSpec, ctx: &Context, rng: &mut u64) -> Option<String> {
    let arg = spec.arg.as_deref();
    match spec.name.as_str() {
        "clipboard" => {
            let index = arg.map_or(Some(0), |a| a.trim().parse::<usize>().ok())?;
            Some(ctx.clipboard.get(index).cloned().unwrap_or_default())
        }
        "calc" => {
            let result = calc::eval(arg?, ctx.values).map(calc::format_number);
            Some(result.unwrap_or_else(|e| format!("[{e}]")))
        }
        "random" => {
            let opts = options(arg?);
            if opts.is_empty() {
                return None;
            }
            *rng ^= *rng << 13;
            *rng ^= *rng >> 7;
            *rng ^= *rng << 17;
            Some(opts[(*rng % opts.len() as u64) as usize].clone())
        }
        "shell" => {
            let run = ctx.run_script?;
            Some(run(arg?).map(|s| s.trim_end_matches(['\n', '\r']).to_string()).unwrap_or_else(|e| format!("[{e}]")))
        }
        _ => {
            if let Some(field) = form_field(spec) {
                let v = ctx.values.get(&field.name).cloned().unwrap_or(field.default);
                return Some(if field.kind == FieldKind::Multi { v.split(',').map(str::trim).collect::<Vec<_>>().join(", ") } else { v });
            }
            date_field(&spec.name, arg, ctx)
        }
    }
}

// ---------- dates ----------

fn date_field(name: &str, pattern: Option<&str>, ctx: &Context) -> Option<String> {
    let (base, ops, default) = if let Some(r) = name.strip_prefix("date") {
        (ctx.now, r, "yyyy-MM-dd")
    } else if let Some(r) = name.strip_prefix("time") {
        (ctx.now, r, "HH:mm")
    } else {
        let r = name.strip_prefix("utc")?;
        (ctx.utc_now, r, "yyyy-MM-dd'T'HH:mm:ss'Z'")
    };
    let when = apply_date_ops(base, ops)?;
    Some(datefmt::format(&when, pattern.unwrap_or(default)))
}

/// Applies `+3d`, `-2bd`, `@monthend`, `~15m` … left to right.
pub fn apply_date_ops(mut dt: NaiveDateTime, ops: &str) -> Option<NaiveDateTime> {
    let mut rest = ops.trim();
    while !rest.is_empty() {
        let op = rest.chars().next()?;
        let body = &rest[1..];
        let len = body.find(['+', '-', '@', '~']).unwrap_or(body.len());
        let token = &body[..len];
        rest = &body[len..];
        dt = match op {
            '+' | '-' => offset(dt, token, if op == '+' { 1 } else { -1 })?,
            '@' => anchor(dt, token)?,
            '~' => round(dt, token)?,
            _ => return None,
        };
    }
    Some(dt)
}

fn offset(dt: NaiveDateTime, token: &str, sign: i64) -> Option<NaiveDateTime> {
    let digits = token.chars().take_while(char::is_ascii_digit).count();
    let n: i64 = token[..digits].parse().ok()?;
    let unit = &token[digits..];
    let n = n.checked_mul(sign)?;
    match unit {
        "m" => dt.checked_add_signed(Duration::try_minutes(n)?),
        "h" => dt.checked_add_signed(Duration::try_hours(n)?),
        "d" => dt.checked_add_signed(Duration::try_days(n)?),
        "w" => dt.checked_add_signed(Duration::try_weeks(n)?),
        "bd" => business_days(dt, n),
        "M" => add_months(dt, n),
        "y" => add_months(dt, n.checked_mul(12)?),
        _ => None,
    }
}

fn add_months(dt: NaiveDateTime, n: i64) -> Option<NaiveDateTime> {
    let months = Months::new(u32::try_from(n.unsigned_abs()).ok()?);
    if n >= 0 { dt.checked_add_months(months) } else { dt.checked_sub_months(months) }
}

fn business_days(mut dt: NaiveDateTime, n: i64) -> Option<NaiveDateTime> {
    if n.unsigned_abs() > 100_000 {
        return None;
    }
    let step = Duration::days(n.signum());
    let mut left = n.abs();
    while left > 0 {
        dt = dt.checked_add_signed(step)?;
        if !matches!(dt.weekday(), Weekday::Sat | Weekday::Sun) {
            left -= 1;
        }
    }
    Some(dt)
}

fn anchor(dt: NaiveDateTime, token: &str) -> Option<NaiveDateTime> {
    let d = dt.date();
    let date = match token {
        "weekstart" => d - Duration::days(i64::from(d.weekday().num_days_from_monday())),
        "weekend" => d + Duration::days(6 - i64::from(d.weekday().num_days_from_monday())),
        "monthstart" => d.with_day(1)?,
        "monthend" => last_of_month(d)?,
        "yearstart" => NaiveDate::from_ymd_opt(d.year(), 1, 1)?,
        "yearend" => NaiveDate::from_ymd_opt(d.year(), 12, 31)?,
        _ => return None,
    };
    Some(date.and_time(dt.time()))
}

fn last_of_month(d: NaiveDate) -> Option<NaiveDate> {
    let first_next = if d.month() == 12 {
        NaiveDate::from_ymd_opt(d.year() + 1, 1, 1)?
    } else {
        NaiveDate::from_ymd_opt(d.year(), d.month() + 1, 1)?
    };
    first_next.pred_opt()
}

fn round(dt: NaiveDateTime, token: &str) -> Option<NaiveDateTime> {
    let digits = token.chars().take_while(char::is_ascii_digit).count();
    let n: i64 = token[..digits].parse().ok().filter(|&n| n > 0)?;
    let step = match &token[digits..] {
        "m" => n * 60,
        "h" => n * 3600,
        _ => return None,
    };
    let secs = i64::from(dt.num_seconds_from_midnight());
    let rounded = (secs + step / 2) / step * step;
    dt.date().and_hms_opt(0, 0, 0)?.checked_add_signed(Duration::seconds(rounded))
}

// ---------- filters ----------

fn apply_filters(mut v: String, filters: &[String]) -> String {
    for f in filters {
        let (name, arg) = match f.split_once(':') {
            Some((n, a)) => (n.trim(), Some(a)),
            None => (f.trim(), None),
        };
        v = match (name, arg) {
            ("upper", _) => v.to_uppercase(),
            ("lower", _) => v.to_lowercase(),
            ("trim", _) => v.trim().to_string(),
            ("capitalize", _) => capitalize_first(&v),
            ("title", _) => v.split(' ').map(capitalize_first).collect::<Vec<_>>().join(" "),
            ("default", Some(d)) if v.trim().is_empty() => d.to_string(),
            ("replace", Some(a)) => match a.split_once(':') {
                Some((from, to)) if !from.is_empty() => v.replace(from, to),
                _ => v,
            },
            ("sub", Some(a)) => match a.rsplit_once(':').and_then(|(re, to)| Regex::new(re).ok().map(|r| (r, to))) {
                Some((re, to)) => re.replace_all(&v, to).into_owned(),
                None => v,
            },
            ("extract", Some(re)) => match Regex::new(re) {
                Ok(re) => re
                    .captures(&v)
                    .map(|c| c.get(1).or_else(|| c.get(0)).map_or("", |m| m.as_str()).to_string())
                    .unwrap_or_default(),
                Err(_) => v,
            },
            _ => v,
        };
    }
    v
}

fn capitalize_first(s: &str) -> String {
    match s.char_indices().find(|(_, c)| c.is_alphabetic()) {
        Some((i, c)) => format!("{}{}{}", &s[..i], c.to_uppercase(), &s[i + c.len_utf8()..]),
        None => s.to_string(),
    }
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

// ---------- finishing ----------

fn finish(out: Out, ctx: &Context) -> Rendered {
    let mut actions = out.actions;
    adapt_case(&mut actions, ctx);
    let caret_back = match out.cursor {
        Some(i) if actions[i.min(actions.len())..].iter().all(|a| matches!(a, Action::Text(_))) => actions[i.min(actions.len())..]
            .iter()
            .map(|a| if let Action::Text(t) = a { t.chars().count() } else { 0 })
            .sum(),
        _ => 0,
    };
    let text = actions.iter().filter_map(|a| if let Action::Text(t) = a { Some(t.as_str()) } else { None }).collect();
    Rendered { text, actions, caret_back }
}

fn adapt_case(actions: &mut [Action], ctx: &Context) {
    if ctx.case_mode != CaseMode::Adapt {
        return;
    }
    let letters: Vec<char> = ctx.typed.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase()) {
        for a in actions.iter_mut() {
            if let Action::Text(t) = a {
                *t = t.to_uppercase();
            }
        }
    } else if letters.first().is_some_and(|c| c.is_uppercase()) {
        if let Some(Action::Text(t)) = actions.iter_mut().find(|a| matches!(a, Action::Text(t) if t.chars().any(char::is_alphabetic))) {
            *t = capitalize_first(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Group, Snippet, TriggerMode};

    fn now() -> NaiveDateTime {
        // Thursday
        NaiveDate::from_ymd_opt(2026, 3, 5).unwrap().and_hms_opt(9, 37, 0).unwrap()
    }

    fn r(body: &str) -> Rendered {
        let values = HashMap::new();
        render(body, &Context::basic(now(), &values))
    }

    fn with<'a>(values: &'a HashMap<String, String>, f: impl FnOnce(&mut Context<'a>)) -> Context<'a> {
        let mut ctx = Context::basic(now(), values);
        f(&mut ctx);
        ctx
    }

    #[test]
    fn plain_text_and_escapes() {
        assert_eq!(r("hello").actions, vec![Action::Text("hello".into())]);
        assert_eq!(r("{{date}").text, "{date}");
        assert_eq!(r("{nope} {open").text, "{nope} {open");
    }

    #[test]
    fn date_offsets_anchors_rounding_and_ordinals() {
        assert_eq!(r("{date}").text, "2026-03-05");
        assert_eq!(r("{date+7d:EEEE, MMM do}").text, "Thursday, Mar 12th");
        assert_eq!(r("{date+2bd:EEE d}").text, "Mon 9"); // Thu → Fri, (skip weekend) → Mon
        assert_eq!(r("{date-1bd:EEE d}").text, "Wed 4");
        assert_eq!(r("{date+1M:yyyy-MM-dd}").text, "2026-04-05");
        assert_eq!(r("{date-1y:yyyy}").text, "2025");
        assert_eq!(r("{date@monthend:d}").text, "31");
        assert_eq!(r("{date+1M@monthend:MMM d}").text, "Apr 30");
        assert_eq!(r("{date@weekstart:EEE d}").text, "Mon 2");
        assert_eq!(r("{date@weekend:EEE d}").text, "Sun 8");
        assert_eq!(r("{time~15m}").text, "09:30");
        assert_eq!(r("{time+20m~1h}").text, "10:00");
        assert_eq!(r("{date+9999999999999M}").text, "{date+9999999999999M}");
    }

    #[test]
    fn keys_delays_and_cursor() {
        let out = r("a{key:tab}b{delay:200}{key:enter*2}");
        assert_eq!(
            out.actions,
            vec![
                Action::Text("a".into()),
                Action::Key(NamedKey::Tab),
                Action::Text("b".into()),
                Action::Delay(200),
                Action::Key(NamedKey::Enter),
                Action::Key(NamedKey::Enter),
            ]
        );
        assert_eq!(out.text, "ab");
        let c = r("Hi {cursor}!\nBye");
        assert_eq!((c.text.as_str(), c.caret_back), ("Hi !\nBye", 5));
        assert_eq!(r("{cursor}x{key:tab}").caret_back, 0);
        assert_eq!(r("{key:nope}").text, "{key:nope}");
    }

    #[test]
    fn filters_chain() {
        let clip = vec!["  hello world  ".to_string(), "older".to_string()];
        let values = HashMap::new();
        let ctx = with(&values, |c| c.clipboard = &clip);
        assert_eq!(render("{clipboard|trim|upper}", &ctx).text, "HELLO WORLD");
        assert_eq!(render("{clipboard|trim|title}", &ctx).text, "Hello World");
        assert_eq!(render("{clipboard:1}", &ctx).text, "older");
        assert_eq!(render("{clipboard:5|default:none}", &ctx).text, "none");
        assert_eq!(render("{clipboard|replace:world:there|trim}", &ctx).text, "hello there");
        assert_eq!(render(r"{clipboard|sub:\s+:-|trim}", &ctx).text, "-hello-world-");
        assert_eq!(render(r"{clipboard|extract:(w\w+)}", &ctx).text, "world");
    }

    #[test]
    fn form_fields_are_collected_and_shared() {
        let body = "Dear {input:Name=Sam}, {choice:Size=S,M,L} x {number:Qty=2} {input:Name} {multi:Extras=a,b}";
        let fields = form_fields(body, None);
        let names: Vec<_> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Name", "Size", "Qty", "Extras"]);
        assert_eq!(fields[1].default, "S");
        assert_eq!(fields[1].options, ["S", "M", "L"]);

        let values: HashMap<String, String> = [("Name", "Ana"), ("Extras", "a,b")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let ctx = Context::basic(now(), &values);
        assert_eq!(render(body, &ctx).text, "Dear Ana, S x 2 Ana a, b");
    }

    #[test]
    fn calc_uses_field_values() {
        let values: HashMap<String, String> = [("qty", "3"), ("price", "2.5")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let ctx = Context::basic(now(), &values);
        assert_eq!(render("{calc:qty*price}", &ctx).text, "7.5");
        assert!(render("{calc:nope}", &ctx).text.starts_with("[Unknown field"));
    }

    #[test]
    fn nested_snippets_render_and_contribute_fields() {
        let g = Group::new("G", "📁");
        let mut lib = Library::samples();
        lib.groups.push(g.clone());
        lib.snippets.push(Snippet::new(&g, "Sig", "sig", "-- {input:Sender}", TriggerMode::Immediate));
        lib.snippets.push(Snippet::new(&g, "Loop", "loop", "x{snippet:loop}", TriggerMode::Immediate));
        assert_eq!(form_fields("Hi{snippet:sig}", Some(&lib))[0].name, "Sender");
        let values: HashMap<String, String> = [("Sender".to_string(), "Mo".to_string())].into();
        let ctx = with(&values, |c| c.library = Some(&lib));
        assert_eq!(render("Hi{snippet:sig}", &ctx).text, "Hi-- Mo");
        assert_eq!(render("{snippet:loop}", &ctx).text, "xxxx{snippet:loop}");
    }

    #[test]
    fn scripts_only_run_when_allowed() {
        let values = HashMap::new();
        assert_eq!(r("{shell:echo hi}").text, "{shell:echo hi}");
        let runner = |cmd: &str| Ok(format!("ran {cmd}\n"));
        let ctx = with(&values, |c| c.run_script = Some(&runner));
        assert_eq!(render("{shell:echo hi}", &ctx).text, "ran echo hi");
    }

    #[test]
    fn random_is_deterministic_per_seed() {
        let a = r("{random:x,y,z}").text;
        assert!(["x", "y", "z"].contains(&a.as_str()));
        assert_eq!(a, r("{random:x,y,z}").text);
    }

    #[test]
    fn html_mode_escapes_field_values_only() {
        let clip = vec!["<b>&".to_string()];
        let values = HashMap::new();
        let ctx = with(&values, |c| {
            c.clipboard = &clip;
            c.html = true;
        });
        assert_eq!(render("<i>{clipboard}</i>", &ctx).text, "<i>&lt;b&gt;&amp;</i>");
    }

    #[test]
    fn adapt_case() {
        let values = HashMap::new();
        let up = with(&values, |c| {
            c.case_mode = CaseMode::Adapt;
            c.typed = "THX";
        });
        assert_eq!(render("thanks{key:tab}a", &up).text, "THANKSA");
        let cap = with(&values, |c| {
            c.case_mode = CaseMode::Adapt;
            c.typed = "Thx";
        });
        assert_eq!(render("{cursor}hello", &cap).text, "Hello");
    }
}
