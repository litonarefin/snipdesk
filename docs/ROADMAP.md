# SnipDesk roadmap — aText parity (v0.2)

Source: clean-room feature-gap analysis of aText 3.21 (features and behaviour only, no code/strings/assets).
Licensing/activation/store features are out of scope.

## Phase 1 — core engine (`core/`, unit-tested)
- [x] Model v2: multiple abbreviations, group prefix, keep/discard delimiter, custom delimiters, tags, notes,
      hotkeys, modified timestamps, rich-text content type, per-app/group scope, trash, compat overrides
      (old `abbreviation` files still load)
- [x] Template engine v2: parser with filters (`{clipboard|upper|trim}`), actions (`{key:tab}`, `{delay:300}`),
      nested `{snippet:abbr}`, fill-in fields (`input`, `choice`, `multi`, `number`, `dateinput`),
      `{calc:a*b}`, `{random:a,b}`, `{shell:cmd}` (opt-in), `{clipboard:2}` history
- [x] Dates: business days, months/years/minutes offsets, start/end anchors, ordinal `o`, rounding, UTC
- [x] Matcher: Shift+Space guard, group prefixes, autocorrect (sentence capitals, DOuble CAps)
- [x] Store: trash/restore, duplicates, backups with retention, folder-sync merge, encrypted library/export,
      CSV + macOS Text Replacements import/export

## Phase 2 — platform layer (`keyhook/`)
- [x] Shift state on key events; named keys; copy and paste-match-style shortcuts
- [x] Action playback (text/keys/delays), HTML and image paste, Left+Delete backspace mode, per-app delays
- [x] Frontmost window title; listener restart

## Phase 3 — app (`desktop/`)
- [x] Search palette hotkey (also "search by last typed letters"), per-snippet/group hotkeys, toggle hotkey
- [x] Fill-in form window; floating snippet menus
- [x] Snippet from selection / clipboard; clipboard history
- [x] Scheduled backups, trash UI, duplicates, sorting, tags/notes
- [x] Folder sync, password lock screen, encrypted export
- [x] Rich-text editor and picture snippets
- [x] `snipdesk://` deep links + CLI via single instance
- [x] Per-app scope + compatibility settings UI

## Edge over other expanders (beyond parity)
- [x] One-click migration: import espanso YAML, aText/TextExpander CSV, macOS Text Replacements
- [x] Free folder sync across macOS/Windows/Linux (competitors charge a subscription or are single-OS)
- [x] Live preview of every field, including fill-in forms and nested snippets
- [x] Insights: time saved per snippet; unused-snippet cleanup
- [x] Fully offline, open file format, encrypted library option

## Not yet verified on real systems
- End-to-end typing in other apps (palette, forms, hotkeys, floating menu) — needs a manual pass on each OS
- Windows and Linux builds — type-checked from macOS; first real builds come from CI
- File attachments: built (snippets reference files by path, so synced snippets need the same paths on each machine); pasting into real apps not yet tested on Windows/Linux
