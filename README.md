<p align="center">
  <a href="https://github.com/litonarefin/snipdesk"><img src="desktop/brand/icon.svg" width="120" height="120" alt="SnipDesk logo"></a>
</p>

<h1 align="center">SnipDesk</h1>

<p align="center">
  <a href="https://github.com/litonarefin/snipdesk/releases"><img src="https://img.shields.io/github/v/release/litonarefin/snipdesk?include_prereleases&style=flat&colorA=111111&colorB=1d4ed8&label=release" alt="Latest release"></a>
  <a href="#install"><img src="https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-1d4ed8?style=flat&colorA=111111" alt="macOS, Windows and Linux"></a>
  <a href="https://github.com/litonarefin/snipdesk/stargazers"><img src="https://img.shields.io/github/stars/litonarefin/snipdesk?style=flat&colorA=111111&colorB=1d4ed8" alt="GitHub stars"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT-1d4ed8?style=flat&colorA=111111" alt="MIT license"></a>
  <br>
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/built%20with-Rust-1d4ed8?style=flat&colorA=111111&logo=rust" alt="Built with Rust"></a>
  <a href="https://v2.tauri.app"><img src="https://img.shields.io/badge/Tauri-v2-1d4ed8?style=flat&colorA=111111&logo=tauri" alt="Tauri v2"></a>
  <img src="https://img.shields.io/badge/download-2.3%20MB-1d4ed8?style=flat&colorA=111111" alt="2.3 MB download">
</p>

<p align="center">Type a few letters, get the whole text. A fast, private text expander for macOS, Windows and Linux.</p>

<p align="center">
  <a href="#install"><b>Install</b></a> ·
  <a href="#features"><b>Features</b></a> ·
  <a href="#field-syntax"><b>Field syntax</b></a> ·
  <a href="#build-from-source"><b>Build from source</b></a>
</p>

https://github.com/user-attachments/assets/f1c58547-ab03-4bb4-8c03-70003ff79fe0

## Install

Download the installer for your system from [Releases](https://github.com/litonarefin/snipdesk/releases): `.dmg` for macOS (Apple silicon and Intel), `.msi` or `.exe` for Windows, and `.deb`, `.rpm` or `.AppImage` for Linux.

Open SnipDesk, allow the permissions it asks for ([details](#permissions)), and type `thx` in any app.

> [!TIP]
> **Coming from aText, TextExpander or espanso?** Open **Settings → Data → Import** and choose your export. CSV from aText and TextExpander, espanso YAML and macOS Text Replacements all come across with their groups.

## Why SnipDesk

**Small and quick.** The macOS download is 2.3 MB. The app idles at about 16 MB of memory with no windows open, and it checks each keystroke in about a microsecond with a typical library.

**Private by default.** Snippets live in one JSON file on your computer. Nothing is sent anywhere. You can encrypt the library with a password (Argon2id and ChaCha20-Poly1305).

**One library everywhere.** The same app runs on macOS, Windows and Linux, X11 and Wayland included. Point each computer at the same Dropbox, OneDrive, iCloud Drive, Google Drive or network folder and the library stays in sync, at no cost.

**More than plain text.** Snippets can hold rich text, pictures and file attachments, and use dates, fill-in forms, calculations, the clipboard, key presses and other snippets.

## Features

**Expanding**
- Abbreviations with an optional global prefix (such as `;sig`) and per-group prefixes, several abbreviations per snippet
- Expands instantly, after Space, or after any delimiter you choose, and keeps or drops the delimiter
- Letter case: ignore, exact, or adapt (`thx` gives thanks, `Thx` gives Thanks, `THX` gives THANKS)
- Shift-Space types a space without expanding
- Autocorrect: capitalizes new sentences and fixes DOuble CApitals

**Snippet content**
- Plain text, rich text (pasted as HTML with a plain-text fallback), pictures, and file attachments pasted as files
- Dates and times with offsets, business days, start and end of week, month or year, and rounding
- Fill-in fields (text, choice, multiple choice, number, date) shown in a form before inserting
- Calculations over fill-in values, random picks, the clipboard and the last ten clipboard items
- Nested snippets, key presses (Tab, Return, arrows) and pauses
- Filters: `upper`, `lower`, `title`, `capitalize`, `trim`, `replace`, `sub` and `extract` (regex), `default`
- Shell commands, only when you allow scripts in Settings

**Finding and inserting**
- Search palette (⌘⇧Space / Ctrl+Shift+Space); the letters you just typed become the search
- A shortcut per snippet or group, and a floating menu that inserts without taking focus
- New snippet from the selected text in any app, or from the clipboard

**Organizing**
- Groups with colours, an on/off switch, a prefix, a shortcut and their own app rules
- Tags, private notes, sorting, a Trash and a duplicate finder
- Insights: expansions, time saved, and the most and never used snippets

**Where it works**
- All apps except a list, or only a list; skip windows by title
- Per-app workarounds for apps that drop keystrokes: key delay, always paste, select and delete, paste and match style
- Pauses in macOS password fields

**Your data**
- Automatic backups with a retention limit, and restore from any backup
- Import SnipDesk JSON, CSV (aText and TextExpander), macOS Text Replacements and espanso; export JSON, CSV, Text Replacements or an encrypted file
- `snipdesk://` links (`open`, `search`, `toggle`, `enable`, `disable`) and command-line flags (`--expand sig`, `--toggle`, `--search`, `--import file.json`)

## Field syntax

| Field | Result |
|---|---|
| `{date}` · `{date:MMMM do, yyyy}` | `2026-03-05` · `March 5th, 2026` |
| `{date+7d}` `{date-1w}` `{date+5bd}` `{date+1M}` `{date-1y}` | offsets in days, weeks, business days, months, years |
| `{date@monthend}` `{date@weekstart}` `{time~15m}` | anchors and rounding |
| `{time}` · `{time:h:mm a}` · `{utc}` | `09:30` · `9:30 AM` · UTC timestamp |
| `{clipboard}` · `{clipboard:1}` | current clipboard · the one before |
| `{input:Name=default}` `{choice:Size=S,M,L}` `{multi:Extras=a,b}` `{number:Qty=1}` `{dateinput:Due}` | fill-in fields |
| `{calc:Qty * 4.5}` | arithmetic over fill-in values |
| `{snippet:sig}` · `{key:tab}` · `{key:enter*2}` · `{delay:300}` | nested snippet, key presses, pause |
| `{random:Hi,Hello}` · `{shell:date}` | random pick, command output |
| `{clipboard\|trim\|upper}` | filters, chained with `\|` |
| `{cursor}` · `{{` | caret position after inserting · a literal `{` |

Date patterns use Unicode (LDML) letters: `yyyy yy M MM MMM MMMM d dd do E EEEE H HH h hh m mm s ss a`, with `'quoted text'` as literals.

## How it works

```text
core/      model, keystroke matcher, template engine, storage, sync, backups, encryption, import/export
keyhook/   keyboard listening and text injection
  macOS    CGEventTap and CGEventPost
  Windows  WH_KEYBOARD_LL / WH_MOUSE_LL and SendInput
  Linux    evdev and xkbcommon to listen, uinput to inject (X11 and Wayland)
desktop/   Tauri v2 app: tray, main window, search palette, fill-in form, floating menu; plain web UI in ui/
```

**It never reacts to its own typing.** SnipDesk tags the keystrokes it sends on macOS and Windows, and sends them from its own virtual keyboard on Linux.

**Typed or pasted.** Short single-line text is typed key by key. Longer text, rich text, pictures and files are pasted, and your previous clipboard text is put back.

**Windows open when needed.** The search palette, fill-in form and floating menu are built the first time you use them, and closing the main window frees it. That is why SnipDesk sits in the menu bar or tray using so little memory.

**Safe writes.** The library (`library.json`), usage stats and backups live in the system's app-data folder and are written atomically.

## Permissions

**macOS.** Allow SnipDesk under System Settings → Privacy & Security → *Input Monitoring* and *Accessibility*. Window-title rules also need *Screen Recording*.

**Windows.** Nothing to allow. To expand inside apps running as administrator, run SnipDesk as administrator too.

**Linux.** SnipDesk reads `/dev/input` and writes `/dev/uinput`. The `.deb` installs the udev rule; for AppImage or rpm add it yourself:

```sh
sudo usermod -aG input "$USER"
echo 'KERNEL=="uinput", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"' \
  | sudo tee /etc/udev/rules.d/60-snipdesk-uinput.rules
sudo udevadm control --reload && sudo udevadm trigger
```

Then log out and back in. The keyboard layout comes from `XKB_DEFAULT_LAYOUT` and `XKB_DEFAULT_VARIANT` (US by default). App and window-title rules don't apply on Linux.

## Build from source

Requirements: Rust (stable) and Node 18 or later. On Linux also `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxkbcommon-dev`.

```sh
cargo test --workspace          # core and app tests
cd desktop && npm install
npm run dev                     # run the app
npm run build                   # build installers for this system
npm run icon                    # regenerate icons from desktop/icon.svg
```

**Releases.** Push a tag (`git tag v0.2.0 && git push --tags`) and `.github/workflows/release.yml` builds every installer into a draft GitHub release. Add the Apple signing secrets listed in the workflow for notarized macOS builds; unsigned builds trigger Gatekeeper on macOS and SmartScreen on Windows.

**Brand files.** `desktop/brand/` holds `icon.svg` (full colour), `icon-mono.svg` (one colour, used for the menu bar) and `wordmark.svg`. After changing `icon.svg`, copy it to `desktop/icon.svg` and run `npm run icon`.

## Credits

The typing and pasting approach is adapted from [type-shortcut-expander](https://github.com/turhe123/type-shortcut-expander) (MIT). The Linux evdev/uinput design and case adapting follow ideas from [espanso](https://github.com/espanso/espanso) (GPL-3.0); no espanso code is used.

## License

Licensed under the [MIT License](LICENSE). © 2026 [Liton Arefin](https://github.com/litonarefin).
