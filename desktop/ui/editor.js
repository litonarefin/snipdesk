// Snippet and group editors for the main window.
"use strict";

const PREVIEW_DELAY_MS = 150;
const MAX_PICTURE_BYTES = 5 * 1024 * 1024;

/** Re-encodes any picture the webview can show as a PNG data URL (the app only decodes PNG). */
async function toPngDataUrl(file) {
  const bitmap = await createImageBitmap(file);
  const canvas = document.createElement("canvas");
  canvas.width = bitmap.width;
  canvas.height = bitmap.height;
  canvas.getContext("2d").drawImage(bitmap, 0, 0);
  bitmap.close();
  return canvas.toDataURL("image/png");
}

const TRIGGERS = [["immediate", "Instantly"], ["space", "After space"], ["anyDelimiter", "After delimiter"]];
const CASE_MODES = [
  ["insensitive", "Ignore", "thx, Thx and THX all insert the text exactly as written."],
  ["sensitive", "Exact", "Only the exact abbreviation expands."],
  ["adapt", "Adapt", "Follows your capitals: thx gives thanks, Thx gives Thanks, THX gives THANKS."],
];
const CONTENT_TYPES = [["text", "Text"], ["html", "Rich text"], ["picture", "Picture"], ["file", "File"]];
const RAW_TYPES = ["picture", "file"];

const FIELD_MENUS = [
  ["Date & Time", [
    ["Date", "{date:MMMM do, yyyy}"], ["ISO date", "{date:yyyy-MM-dd}"], ["Time", "{time:HH:mm}"], ["Weekday", "{date:EEEE}"],
    ["In 7 days", "{date+7d:EEEE, MMM d}"], ["In 5 business days", "{date+5bd:EEE, MMM d}"], ["End of month", "{date@monthend:MMM d}"],
    ["Next month", "{date+1M:MMMM yyyy}"], ["Time rounded to 15 min", "{time~15m}"], ["UTC timestamp", "{utc}"],
  ]],
  ["Fill-In", [
    ["Text field", "{input:Name}"], ["Text with default", "{input:Name=Default}"], ["Choice", "{choice:Option=First,Second,Third}"],
    ["Multiple choice", "{multi:Items=One,Two,Three}"], ["Number", "{number:Quantity=1}"], ["Date picker", "{dateinput:Date}"],
    ["Calculation", "{calc:Quantity * 2}"],
  ]],
  ["Clipboard", [
    ["Clipboard", "{clipboard}"], ["Clipboard, trimmed", "{clipboard|trim}"], ["Previous clipboard", "{clipboard:1}"],
    ["Clipboard in UPPERCASE", "{clipboard|upper}"], ["First number in clipboard", "{clipboard|extract:(\\d+)}"],
  ]],
  ["Keys", [
    ["Cursor position", "{cursor}"], ["Tab", "{key:tab}"], ["Enter", "{key:enter}"], ["Wait 300 ms", "{delay:300}"],
  ]],
  ["More", [
    ["Insert another snippet…", null], ["Random pick", "{random:Hi,Hello,Hey}"], ["Shell command", "{shell:date}"],
  ]],
];

function segmented(options, current, onPick) {
  return h("div", { class: "segmented" },
    options.map(([value, label]) => h("button", { class: value === current ? "on" : "", onclick: () => onPick(value) }, label)));
}

/** Small dropdown menu button. */
function menuButton(label, items, onPick) {
  const menu = h("div", { class: "menu", hidden: true },
    items.map(([text, value]) => h("button", { onclick: () => { menu.hidden = true; onPick(value, text); } }, text)));
  const btn = h("button", { class: "chip", onclick: (e) => {
    e.stopPropagation();
    document.querySelectorAll(".menu").forEach((m) => m !== menu && (m.hidden = true));
    menu.hidden = !menu.hidden;
  } }, label, icon("chevron"));
  return h("div", { class: "menu-wrap" }, btn, menu);
}
document.addEventListener("click", () => document.querySelectorAll(".menu").forEach((m) => (m.hidden = true)));

function chooseSnippet(excludeId) {
  return modal("Insert Snippet", (close) => {
    const search = h("input", { class: "text-input", placeholder: "Search snippets" });
    const list = h("div", { class: "pick-list" });
    const draw = () => fill(list, 
      ...state.lib.snippets.filter((s) => s.id !== excludeId && matchesQuery(s, search.value)).slice(0, 50).map((s) =>
        h("button", { class: "pick", onclick: () => close(s) }, h("span", {}, snippetTitle(s)), keycap(s.abbreviations[0] ?? ""))));
    search.addEventListener("input", draw);
    draw();
    return h("div", { class: "modal-body" }, search, list);
  });
}

function renderEditor() {
  const pane = $("#editor");
  const s = state.selected && snippetById(state.selected);
  if (!s) {
    fill(pane, h("div", { class: "empty", style: "margin-top:18vh" }, h("h3", {}, "No Snippet Selected"),
      h("p", {}, "Choose a snippet in the list, or press ", keycap(IS_MAC ? "⌘N" : "Ctrl+N"), " to create one.")));
    return;
  }

  const hint = h("div", { class: "hint" });
  const renderHint = () => {
    const abbr = s.abbreviations[0];
    const tail = { immediate: ["to insert"], space: ["and Space to insert"], anyDelimiter: ["and a space or punctuation to insert"] }[s.trigger];
    const part = (...kids) => h("span", { class: "hint-part" }, ...kids);
    const parts = [];
    if (abbr) parts.push(part("Type", keycap(fullPrefix(s) + abbr, true), ...tail));
    if (s.hotkey) parts.push(part(abbr ? "Or press" : "Press", keycap(prettyShortcut(s.hotkey), true)));
    fill(hint, ...parts);
  };
  renderHint();

  // --- trigger card ---
  const abbreviations = chipsInput([...s.abbreviations], {
    placeholder: "Add an abbreviation",
    mono: true,
    validate: (v) => abbreviationError(v, s.id, s.groupId),
    onChange: (list) => { s.abbreviations = list; renderHint(); changed(); },
  });
  const keepRow = h("div", { class: "card-row" }, h("label", {}, "Delimiter"),
    h("label", { class: "inline" }, h("input", { type: "checkbox", class: "switch", checked: s.keepDelimiter,
      onchange: (e) => { s.keepDelimiter = e.target.checked; changed({ list: false }); } }), "Keep the space or punctuation you typed"));
  keepRow.hidden = s.trigger === "immediate";
  const triggerWrap = h("div");
  const drawTrigger = () => fill(triggerWrap, segmented(TRIGGERS, s.trigger, (v) => {
    s.trigger = v; keepRow.hidden = v === "immediate"; drawTrigger(); renderHint(); changed({ list: false });
  }));
  const caseHint = h("div", { class: "sub" });
  const caseWrap = h("div");
  const drawCase = () => {
    fill(caseWrap, segmented(CASE_MODES, s.caseMode, (v) => { s.caseMode = v; drawCase(); changed({ list: false }); }));
    caseHint.textContent = CASE_MODES.find(([v]) => v === s.caseMode)[2];
  };
  drawTrigger();
  drawCase();
  const groupSelect = h("select", { onchange: (e) => { s.groupId = e.target.value; renderHint(); changed({ sidebar: true }); } },
    state.lib.groups.map((g) => h("option", { value: g.id, selected: g.id === s.groupId }, g.name)));

  // --- content ---
  const preview = h("div", { class: "preview" });
  const formTry = h("div", { class: "form-try" });
  const tryValues = {};
  const updatePreview = debounce(async () => {
    let result;
    try {
      result = await invoke("preview", { body: s.body, contentType: s.contentType, values: tryValues });
    } catch (e) {
      preview.textContent = `${e}`;
      return;
    }
    drawFormTry(result.fields);
    const r = result.rendered;
    if (s.contentType === "picture") {
      preview.className = "preview";
      fill(preview, s.body ? h("img", { src: s.body, class: "picture-preview", alt: "" }) : "Choose a picture above.");
      return;
    }
    if (s.contentType === "file") {
      const names = r.text.split("\n").map((l) => l.trim()).filter(Boolean);
      preview.className = names.length ? "preview" : "preview placeholder";
      fill(preview, names.length ? h("ul", { class: "file-list" }, names.map((n) => h("li", { title: n }, n.split(/[\\/]/).pop() || n))) : "Add files above.");
      return;
    }
    if (s.contentType === "html") {
      preview.className = "preview rich";
      preview.innerHTML = sanitizeHtml(r.text);
      return;
    }
    if (!r.text && !r.caretBack) {
      preview.className = "preview placeholder";
      preview.textContent = "The expanded text appears here.";
      return;
    }
    const chars = Array.from(r.text);
    const split = Math.max(0, chars.length - r.caretBack);
    const keys = r.actions.filter((a) => a.kind !== "text").map((a) => (a.kind === "key" ? `⟨${a.value}⟩` : `⟨wait ${a.value}ms⟩`));
    preview.className = "preview";
    fill(preview, chars.slice(0, split).join(""), r.caretBack ? h("span", { class: "caret" }, "▍") : null, chars.slice(split).join(""),
      keys.length ? h("div", { class: "sub" }, `Then presses ${keys.join(" ")}`) : null);
  }, PREVIEW_DELAY_MS);

  const drawFormTry = (fields) => {
    if (!fields.length) return fill(formTry, );
    if (formTry.dataset.names === fields.map((f) => f.name).join("|")) return;
    formTry.dataset.names = fields.map((f) => f.name).join("|");
    fill(formTry, h("div", { class: "sub" }, "Sample values for the fill-in fields"),
      ...fields.map((f) => h("label", { class: "try-field" }, h("span", {}, f.name),
        h("input", { class: "text-input", value: tryValues[f.name] ?? f.default, placeholder: f.options.join(", "),
          oninput: (e) => { tryValues[f.name] = e.target.value; updatePreview(); } }))));
  };

  const contentWrap = h("div");
  let insertToken = () => {};
  const drawContent = () => {
    if (s.contentType === "picture") {
      const file = h("input", { type: "file", accept: "image/*", hidden: true, onchange: () => {
        const f = file.files[0];
        if (!f) return;
        if (f.size > MAX_PICTURE_BYTES) return toast("Choose a picture under 5 MB.", true);
        toPngDataUrl(f).then((url) => { s.body = url; changed(); drawContent(); updatePreview(); },
          () => toast("That picture couldn’t be read. Try a PNG or JPEG.", true));
      } });
      fill(contentWrap, h("div", { class: "card dropzone", onclick: () => file.click(),
        ondragover: (e) => e.preventDefault(),
        ondrop: (e) => { e.preventDefault(); if (e.dataTransfer.files[0]) { const dt = new DataTransfer(); dt.items.add(e.dataTransfer.files[0]); file.files = dt.files; file.onchange(); } } },
        s.body ? h("img", { src: s.body, class: "picture-preview", alt: "" }) : h("div", {}, "Drop a picture here, or click to choose one"), file));
      insertToken = () => {};
      return;
    }
    if (s.contentType === "file") {
      const paths = h("textarea", { class: "body", value: s.body, spellcheck: false,
        placeholder: "One file path per line. ~ is your home folder; fields such as {date:yyyy-MM} work in paths.",
        oninput: (e) => { s.body = e.target.value; updatePreview(); changed(); } });
      const add = async () => {
        let picked;
        try { picked = await invoke("choose_files"); } catch (e) { return toast(`${e}`, true); }
        if (!picked.length) return;
        s.body = [s.body.trimEnd(), ...picked].filter(Boolean).join("\n");
        paths.value = s.body;
        updatePreview();
        changed();
      };
      insertToken = (token) => { paths.focus(); paths.setRangeText(token, paths.selectionStart, paths.selectionEnd, "end"); paths.dispatchEvent(new Event("input")); };
      fill(contentWrap, h("div", { class: "card" }, paths,
        h("div", { class: "chips" }, h("button", { class: "btn small", onclick: add }, "Add Files…"))));
      return;
    }
    if (s.contentType === "html") {
      const editor = h("div", { class: "rich-editor", contentEditable: true, spellcheck: true,
        oninput: () => { s.body = sanitizeHtml(editor.innerHTML); updatePreview(); changed(); } });
      editor.innerHTML = sanitizeHtml(s.body);
      const cmd = (name, arg) => () => { editor.focus(); document.execCommand(name, false, arg); editor.dispatchEvent(new Event("input")); };
      const toolbar = h("div", { class: "rich-toolbar" },
        h("button", { onclick: cmd("bold"), title: "Bold" }, h("b", {}, "B")),
        h("button", { onclick: cmd("italic"), title: "Italic" }, h("i", {}, "I")),
        h("button", { onclick: cmd("underline"), title: "Underline" }, h("u", {}, "U")),
        h("button", { onclick: cmd("insertUnorderedList"), title: "Bulleted list" }, "• List"),
        h("button", { onclick: cmd("insertOrderedList"), title: "Numbered list" }, "1. List"),
        h("button", { onclick: async () => {
          const url = await modal("Add Link", (close) => {
            const input = h("input", { class: "text-input", placeholder: "https://…" });
            input.addEventListener("keydown", (e) => e.key === "Enter" && close(input.value));
            return h("div", { class: "modal-body" }, input, h("div", { class: "modal-actions" }, h("button", { class: "btn primary", onclick: () => close(input.value) }, "Add")));
          });
          if (url && /^(https?:|mailto:)/i.test(url)) cmd("createLink", url)();
        }, title: "Link" }, "Link"),
        h("button", { onclick: cmd("removeFormat"), title: "Clear Formatting" }, "Clear Formatting"));
      insertToken = (token) => { editor.focus(); document.execCommand("insertText", false, token); };
      fill(contentWrap, h("div", { class: "card" }, toolbar, editor, fieldChips()));
      return;
    }
    const body = h("textarea", { class: "body", value: s.body, spellcheck: false,
      placeholder: "Text to insert",
      oninput: (e) => { s.body = e.target.value; updatePreview(); changed(); } });
    insertToken = (token) => { body.focus(); body.setRangeText(token, body.selectionStart, body.selectionEnd, "end"); body.dispatchEvent(new Event("input")); };
    fill(contentWrap, h("div", { class: "card" }, body, fieldChips()));
  };
  const fieldChips = () => h("div", { class: "chips" },
    FIELD_MENUS.map(([label, items]) => menuButton(label, items, async (token) => {
      if (token) return insertToken(token);
      const other = await chooseSnippet(s.id);
      if (other?.abbreviations[0]) insertToken(`{snippet:${other.abbreviations[0]}}`);
    })));
  drawContent();

  const usage = state.stats.snippets[s.id];
  const group = groupById(s.groupId);
  const offNotice = group && !group.isEnabled
    ? h("div", { class: "notice" }, icon("warning"),
        h("div", { class: "grow" }, `This snippet won’t expand because the “${group.name}” group is off.`),
        h("button", { class: "btn small primary", onclick: () => { group.isEnabled = true; changed({ sidebar: true }); renderEditor(); } }, "Turn On Group"))
    : null;
  fill(pane,
    h("div", { class: "editor" },
      hint,
      offNotice,
      h("div", { class: "card" },
        h("div", { class: "card-row" }, h("label", {}, "Name"), h("div", { class: "grow" },
          h("input", { class: "text-input", value: s.label, placeholder: "Optional. The list shows the first line when empty.",
            oninput: (e) => { s.label = e.target.value; changed(); } }))),
        h("div", { class: "card-row" }, h("label", {}, "Abbreviations"), h("div", { class: "grow" }, abbreviations)),
        h("div", { class: "card-row" }, h("label", {}, "Expand"), triggerWrap),
        keepRow,
        h("div", { class: "card-row" }, h("label", {}, "Letter case"), h("div", { class: "grow" }, caseWrap, caseHint)),
        h("div", { class: "card-row" }, h("label", {}, "Group"), h("div", { class: "grow" }, groupSelect)),
        h("div", { class: "card-row" }, h("label", {}, "Hotkey"), h("div", { class: "grow" },
          shortcutInput(s.hotkey, (k) => { s.hotkey = k; renderHint(); changed(); }, "None")))),
      h("div", {},
        h("div", { class: "card-title-row" }, h("div", { class: "card-title" }, "Content"),
          segmented(CONTENT_TYPES, s.contentType, (v) => {
            if (v === s.contentType) return;
            if (RAW_TYPES.includes(v) || RAW_TYPES.includes(s.contentType)) s.body = "";
            else if (v === "html") s.body = s.body.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/\n/g, "<br>");
            else s.body = s.body.replace(/<br\s*\/?>/gi, "\n").replace(/<[^>]+>/g, "").replace(/&lt;/g, "<").replace(/&amp;/g, "&");
            s.contentType = v;
            changed();
            renderEditor();
          })),
        contentWrap,
        s.contentType === "file" ? h("div", { class: "sub", style: "margin-left:4px" },
          "Pastes the files as attachments, like copying them in Finder or Explorer. Works in apps that accept dropped files, such as mail and chat.")
        : s.contentType !== "picture" ? h("div", { class: "sub", style: "margin-left:4px" },
          "Chain filters with a bar, as in {clipboard|trim|upper}. Shift dates with +3d, -1w, +5bd (business days), +1M, @monthend or ~15m. Type {{ for a literal brace.") : null),
      h("div", {}, h("div", { class: "card-title" }, "Preview"), formTry, preview),
      h("div", { class: "card" },
        h("div", { class: "card-row" }, h("label", {}, "Tags"), h("div", { class: "grow" },
          chipsInput([...(s.tags || [])], { placeholder: "Add a tag", onChange: (t) => { s.tags = t; changed(); } }))),
        h("div", { class: "card-row top" }, h("label", {}, "Note"),
          h("textarea", { class: "note-input", value: s.note || "", placeholder: "Only you see this", oninput: (e) => { s.note = e.target.value; changed({ list: false }); } }))),
      h("div", { class: "editor-footer" },
        h("span", {}, usage ? `Used ${usage.count} time${usage.count === 1 ? "" : "s"}, last ${friendlyDate(usage.lastUsed)}` : "Not used yet"),
        h("div", { class: "row-actions" },
          h("button", { class: "btn small", onclick: () => addSnippet({ ...structuredClone(s), id: crypto.randomUUID(), label: `${s.label} copy`, abbreviations: [uniqueAbbreviation(s.abbreviations[0] ?? "copy", s.groupId)], hotkey: null }) }, "Duplicate"),
          h("button", { class: "btn small danger", onclick: () => trashSnippet(s.id) }, "Move to Trash"))),
    ),
  );
  updatePreview();
}

/** Keeps only harmless formatting tags and safe links for rich-text previews/editing. */
function sanitizeHtml(html) {
  const doc = new DOMParser().parseFromString(`<div>${html}</div>`, "text/html");
  const allowed = new Set(["B", "STRONG", "I", "EM", "U", "BR", "P", "DIV", "SPAN", "UL", "OL", "LI", "A", "H1", "H2", "H3", "IMG"]);
  const walk = (node) => {
    for (const child of [...node.children]) {
      if (!allowed.has(child.tagName)) {
        child.replaceWith(...child.childNodes);
        continue;
      }
      for (const attr of [...child.attributes]) {
        const ok = (child.tagName === "A" && attr.name === "href" && /^(https?:|mailto:)/i.test(attr.value))
          || (child.tagName === "IMG" && attr.name === "src" && /^data:image\//i.test(attr.value));
        if (!ok) child.removeAttribute(attr.name);
      }
      walk(child);
    }
  };
  walk(doc.body.firstChild);
  return doc.body.firstChild.innerHTML;
}

function friendlyDate(iso) {
  if (!iso) return "never";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  const days = Math.round((date - new Date()) / 86_400_000);
  if (days === 0) return `today at ${date.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}`;
  return new Intl.RelativeTimeFormat([], { numeric: "auto" }).format(days, "day");
}

// ---------- group editor ----------

const DELETE_CONFIRM_MS = 3000;

function renderGroupEditor(id) {
  const g = groupById(id);
  const pane = $("#editor");
  if (!g) return renderEditor();
  const prefixError = h("div", { class: "field-error", hidden: true });
  const scopeWrap = h("div");
  const drawScope = () => {
    const scoped = !!g.scope;
    fill(scopeWrap, 
      segmented([["inherit", "Same as Settings"], ["custom", "Custom"]], scoped ? "custom" : "inherit", (v) => {
        g.scope = v === "custom" ? { mode: "allExcept", apps: [] } : null;
        changed({ list: false });
        drawScope();
      }),
      scoped ? h("div", { class: "stack" },
        segmented([["allExcept", "All Apps Except"], ["only", "Only In"]], g.scope.mode, (v) => { g.scope.mode = v; changed({ list: false }); drawScope(); }),
        chipsInput([...g.scope.apps], { placeholder: IS_MAC ? "App name, such as Mail" : "Program name, such as outlook", onChange: (a) => { g.scope.apps = a; changed({ list: false }); } })) : null,
    );
  };
  drawScope();
  let armed = false;
  const del = h("button", { class: "btn small danger", onclick: () => {
    if (armed) return deleteGroup(g.id);
    armed = true;
    del.textContent = "Click Again to Delete";
    setTimeout(() => { armed = false; del.textContent = "Delete Group"; }, DELETE_CONFIRM_MS);
  } }, "Delete Group");

  fill(pane, h("div", { class: "editor" },
    h("div", { class: "group-head" },
      h("div", { class: "color-grid", role: "radiogroup", "aria-label": "Group color" }, GROUP_COLORS.map((c) =>
        h("button", { class: c === groupColor(g) ? "on" : "", style: `background: var(--tag-${c})`, title: c[0].toUpperCase() + c.slice(1),
          role: "radio", "aria-checked": String(c === groupColor(g)), "aria-label": c,
          onclick: () => { g.symbol = c; changed({ sidebar: true }); renderGroupEditor(id); } }))),
      h("input", { class: "title-input", value: g.name, placeholder: "Group name", oninput: (e) => { g.name = e.target.value; changed({ sidebar: true, list: false }); } })),
    h("div", { class: "card" },
      h("div", { class: "card-row" }, h("label", {}, "Enabled"), h("input", { type: "checkbox", class: "switch", checked: g.isEnabled,
        onchange: (e) => { g.isEnabled = e.target.checked; changed({ sidebar: true, list: false }); } })),
      h("div", { class: "card-row" }, h("label", {}, "Group prefix"), h("div", { class: "grow" },
        h("input", { class: "text-input mono", value: g.prefix, placeholder: "none", style: "max-width:160px", oninput: (e) => {
          const bad = /\s/.test(e.target.value);
          e.target.classList.toggle("invalid", bad);
          prefixError.hidden = !bad;
          prefixError.textContent = "No spaces.";
          if (bad) return;
          g.prefix = e.target.value;
          changed({ sidebar: true });
        } }), prefixError,
        h("div", { class: "sub" }, "Typed after the global prefix, as in ", keycap(`${prefix()}${g.prefix || "w."}sig`), ". Groups with different prefixes can reuse the same abbreviation."))),
      h("div", { class: "card-row" }, h("label", {}, "Hotkey"), h("div", { class: "grow" },
        shortcutInput(g.hotkey, (k) => { g.hotkey = k; changed({ list: false }); }, "None"), h("div", { class: "sub" }, "Opens search with only this group’s snippets."))),
      h("div", { class: "card-row top" }, h("label", {}, "Apps"), h("div", { class: "grow" }, scopeWrap))),
    h("div", { class: "editor-footer" },
      h("button", { class: "btn small", onclick: () => invoke("show_floating", { group: g.id }) }, "Show Floating Menu"),
      del),
  ));
}
