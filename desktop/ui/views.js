// Insights, Trash and Settings views for the main window.
"use strict";

const CHARS_PER_MINUTE = 200;
const compact = (n) => new Intl.NumberFormat([], { notation: "compact" }).format(n);

function timeSaved(chars) {
  const minutes = chars / CHARS_PER_MINUTE;
  if (minutes < 1) return "< 1 min";
  if (minutes < 60) return `${Math.round(minutes)} min`;
  return `${(minutes / 60).toFixed(1)} h`;
}

const section = (title, ...rows) => h("div", {}, h("div", { class: "card-title" }, title), h("div", { class: "card" }, ...rows));

// ---------- Insights ----------

function renderInsights() {
  const used = state.lib.snippets.map((s) => [s, usesOf(s.id)]).filter(([, n]) => n > 0).sort((a, b) => b[1] - a[1]);
  const never = state.lib.snippets.filter((s) => !usesOf(s.id));
  const top = used.slice(0, 8);
  const max = top[0]?.[1] ?? 1;
  const dupes = state.snap.duplicates.map((ids) => ids.map(snippetById).filter(Boolean)).filter((g) => g.length > 1);
  fill($("#view-insights"), h("div", { class: "page" },
    h("h1", {}, "Insights"),
    h("p", { class: "lede" }, "Counted on this computer only. Time saved assumes you type 200 characters a minute."),
    h("div", { class: "card stats" },
      h("div", { class: "stat" }, h("div", { class: "value" }, timeSaved(state.stats.charsSaved)), h("div", { class: "label" }, "Time saved")),
      h("div", { class: "stat" }, h("div", { class: "value" }, compact(state.stats.totalExpansions)), h("div", { class: "label" }, "Expansions")),
      h("div", { class: "stat" }, h("div", { class: "value" }, compact(state.stats.charsSaved)), h("div", { class: "label" }, "Keystrokes saved"))),
    section("Most used",
      top.length ? top.map(([s, n]) => h("div", { class: "bar-row" },
        h("div", { class: "bar-label" }, keycap(fullPrefix(s) + (s.abbreviations[0] ?? ""), true), h("span", { class: "row-title" }, snippetTitle(s))),
        h("div", { class: "bar" }, h("div", { style: `width:${Math.max(4, (n / max) * 100)}%` })),
        h("div", { class: "n" }, `${n} ${n === 1 ? "time" : "times"}`)))
        : h("div", { class: "empty" }, "Snippets appear here once you use them.")),
    never.length ? section(`Never used (${never.length})`,
      h("div", { class: "card-row" }, h("div", { class: "apps grow" }, never.slice(0, 30).map((s) =>
        h("button", { class: "app-chip", onclick: () => { state.view = "snippets"; state.group = null; select(s.id); renderView(); } }, s.label || s.abbreviations[0])))),
      h("div", { class: "note" }, "To review them, sort the snippet list by Never Used.")) : null,
    dupes.length ? section("Same text in more than one snippet",
      dupes.map((g) => h("div", { class: "card-row" }, h("div", { class: "apps grow" }, g.map((s) =>
        h("button", { class: "app-chip", onclick: () => { state.view = "snippets"; state.group = null; select(s.id); renderView(); } }, snippetTitle(s))))))) : null,
  ));
}

// ---------- Trash ----------

function renderTrash() {
  const items = [...state.lib.trash].sort((a, b) => b.deletedAt - a.deletedAt);
  fill($("#view-trash"), h("div", { class: "page" },
    h("div", { class: "page-head" }, h("h1", {}, "Trash"),
      items.length ? h("button", { class: "btn danger", onclick: async () => {
        await flush();
        try { await invoke("empty_trash"); await load(); toast("Trash emptied"); } catch (e) { toast(`${e}`, true); }
      } }, "Empty Trash") : null),
    h("p", { class: "lede" }, "Deleted snippets stay here until you empty the Trash."),
    items.length
      ? h("div", { class: "card" }, items.map((t) => h("div", { class: "card-row" },
          h("div", { class: "grow" }, h("div", { class: "row-title" }, snippetTitle(t.snippet)),
            h("div", { class: "sub" }, t.snippet.abbreviations.join(", ")),
            h("div", { class: "sub" }, `Deleted ${friendlyDate(new Date(t.deletedAt * 1000).toISOString())}`)),
          h("button", { class: "btn small", onclick: async () => {
            await flush();
            try { await invoke("restore_snippet", { id: t.snippet.id }); await load(); toast("Restored"); } catch (e) { toast(`${e}`, true); }
          } }, "Restore"))))
      : h("div", { class: "card" }, h("div", { class: "empty" }, "The Trash is empty.")),
  ));
}

// ---------- Settings ----------

const SETTINGS_TABS = [
  ["general", "General", "settings"],
  ["shortcuts", "Shortcuts", "keyboard"],
  ["typing", "Typing", "type"],
  ["apps", "Apps", "apps"],
  ["data", "Data", "data"],
  ["advanced", "Advanced", "wrench"],
];

// Classic macOS Settings layout: "Label:" right-aligned on the left, controls on the right.
const pref = (label, ...controls) =>
  h("div", { class: "pref-row" }, h("div", { class: "pref-label" }, label ? `${label}:` : ""), h("div", { class: "pref-control" }, ...controls));
const prefGroup = (...rows) => h("div", { class: "pref-group" }, ...rows);
const prefNote = (text) => h("div", { class: "pref-note" }, text);
const check = (checked, text, onchange) =>
  h("label", { class: "pref-check" }, h("input", { type: "checkbox", checked, onchange }), h("span", {}, text));

function renderSettings() {
  const tab = SETTINGS_TABS.some(([id]) => id === state.settingsTab) ? state.settingsTab : "general";
  const tabs = h("div", { class: "pref-tabs", role: "tablist" },
    SETTINGS_TABS.map(([id, label, glyph]) => h("button", {
      class: `pref-tab${id === tab ? " active" : ""}`, role: "tab", "aria-selected": id === tab,
      onclick: () => { state.settingsTab = id; renderSettings(); },
    }, icon(glyph), h("span", {}, label))));
  fill($("#view-settings"), h("div", { class: "prefs" }, tabs, h("div", { class: "pref-body" }, ...settingsTab(tab))));
}

function settingsTab(tab) {
  const st = state.lib.settings;
  const mac = state.snap.platform === "macos";
  const linux = state.snap.platform === "linux";
  const save = () => changed({ list: false, sidebar: true });
  const p = state.snap.permissions;

  if (tab === "general") return [
    prefGroup(
      pref("Expansion", check(st.enabled, "Expand abbreviations as I type", (e) => { st.enabled = e.target.checked; save(); })),
      pref("Startup", check(state.snap.autostart, "Launch at login", async (e) => {
        try { await invoke("set_autostart", { enabled: e.target.checked }); state.snap.autostart = e.target.checked; }
        catch (err) { e.target.checked = !e.target.checked; toast(`Couldn't change login item: ${err}`, true); }
      })),
      pref("Sounds", check(st.sound, "Play a click after each expansion", (e) => { st.sound = e.target.checked; save(); }))),
  ];

  if (tab === "shortcuts") return [
    prefGroup(
      pref("Search snippets", shortcutInput(st.hotkeys.search, (k) => { st.hotkeys.search = k; save(); }),
        prefNote("Letters you typed just before become the search.")),
      pref("Snippet from selection", shortcutInput(st.hotkeys.fromSelection, (k) => { st.hotkeys.fromSelection = k; save(); }),
        prefNote("Saves the text selected in any app as a new snippet.")),
      pref("Expansion on/off", shortcutInput(st.hotkeys.toggle, (k) => { st.hotkeys.toggle = k; save(); }))),
  ];

  if (tab === "typing") {
    const prefixError = h("div", { class: "field-error", hidden: true });
    return [
      prefGroup(
        pref("Global prefix", h("input", { class: "text-input mono pref-short", value: st.prefix, placeholder: "none", spellcheck: false, oninput: (e) => {
          const bad = /\s/.test(e.target.value);
          e.target.classList.toggle("invalid", bad);
          prefixError.hidden = !bad;
          prefixError.textContent = "The prefix can't contain spaces.";
          if (!bad) { st.prefix = e.target.value; changed(); }
        } }), prefixError, prefNote("Typed before every abbreviation, as in ;sig. Groups can add their own.")),
        pref("Matching",
          check(st.wordBoundary, "Only at the start of a word", (e) => { st.wordBoundary = e.target.checked; save(); }),
          check(st.shiftSpaceSuppresses, "Shift-Space types a space without expanding", (e) => { st.shiftSpaceSuppresses = e.target.checked; save(); })),
        pref("Delimiters", h("input", { class: "text-input mono", value: st.delimiters.replace(/\n/g, "⏎").replace(/\t/g, "⇥"),
          oninput: (e) => { st.delimiters = e.target.value.replace(/⏎/g, "\n").replace(/⇥/g, "\t"); save(); } }),
          prefNote("End abbreviations set to After Delimiter. ⏎ is Return and ⇥ is Tab."))),
      prefGroup(
        pref("Autocorrect",
          check(st.autocorrect.capitalizeSentences, "Capitalize sentences (“done. next” → “done. Next”)", (e) => { st.autocorrect.capitalizeSentences = e.target.checked; save(); }),
          check(st.autocorrect.fixDoubleCaps, "Fix DOuble CApitals (“THis” → “This”)", (e) => { st.autocorrect.fixDoubleCaps = e.target.checked; save(); })),
        pref("Not sentence ends", chipsInput([...st.autocorrect.sentenceExceptions], { placeholder: "Add a word", onChange: (v) => { st.autocorrect.sentenceExceptions = v; save(); } }),
          prefNote("Words that end with a period but don’t end a sentence, such as e.g."))),
    ];
  }

  if (tab === "apps") {
    const appNamePlaceholder = mac ? "App name, such as 1Password" : "Program name, such as KeePassXC";
    return [
      prefGroup(
        pref("Expand in", segmented([["allExcept", "All Apps Except"], ["only", "Only These Apps"]], st.appMode, (v) => { st.appMode = v; save(); renderSettings(); }),
          st.appMode === "allExcept"
            ? chipsInput([...st.disabledApps], { placeholder: appNamePlaceholder, onChange: (v) => { st.disabledApps = v; save(); } })
            : chipsInput([...st.enabledApps], { placeholder: appNamePlaceholder, onChange: (v) => { st.enabledApps = v; save(); } }),
          prefNote(mac ? "Expansion also pauses in password fields." : "Enter the program name without .exe.")),
        pref("Skip windows titled", chipsInput([...st.excludedTitles], { placeholder: "Such as Password", onChange: (v) => { st.excludedTitles = v; save(); } }),
          prefNote(mac ? "macOS asks for Screen Recording access to read window titles." : "Skips windows whose title contains one of these.")),
        linux ? pref("", prefNote("Wayland doesn’t report the focused app, so these rules work on macOS and Windows only.")) : null),
      prefGroup(
        pref("Compatibility", h("div", { class: "compat-list" }, ...compatRows(st, save)),
          h("div", {}, h("button", { class: "btn small", onclick: () => {
            st.compat.push({ app: "", alwaysPaste: false, keyDelayMs: 0, pasteDelayMs: 0, leftDelete: false, pasteMatchStyle: false });
            save(); renderSettings();
          } }, "Add App…")),
          prefNote("If an app drops letters or pastes twice, add it here and try a key delay, Always Paste, or Select and Delete."))),
    ];
  }

  if (tab === "data") return [
    prefGroup(
      pref("Backups",
        check(st.backup.enabled, "Back up automatically", (e) => { st.backup.enabled = e.target.checked; save(); }),
        h("div", { class: "inline" }, "Every ", h("input", { type: "number", min: 1, class: "text-input pref-num", value: st.backup.intervalHours,
          oninput: (e) => { st.backup.intervalHours = Math.max(1, +e.target.value || 24); save(); } }), " hours, keep ",
          h("input", { type: "number", min: 1, class: "text-input pref-num", value: st.backup.keep,
            oninput: (e) => { st.backup.keep = Math.max(1, +e.target.value || 30); save(); } }), " backups"),
        h("div", { class: "row-actions" },
          h("button", { class: "btn small", onclick: async () => { try { await invoke("backup_now"); await load(); toast("Backup saved"); } catch (e) { toast(`${e}`, true); } } }, "Back Up Now"),
          state.snap.backups.length ? h("select", { onchange: async (e) => {
            const path = e.target.value;
            if (!path) return;
            e.target.value = "";
            await flush();
            try { await invoke("restore_backup", { path }); await load(); toast("Restored. Your previous snippets were backed up first."); } catch (err) { toast(`${err}`, true); }
          } }, h("option", { value: "" }, "Restore Backup…"), state.snap.backups.slice(0, 30).map((b) => h("option", { value: b.path }, b.name))) : null))),
    prefGroup(
      pref("Sync folder", h("div", { class: "row-actions" },
        h("span", { class: "path" }, st.syncFolder || "Off"),
        h("button", { class: "btn small", onclick: async () => {
          const folder = await invoke("choose_folder");
          if (folder) { st.syncFolder = folder; await saveNow(); renderSettings(); toast("Sync is on"); }
        } }, st.syncFolder ? "Change…" : "Choose Folder…"),
        st.syncFolder ? h("button", { class: "btn small", onclick: async () => { try { await invoke("sync_now"); await load(); toast("Synced"); } catch (e) { toast(`${e}`, true); } } }, "Sync Now") : null,
        st.syncFolder ? h("button", { class: "btn small danger", onclick: () => { st.syncFolder = null; save(); renderSettings(); } }, "Turn Off") : null),
        prefNote("Choose the same folder in Dropbox, OneDrive, iCloud Drive, Google Drive or a network share on each computer."))),
    prefGroup(
      pref("Import", h("div", { class: "row-actions" },
        h("button", { class: "btn small", onclick: importAny }, "Import…"),
        h("button", { class: "btn small", onclick: importEncrypted }, "Import Encrypted…")),
        prefNote("SnipDesk (.json), CSV from aText or TextExpander, macOS Text Replacements (.plist) and espanso (.yml).")),
      pref("Export", h("div", { class: "row-actions" },
        ["json", "csv", "plist"].map((f) => h("button", { class: "btn small", onclick: () => exportAs(f) }, { json: "SnipDesk", csv: "CSV", plist: "Text Replacements" }[f])),
        h("button", { class: "btn small", onclick: () => exportAs("encrypted") }, "Encrypted…"))),
      pref("Stored in", h("div", { class: "row-actions" }, h("span", { class: "path", title: state.snap.dataDir }, state.snap.dataDir),
        h("button", { class: "btn small", onclick: () => invoke("reveal", { path: state.snap.dataDir }) }, IS_MAC ? "Show in Finder" : "Show")))),
  ];

  const status = (ok) => h("span", { class: `perm ${ok ? "ok" : "no"}` }, ok ? "Allowed" : "Not allowed");
  return [
    prefGroup(
      pref("Password", h("div", { class: "row-actions" },
        h("span", {}, state.snap.hasPassword ? "On" : "Off"),
        h("button", { class: "btn small", onclick: async () => {
          const pw = await askPassword(state.snap.hasPassword ? "New Password" : "Set Password", true);
          if (!pw) return;
          await flush();
          try { await invoke("set_password", { password: pw }); await load(); toast("Password set"); } catch (e) { toast(`${e}`, true); }
        } }, state.snap.hasPassword ? "Change Password…" : "Set Password…"),
        state.snap.hasPassword ? h("button", { class: "btn small danger", onclick: async () => {
          await flush();
          try { await invoke("set_password", { password: null }); await load(); toast("Password removed"); } catch (e) { toast(`${e}`, true); }
        } }, "Remove") : null),
        prefNote("Encrypts your snippets on disk. You enter the password when SnipDesk starts. A forgotten password can’t be recovered.")),
      pref("Scripts", check(st.allowScripts, "Allow {shell:…} fields", (e) => { st.allowScripts = e.target.checked; save(); }),
        prefNote("Runs the commands in your snippets. Turn this on only if you wrote those snippets yourself."))),
    prefGroup(
      pref("Watch typing", status(p.listen || p.listening), p.listenName ? prefNote(p.listenName) : null),
      pref("Type for you", status(p.inject), p.injectName ? prefNote(p.injectName) : null),
      p.hint ? pref("", prefNote(p.hint)) : null,
      pref("Keyboard monitor", h("div", {}, h("button", { class: "btn small", onclick: async () => {
        try { await invoke("restart_listener"); toast("Keyboard monitor restarted"); } catch (e) { toast(`${e}`, true); }
      } }, "Restart")), prefNote("Try this if expansion stops after sleep or a system update."))),
  ];
}

function compatRows(st, save) {
  return st.compat.map((c, i) => h("div", { class: "card-row compat" },
    h("input", { class: "text-input", value: c.app, placeholder: "App name", style: "max-width:160px", "aria-label": "App name", oninput: (e) => { c.app = e.target.value; save(); } }),
    h("label", { class: "inline" }, h("input", { type: "checkbox", checked: c.alwaysPaste, onchange: (e) => { c.alwaysPaste = e.target.checked; save(); } }), "Always Paste"),
    h("label", { class: "inline" }, h("input", { type: "checkbox", checked: c.leftDelete, onchange: (e) => { c.leftDelete = e.target.checked; save(); } }), "Select and Delete"),
    h("label", { class: "inline" }, h("input", { type: "checkbox", checked: c.pasteMatchStyle, onchange: (e) => { c.pasteMatchStyle = e.target.checked; save(); } }), "Match Style"),
    h("label", { class: "inline" }, "Key delay", h("input", { type: "number", min: 0, class: "text-input", style: "width:64px", value: c.keyDelayMs, oninput: (e) => { c.keyDelayMs = Math.max(0, +e.target.value || 0); save(); } }), "ms"),
    h("button", { class: "icon-btn", title: "Remove", "aria-label": `Remove ${c.app || "app"}`, onclick: () => { st.compat.splice(i, 1); save(); renderSettings(); } }, icon("close"))));
}

async function importAny() {
  await flush();
  try {
    const result = await invoke("import_file");
    if (result.kind === "cancelled") return;
    if (result.kind === "imported") {
      await load();
      return toast(`Imported ${result.count} snippet${result.count === 1 ? "" : "s"}`);
    }
    const mapping = await csvMappingDialog(result.rows);
    if (!mapping) return;
    const count = await invoke("import_csv", { path: result.path, mapping });
    await load();
    toast(`Imported ${count} snippet${count === 1 ? "" : "s"}`);
  } catch (e) {
    toast(`Import failed: ${e}`, true);
  }
}

async function importEncrypted() {
  const password = await askPassword("Password of the export");
  if (!password) return;
  await flush();
  try {
    const count = await invoke("import_encrypted", { password });
    if (count == null) return;
    await load();
    toast(`Imported ${count} snippets`);
  } catch (e) {
    toast(`Import failed: ${e}`, true);
  }
}

async function exportAs(format) {
  await flush();
  let password = null;
  if (format === "encrypted") {
    password = await askPassword("Password for the export", true);
    if (!password) return;
  }
  try {
    if (await invoke("export_file", { format, password })) toast("Exported");
  } catch (e) {
    toast(`Export failed: ${e}`, true);
  }
}

/** Lets the user say which CSV column is what. Resolves with a CsvMapping or null. */
function csvMappingDialog(rows) {
  const columns = Math.max(...rows.map((r) => r.length));
  const guessHeader = rows[0]?.some((c) => /abbr|shortcut|content|text|snippet|label|name/i.test(c)) ?? false;
  const find = (re, fallback) => {
    const i = guessHeader ? rows[0].findIndex((c) => re.test(c)) : -1;
    return i >= 0 ? i : fallback;
  };
  const mapping = {
    hasHeader: guessHeader,
    abbreviation: find(/abbr|shortcut|trigger/i, 0),
    content: find(/content|text|snippet|phrase|expansion/i, Math.min(1, columns - 1)),
    label: (() => { const i = find(/label|name|title/i, -1); return i >= 0 ? i : (columns > 2 ? 2 : null); })(),
    group: (() => { const i = find(/group|folder|category/i, -1); return i >= 0 ? i : null; })(),
  };
  const colSelect = (key, optional) => h("select", { onchange: (e) => (mapping[key] = e.target.value === "" ? null : +e.target.value) },
    optional ? h("option", { value: "", selected: mapping[key] == null }, "None") : null,
    Array.from({ length: columns }, (_, i) => h("option", { value: i, selected: mapping[key] === i }, `Column ${i + 1}: ${(rows[0]?.[i] ?? "").slice(0, 24)}`)));
  return modal("Choose CSV Columns", (close) => h("div", { class: "modal-body" },
    h("div", { class: "csv-preview" }, h("table", {}, rows.map((r) => h("tr", {}, r.map((c) => h("td", {}, c.slice(0, 40))))))),
    h("label", { class: "inline" }, h("input", { type: "checkbox", checked: mapping.hasHeader, onchange: (e) => (mapping.hasHeader = e.target.checked) }), "First row is a header"),
    h("label", { class: "try-field" }, h("span", {}, "Abbreviation"), colSelect("abbreviation", false)),
    h("label", { class: "try-field" }, h("span", {}, "Content"), colSelect("content", false)),
    h("label", { class: "try-field" }, h("span", {}, "Label"), colSelect("label", true)),
    h("label", { class: "try-field" }, h("span", {}, "Group"), colSelect("group", true)),
    h("div", { class: "modal-actions" }, h("button", { class: "btn", onclick: () => close(null) }, "Cancel"),
      h("button", { class: "btn primary", onclick: () => close(mapping) }, "Import"))));
}
