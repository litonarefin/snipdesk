// Search palette: find a snippet and insert it into the app you were typing in.
"use strict";

const MAX_RESULTS = 60;
const p = { lib: null, stats: {}, query: "", initial: "", group: null, results: [], active: 0, picking: false };

async function refresh() {
  const snap = await invoke("get_snapshot");
  p.lib = snap.library;
  p.stats = snap.stats?.snippets ?? {};
}

function compute() {
  if (!p.lib) return [];
  const enabled = new Set(p.lib.groups.filter((g) => g.isEnabled).map((g) => g.id));
  return p.lib.snippets
    .filter((s) => enabled.has(s.groupId) && (!p.group || s.groupId === p.group) && matchesQuery(s, p.query))
    .map((s) => [s, rankSnippet(s, p.query), p.stats[s.id]?.count ?? 0])
    .sort((a, b) => b[1] - a[1] || b[2] - a[2] || a[0].label.localeCompare(b[0].label))
    .slice(0, MAX_RESULTS)
    .map(([s]) => s);
}

function render() {
  p.results = compute();
  p.active = Math.min(p.active, Math.max(0, p.results.length - 1));
  const groups = new Map(p.lib?.groups.map((g) => [g.id, g]) ?? []);
  fill($("#results"), 
    ...(p.results.length
      ? p.results.map((s, i) => h("div", { class: `result${i === p.active ? " active" : ""}`, onmousemove: () => { if (p.active !== i) { p.active = i; mark(); } }, onclick: () => pick(s) },
          h("span", { class: "emoji" }, folderIcon(groups.get(s.groupId))),
          h("span", { class: "title" }, snippetTitle(s)),
          h("span", {}, s.abbreviations[0] ? keycap(p.lib.settings.prefix + (groups.get(s.groupId)?.prefix ?? "") + s.abbreviations[0], true) : null),
          h("span", { class: "summary" }, bodySummary(s))))
      : [h("div", { class: "empty" }, p.lib ? "No Results" : "Unlock SnipDesk to search your snippets.")]),
  );
}

/** Highlights the active result; only keyboard moves scroll it into view (scrolling on hover makes the list jump). */
function mark(scroll = false) {
  [...$("#results").children].forEach((el, i) => el.classList.toggle("active", i === p.active));
  if (scroll) $("#results").children[p.active]?.scrollIntoView({ block: "nearest" });
}

async function pick(s) {
  if (!s || p.picking) return;
  p.picking = true;
  const eraseTyped = !!p.initial && p.query.toLowerCase().startsWith(p.initial.toLowerCase());
  await invoke("palette_pick", { id: s.id, eraseTyped });
}

function close() {
  if (p.picking) return;
  p.picking = true;
  invoke("palette_close");
}

$("#q").addEventListener("input", (e) => {
  p.query = e.target.value;
  p.active = 0;
  render();
});
document.addEventListener("keydown", (e) => {
  if (e.key === "ArrowDown") { e.preventDefault(); p.active = Math.min(p.active + 1, p.results.length - 1); mark(true); }
  else if (e.key === "ArrowUp") { e.preventDefault(); p.active = Math.max(p.active - 1, 0); mark(true); }
  else if (e.key === "Enter") { e.preventDefault(); pick(p.results[p.active]); }
  else if (e.key === "Escape") { e.preventDefault(); close(); }
});
window.addEventListener("blur", () => setTimeout(() => !document.hasFocus() && close(), 150));

async function openPalette(payload) {
  p.picking = false;
  p.query = p.initial = payload.query ?? "";
  p.group = payload.group ?? null;
  p.active = 0;
  await refresh();
  $("#q").value = p.query;
  render();
  $("#q").focus();
  $("#q").select();
}

listen("palette-open", (e) => openPalette(e.payload));
// Built on first use: the open request may have been sent before this page loaded.
invoke("take_popup_payload", { label: "palette" }).then((payload) => payload && openPalette(payload));
for (const name of ["library-changed", "library-saved"]) listen(name, async () => { await refresh(); render(); });
refresh().then(render).catch(() => render());
