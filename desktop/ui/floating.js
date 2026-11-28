// Floating snippet menu: stays on top without taking focus; click a snippet to insert it.
"use strict";

const f = { lib: null, group: null };

async function refresh() {
  const snap = await invoke("get_snapshot");
  f.lib = snap.library;
  if (f.group && !f.lib?.groups.some((g) => g.id === f.group)) f.group = null;
  render();
}

function render() {
  if (!f.lib) {
    fill($("#items"), h("div", { class: "empty" }, "Unlock SnipDesk to show your snippets."));
    return;
  }
  fill($("#groups"), 
    h("button", { class: `btn small${f.group ? "" : " on"}`, onclick: () => { f.group = null; render(); } }, "All"),
    ...f.lib.groups.filter((g) => g.isEnabled).map((g) =>
      h("button", { class: `icon-btn${f.group === g.id ? " on" : ""}`, title: g.name, "aria-label": g.name, onclick: () => { f.group = g.id; render(); } }, folderIcon(g))),
    h("button", { class: "icon-btn", title: "Close", "aria-label": "Close", style: "margin-left:auto", onclick: () => invoke("hide_window", { label: "floating" }) }, icon("close")),
  );
  const items = f.lib.snippets.filter((s) => !f.group || s.groupId === f.group);
  fill($("#items"), ...items.map((s) =>
    h("button", { class: "floating-item", title: bodySummary(s), onclick: () => invoke("floating_insert", { id: s.id }) },
      h("span", { class: "title" }, snippetTitle(s)),
      h("span", { class: "summary" }, bodySummary(s)))));
}

listen("floating-group", (e) => { f.group = e.payload ?? null; refresh(); });
listen("library-changed", refresh);
listen("library-saved", refresh);
invoke("take_popup_payload", { label: "floating" }).then((group) => { f.group = group ?? null; refresh(); });
