// SnipDesk main window: state, saving, sidebar, snippet list and wiring.
// Editors live in editor.js; Insights/Trash/Settings in views.js.
"use strict";

const SAVE_DELAY_MS = 350;
const SORTS = [
  ["name", "Name"],
  ["abbr", "Abbreviation"],
  ["modified", "Date Edited"],
  ["most", "Most Used"],
  ["least", "Least Used"],
  ["never", "Never Used"],
];

const state = {
  lib: null,
  stats: { totalExpansions: 0, charsSaved: 0, snippets: {} },
  snap: {},
  view: "snippets", // snippets | insights | trash | settings | group
  group: null,
  selected: null,
  search: "",
  sort: "name",
};

// ---------- data ----------

async function load() {
  const snap = await invoke("get_snapshot");
  state.snap = snap;
  document.body.classList.add(`platform-${snap.platform}`);
  if (snap.locked) return renderLock();
  $(".app").hidden = false;
  $("#lock")?.remove();
  state.lib = snap.library;
  state.stats = snap.stats;
  if (state.selected && !snippetById(state.selected)) state.selected = null;
  if (state.group && !groupById(state.group)) state.group = null;
  renderAll();
}

let pendingSave = null;
let saving = false;
// A sync change that arrived while an edit was waiting to be saved; reloaded once the save is done.
let reloadSkipped = false;
async function saveNow() {
  clearTimeout(pendingSave);
  pendingSave = null;
  saving = true;
  let saved = false;
  try {
    const problems = await invoke("save_library", { library: state.lib });
    if (problems.length) toast(`Shortcut problem: ${problems.join("; ")}`, true);
    saved = true;
  } catch (err) {
    toast(`Not saved: ${err}`, true);
  }
  saving = false;
  // Pick up the newer library now; after a failed save, keep the edit and retry after the next save.
  if (saved && reloadSkipped && !pendingSave) { reloadSkipped = false; load(); }
  return saved;
}
function libraryChanged() {
  if (pendingSave || saving) reloadSkipped = true;
  else load();
}
function scheduleSave() {
  clearTimeout(pendingSave);
  pendingSave = setTimeout(saveNow, SAVE_DELAY_MS);
}
/** Saves any pending edit before running an action that changes the library on the Rust side. */
async function flush() {
  if (pendingSave) await saveNow();
}

function changed({ list = true, sidebar = false } = {}) {
  scheduleSave();
  if (list) renderList();
  if (sidebar) renderSidebar();
}

const snippetById = (id) => state.lib.snippets.find((s) => s.id === id);
const groupById = (id) => state.lib.groups.find((g) => g.id === id);
const usesOf = (id) => state.stats.snippets[id]?.count ?? 0;
const prefix = () => state.lib.settings.prefix;
const fullPrefix = (s) => prefix() + (groupById(s.groupId)?.prefix ?? "");

function abbreviationError(value, selfId, groupId) {
  const v = value.trim();
  if (!v) return "Abbreviation can't be empty.";
  if (/\s/.test(v)) return "Abbreviation can't contain spaces.";
  const key = (gid, a) => ((groupById(gid)?.prefix ?? "") + a).toLowerCase();
  const target = key(groupId, v);
  const taken = state.lib.snippets.some((s) => s.id !== selfId && s.abbreviations.some((a) => key(s.groupId, a) === target));
  return taken ? `“${v}” is already used.` : null;
}

function uniqueAbbreviation(base, groupId) {
  let candidate = base;
  for (let n = 2; abbreviationError(candidate, null, groupId); n++) candidate = `${base}${n}`;
  return candidate;
}

function newSnippet(template = {}) {
  const groupId = template.groupId ?? state.group ?? state.lib.groups[0].id;
  return {
    id: crypto.randomUUID(),
    groupId,
    label: "New Snippet",
    abbreviations: [uniqueAbbreviation("new", groupId)],
    body: "",
    contentType: "text",
    trigger: "space",
    keepDelimiter: true,
    caseMode: "insensitive",
    tags: [],
    note: "",
    hotkey: null,
    modified: 0,
    ...template,
  };
}

function addSnippet(template = {}) {
  const snippet = newSnippet(template);
  state.lib.snippets.unshift(snippet);
  state.search = "";
  $("#search").value = "";
  state.view = "snippets";
  select(snippet.id);
  changed({ sidebar: true });
  requestAnimationFrame(() => $(".editor .chips-input input")?.focus());
}

async function trashSnippet(id) {
  await flush();
  const visible = visibleSnippets();
  const index = visible.findIndex((s) => s.id === id);
  try {
    await invoke("trash_snippet", { id });
    state.selected = visible[index + 1]?.id ?? visible[index - 1]?.id ?? null;
    await load();
    toast("Moved to Trash");
  } catch (err) {
    toast(`${err}`, true);
  }
}

function addGroup() {
  const color = GROUP_COLORS[state.lib.groups.length % GROUP_COLORS.length];
  const group = { id: crypto.randomUUID(), name: "New Group", isEnabled: true, symbol: color, prefix: "", hotkey: null, scope: null, modified: 0 };
  state.lib.groups.push(group);
  state.group = group.id;
  state.view = "group";
  changed({ sidebar: true });
  renderAll();
}

function deleteGroup(id) {
  if (state.lib.groups.length <= 1) return toast("Keep at least one group", true);
  const fallback = state.lib.groups.find((g) => g.id !== id).id;
  state.lib.groups = state.lib.groups.filter((g) => g.id !== id);
  for (const s of state.lib.snippets) if (s.groupId === id) s.groupId = fallback;
  state.group = null;
  state.view = "snippets";
  changed({ sidebar: true });
  renderAll();
}

// ---------- rendering ----------

function renderAll() {
  renderSidebar();
  renderBanner();
  renderView();
}

function renderSidebar() {
  const { groups, snippets } = state.lib;
  $("#count-all").textContent = snippets.length;
  $("#count-trash").textContent = state.lib.trash.length || "";
  for (const btn of document.querySelectorAll(".nav-item")) {
    const v = btn.dataset.view;
    btn.classList.toggle("active", v === state.view && (v !== "snippets" || state.group === null));
  }
  fill($("#groups"), 
    ...groups.map((g) => {
      const count = snippets.filter((s) => s.groupId === g.id).length;
      const active = (state.view === "snippets" || state.view === "group") && state.group === g.id;
      return h("div", { class: `group${active ? " active" : ""}${g.isEnabled ? "" : " off"}`, tabindex: 0, role: "button",
          onclick: () => showGroup(g.id), onkeydown: (e) => e.key === "Enter" && showGroup(g.id) },
        folderIcon(g),
        h("span", { class: "group-label" }, g.name, g.prefix ? h("span", { class: "group-prefix" }, g.prefix) : null),
        h("span", { class: "group-trail" },
          h("span", { class: "count" }, count),
          h("button", { class: "icon-btn group-edit", title: "Group Settings", "aria-label": `${g.name} settings`, onclick: (e) => { e.stopPropagation(); editGroup(g.id); } }, icon("more"))));
    }),
  );
}

const PERMISSION_POLL_MS = 2000;
let permissionPoll = null;

/** What still blocks expansion: missing permissions (by their System Settings names), in the order to grant them. */
function accessState() {
  const p = state.snap.permissions;
  if (p.listening) return { ready: true, missing: [] };
  const missing = [];
  // Device Control / Accessibility applies at once; Input Monitoring needs a relaunch, so it goes last.
  if (!p.inject) missing.push({ which: "inject", name: p.injectName, why: "Lets SnipDesk type and paste the expansion." });
  if (!p.listen) missing.push({ which: "listen", name: p.listenName, why: "Lets SnipDesk see the abbreviations you type. Takes effect after a relaunch." });
  return { ready: false, missing };
}

/** One step at a time: the first missing permission with a single action, or a relaunch to finish. */
function renderBanner() {
  const banner = $("#banner");
  const p = state.snap.permissions;
  const { ready, missing } = accessState();
  banner.hidden = ready && !state.snap.unreadableLibrary;
  watchPermissions(!ready);
  if (state.snap.unreadableLibrary) return renderUnreadableNotice(banner);
  if (ready) return;
  const relaunch = h("button", { class: "btn small", onclick: () => invoke("relaunch") }, "Relaunch");
  if (state.snap.platform !== "macos") {
    return fill(banner, icon("warning"), h("div", { class: "grow banner-title" }, state.snap.listenerError || p.hint || "SnipDesk can't read the keyboard yet."), relaunch);
  }
  if (!missing.length) {
    return fill(banner, icon("warning"), h("div", { class: "grow banner-title" }, "Access is allowed. Relaunch SnipDesk to start expanding."),
      h("button", { class: "btn small primary", onclick: () => invoke("relaunch") }, "Relaunch"));
  }
  const step = missing[0];
  const resetLink = h("button", { class: "link-btn", onclick: async () => {
    try { await invoke("reset_permissions"); toast("Access reset. Switch SnipDesk on again."); invoke("open_permission_settings", { which: step.which }); }
    catch (e) { toast(`${e}`, true); }
  } }, "Reset access");
  fill(banner, icon("warning"),
    h("div", { class: "grow" },
      h("div", { class: "banner-title" }, `Step ${step.which === "inject" ? 1 : 2} of 2: Allow ${step.name}`),
      h("div", { class: "sub" }, step.why, " Already switched on? ", resetLink, " and switch it on again.")),
    step.which === "listen" ? relaunch : null,
    h("button", { class: "btn small primary", onclick: () => invoke("open_permission_settings", { which: step.which }) }, `Open ${step.name}`));
}

/** The library file couldn't be read at launch: SnipDesk kept it and started a new one. */
function renderUnreadableNotice(banner) {
  const kept = state.snap.unreadableLibrary;
  const latest = state.snap.backups[0];
  const dismiss = async () => { await invoke("dismiss_unreadable_notice"); state.snap.unreadableLibrary = null; renderBanner(); };
  fill(banner, icon("warning"),
    h("div", { class: "grow" },
      h("div", { class: "banner-title" }, "Your snippet library couldn't be read, so SnipDesk started a new one."),
      h("div", { class: "sub" }, "The old file was kept as ", kept, ".")),
    h("button", { class: "btn small", onclick: dismiss }, "Dismiss"),
    latest ? h("button", { class: "btn small primary", onclick: async () => {
      await flush();
      try { await invoke("restore_backup", { path: latest.path }); await load(); toast(`Restored ${latest.name}.`); } catch (err) { toast(`${err}`, true); }
    } }, "Restore Latest Backup") : null);
}

/** While access is missing, re-check every few seconds so the notice updates as soon as it's granted. */
function watchPermissions(on) {
  if (!on) { clearInterval(permissionPoll); permissionPoll = null; return; }
  if (permissionPoll) return;
  permissionPoll = setInterval(async () => {
    const snap = await invoke("get_snapshot");
    const before = JSON.stringify(state.snap.permissions);
    state.snap = { ...state.snap, permissions: snap.permissions, listenerError: snap.listenerError };
    if (JSON.stringify(snap.permissions) !== before && state.lib) { renderSidebar(); renderBanner(); }
  }, PERMISSION_POLL_MS);
}

function showView(view) {
  state.view = view;
  if (view === "snippets") state.group = null;
  renderSidebar();
  renderView();
}

function showGroup(id) {
  state.view = "snippets";
  state.group = id;
  renderSidebar();
  renderView();
}

function editGroup(id) {
  state.view = "group";
  state.group = id;
  renderSidebar();
  renderView();
}

function renderView() {
  const pane = state.view === "group" ? "snippets" : state.view;
  for (const v of ["snippets", "insights", "trash", "settings"]) $(`#view-${v}`).classList.toggle("active", pane === v);
  if (state.view === "snippets") {
    renderList();
    renderEditor();
  } else if (state.view === "group") {
    renderList();
    renderGroupEditor(state.group);
  } else if (state.view === "insights") renderInsights();
  else if (state.view === "trash") renderTrash();
  else renderSettings();
}

function sortSnippets(items) {
  const by = {
    name: (a, b) => a.label.localeCompare(b.label),
    abbr: (a, b) => (a.abbreviations[0] ?? "").localeCompare(b.abbreviations[0] ?? ""),
    modified: (a, b) => (b.modified ?? 0) - (a.modified ?? 0),
    most: (a, b) => usesOf(b.id) - usesOf(a.id),
    least: (a, b) => usesOf(a.id) - usesOf(b.id),
  }[state.sort];
  const list = state.sort === "never" ? items.filter((s) => !usesOf(s.id)) : items;
  return by ? [...list].sort(by) : list;
}

function visibleSnippets() {
  return sortSnippets(state.lib.snippets.filter((s) => (state.group === null || s.groupId === state.group) && matchesQuery(s, state.search)));
}

function renderList() {
  if (state.view !== "snippets" && state.view !== "group") return;
  const list = $("#list");
  const items = visibleSnippets();
  if (!items.length) {
    fill(list, 
      state.search || state.sort === "never"
        ? h("div", { class: "empty" }, h("h3", {}, "No Results"), state.search ? `No snippets match “${state.search}”.` : "You’ve used every snippet.")
        : h("div", { class: "empty" },
            h("img", { class: "app-icon", src: "logo.svg", alt: "" }),
            h("h3", {}, "No Snippets"),
            h("p", {}, "Create a snippet, then type its abbreviation in any app to insert the text."),
            h("button", { class: "btn primary", onclick: () => addSnippet() }, "New Snippet")),
    );
    return;
  }
  fill(list, 
    ...items.map((s) => {
      const uses = usesOf(s.id);
      const off = groupById(s.groupId)?.isEnabled === false;
      return h("div", { class: `row${s.id === state.selected && state.view === "snippets" ? " active" : ""}${off ? " off" : ""}`, onclick: () => { state.view = "snippets"; select(s.id); } },
        h("div", { class: "row-top" },
          h("span", { class: "row-title" }, snippetTitle(s)),
          ...s.abbreviations.slice(0, 2).map((a) => keycap(fullPrefix(s) + a)),
          s.hotkey ? keycap(prettyShortcut(s.hotkey)) : null),
        h("div", { class: "row-body" },
          h("span", {}, bodySummary(s)),
          (s.tags || []).slice(0, 2).map((t) => h("span", { class: "tag" }, `#${t}`)),
          off ? h("span", {}, "Group off") : uses ? h("span", {}, `${uses}×`) : null));
    }),
  );
}

function select(id) {
  state.selected = id;
  renderSidebar();
  renderList();
  renderEditor();
}

function renderLock() {
  $(".app").hidden = true;
  if ($("#lock")) return;
  const pw = h("input", { type: "password", class: "text-input", placeholder: "Password", autofocus: true });
  const err = h("div", { class: "field-error", hidden: true });
  const unlock = async () => {
    try {
      await invoke("unlock", { password: pw.value });
      await load();
    } catch (e) {
      err.hidden = false;
      err.textContent = `${e}`;
      pw.select();
    }
  };
  pw.addEventListener("keydown", (e) => e.key === "Enter" && unlock());
  document.body.append(
    h("div", { id: "lock", class: "lock", "data-tauri-drag-region": true },
      h("div", { class: "lock-card card" },
        h("img", { class: "app-icon", src: "logo.svg", alt: "" }),
        h("h2", {}, "SnipDesk Is Locked"),
        h("p", { class: "sub" }, "Enter your password to open your snippets. Expansion stays off until you do."),
        pw, err, h("button", { class: "btn primary", onclick: unlock }, "Unlock"))),
  );
  pw.focus();
}

// ---------- wiring ----------

function wire() {
  for (const btn of document.querySelectorAll(".nav-item")) btn.addEventListener("click", () => showView(btn.dataset.view));
  $("#add-group").addEventListener("click", addGroup);
  $("#add-snippet").addEventListener("click", () => addSnippet());
  $("#search").addEventListener("input", (e) => {
    state.search = e.target.value;
    renderList();
  });
  fill($("#sort"), ...SORTS.map(([v, label]) => h("option", { value: v }, label)));
  // The sort menu is a native <select> laid invisibly over its icon; the tooltip names the current order.
  const sortTitle = () => { $("#sort-btn").title = `Sort by ${SORTS.find(([v]) => v === $("#sort").value)?.[1] ?? "Name"}`; };
  sortTitle();
  $("#sort").addEventListener("change", (e) => {
    state.sort = e.target.value;
    sortTitle();
    renderList();
  });
  document.addEventListener("keydown", (e) => {
    const mod = e.metaKey || e.ctrlKey;
    if (!mod || state.snap.locked) return;
    if (e.key.toLowerCase() === "n") {
      e.preventDefault();
      addSnippet();
    } else if (e.key.toLowerCase() === "f") {
      e.preventDefault();
      showView("snippets");
      $("#search").focus();
    } else if (e.key === ",") {
      // ⌘, (Ctrl+, elsewhere) opens Settings, as in other Mac apps.
      e.preventDefault();
      showView("settings");
    }
  });
  listen("show-view", (e) => state.lib && showView(e.payload));

  listen("expanded", async () => {
    if (state.lib?.settings.sound) playClick();
    const snap = await invoke("get_snapshot");
    state.stats = snap.stats ?? state.stats;
    if (state.view === "insights") renderInsights();
    else if (state.view === "snippets") renderList();
  });
  listen("library-changed", libraryChanged);
  // Permission/listener status only affects the banner and sidebar; never rebuild the editor for it.
  listen("status-changed", async () => {
    const snap = await invoke("get_snapshot");
    if (snap.locked !== state.snap.locked) return load();
    state.snap = { ...state.snap, permissions: snap.permissions, listenerError: snap.listenerError };
    if (state.lib) {
      renderSidebar();
      renderBanner();
    }
  });
  listen("select-snippet", async (e) => {
    await load();
    state.view = "snippets";
    state.group = null;
    select(e.payload);
  });
  listen("toast", (e) => toast(e.payload));
  listen("toast-error", (e) => toast(e.payload, true));
}

// A short, soft click generated on the fly (no audio files to ship).
function playClick() {
  const ctx = new AudioContext();
  const osc = ctx.createOscillator();
  const gain = ctx.createGain();
  osc.frequency.value = 880;
  gain.gain.setValueAtTime(0.08, ctx.currentTime);
  gain.gain.exponentialRampToValueAtTime(0.0001, ctx.currentTime + 0.08);
  osc.connect(gain).connect(ctx.destination);
  osc.start();
  osc.stop(ctx.currentTime + 0.09);
  osc.onended = () => ctx.close();
}

wire();
load()
  // "Settings…" from the menu bar may have built this window just now; open the view it asked for.
  .then(() => invoke("take_popup_payload", { label: "main" }))
  .then((view) => view && showView(view))
  .catch((err) => toast(`Couldn't load your snippets: ${err}`, true));
