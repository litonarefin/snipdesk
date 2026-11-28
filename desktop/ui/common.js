// Shared helpers for every SnipDesk window. Plain JS globals, no build step.
"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const IS_MAC = navigator.userAgent.includes("Mac");

/** Builds a DOM element. Props starting with "on" become listeners; children may be nodes, strings or arrays. */
function h(tag, props = {}, ...children) {
  const el = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value == null || value === false) continue;
    if (key === "class") el.className = value;
    else if (key === "style" && typeof value === "string") el.style.cssText = value;
    else if (key.startsWith("on")) el.addEventListener(key.slice(2), value);
    else if (key in el && key !== "list") el[key] = value;
    else el.setAttribute(key, value === true ? "" : value);
  }
  for (const child of children.flat(Infinity)) {
    if (child == null || child === false) continue;
    el.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return el;
}
const $ = (sel, root = document) => root.querySelector(sel);
/** Replaces an element's children, skipping null/false (plain replaceChildren would print "null"). */
function fill(el, ...children) {
  el.replaceChildren(...children.flat(Infinity).filter((c) => c != null && c !== false));
  return el;
}
const keycap = (text, accent = false) => h("span", { class: accent ? "keycap accent" : "keycap" }, text);

/** An icon from the inline SVG symbol set in the page (`#i-<name>`). */
function icon(name, cls = "") {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  if (cls) svg.setAttribute("class", cls);
  svg.setAttribute("aria-hidden", "true");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  use.setAttribute("href", `#i-${name}`);
  svg.append(use);
  return svg;
}

/** Group colours are the macOS system colours (stored by name in `group.symbol`). */
const GROUP_COLORS = ["blue", "purple", "pink", "red", "orange", "yellow", "green", "mint", "teal", "cyan", "indigo", "brown", "gray"];
const groupColor = (g) => (GROUP_COLORS.includes(g?.symbol) ? g.symbol : "blue");
function folderIcon(g) {
  const svg = icon("folder", "group-icon");
  svg.style.color = `var(--tag-${groupColor(g)})`;
  return svg;
}

function debounce(fn, ms) {
  let timer;
  return (...args) => {
    clearTimeout(timer);
    timer = setTimeout(() => fn(...args), ms);
  };
}

let toastTimer;
function toast(message, isError = false) {
  let el = $("#toast");
  if (!el) {
    el = h("div", { id: "toast", class: "toast" });
    document.body.append(el);
  }
  el.textContent = message;
  el.className = isError ? "toast error" : "toast";
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (el.hidden = true), isError ? 5000 : 2000);
}

/** Searches label, abbreviations, body, tags and note. `#tag` limits to a tag. */
function matchesQuery(snippet, query) {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return q.split(/\s+/).every((term) => {
    if (term.startsWith("#")) return (snippet.tags || []).some((t) => t.toLowerCase().startsWith(term.slice(1)));
    return [snippet.label, snippet.body, snippet.note || "", ...snippet.abbreviations, ...(snippet.tags || [])].some((t) =>
      t.toLowerCase().includes(term),
    );
  });
}

/** Ranks palette results: abbreviation prefix > abbreviation contains > label > anything. */
function rankSnippet(snippet, query) {
  const q = query.trim().toLowerCase();
  if (!q) return 0;
  if (snippet.abbreviations.some((a) => a.toLowerCase() === q)) return 4;
  if (snippet.abbreviations.some((a) => a.toLowerCase().startsWith(q))) return 3;
  if (snippet.label.toLowerCase().startsWith(q)) return 2;
  return 1;
}

/** One-line plain preview of a snippet body. */
function bodySummary(snippet) {
  if (snippet.contentType === "picture") return "Picture";
  if (snippet.contentType === "file") {
    const names = snippet.body.split("\n").map((l) => l.trim()).filter(Boolean).map((l) => l.split(/[\\/]/).pop());
    return names.length ? `Files: ${names.join(", ")}` : "Files";
  }
  const text = snippet.contentType === "html" ? snippet.body.replace(/<[^>]+>/g, " ") : snippet.body;
  return text.replace(/\{\{/g, "{").replace(/\s+/g, " ").trim() || "Empty";
}

const TITLE_MAX = 60;
const TITLE_MIN = 20;

/** The snippet's name, or its first line of text when it has none (as aText shows it). */
function snippetTitle(snippet) {
  if (snippet.label) return snippet.label;
  if (!["picture", "file"].includes(snippet.contentType)) {
    const plain = snippet.contentType === "html" ? snippet.body.replace(/<(br|p|div|li)\b[^>]*>/gi, "\n").replace(/<[^>]+>/g, "") : snippet.body;
    const lines = plain.replace(/\{\{/g, "{").split("\n").map((l) => l.trim()).filter(Boolean);
    let line = "";
    // Join short opening lines ("Hi,") with the next so titles stay distinguishable.
    for (const l of lines) {
      line = line ? `${line} ${l}` : l;
      if (line.length >= TITLE_MIN) break;
    }
    if (line) return line.length > TITLE_MAX ? `${line.slice(0, TITLE_MAX)}…` : line;
  }
  return snippet.abbreviations[0] || "Untitled";
}

/** Turns a keydown event into a global-shortcut string such as "CmdOrCtrl+Shift+K". */
function shortcutFromEvent(e) {
  const parts = [];
  if (IS_MAC ? e.metaKey : e.ctrlKey) parts.push("CmdOrCtrl");
  if (IS_MAC && e.ctrlKey) parts.push("Control");
  if (!IS_MAC && e.metaKey) parts.push("Super");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  const code = e.code;
  if (/^(Meta|Control|Alt|Shift)(Left|Right)$/.test(code) || !code) return null;
  const key = code.replace(/^Key/, "").replace(/^Digit/, "");
  if (!parts.length && !/^F\d+$/.test(key)) return null; // plain keys would break typing
  return [...parts, key].join("+");
}

/** Shows a shortcut readably: "CmdOrCtrl+Shift+K" → "⌘⇧K" on macOS, "Ctrl+Shift+K" elsewhere. */
function prettyShortcut(s) {
  if (!s) return "";
  if (!IS_MAC) return s.replace("CmdOrCtrl", "Ctrl");
  const map = { CmdOrCtrl: "⌘", Control: "⌃", Alt: "⌥", Shift: "⇧", Super: "⌘", Space: "Space" };
  return s.split("+").map((p) => map[p] ?? p).join("");
}

/** A field that records a shortcut when focused. `onChange(null)` clears it. */
function shortcutInput(value, onChange, placeholder = "Click to record") {
  const input = h("input", {
    class: "text-input shortcut",
    readOnly: true,
    value: prettyShortcut(value),
    placeholder,
    onkeydown: (e) => {
      e.preventDefault();
      if (e.key === "Backspace" || e.key === "Delete") {
        input.value = "";
        onChange(null);
        return;
      }
      if (e.key === "Escape") return input.blur();
      const s = shortcutFromEvent(e);
      if (!s) return;
      input.value = prettyShortcut(s);
      onChange(s);
      input.blur();
    },
  });
  return h("div", { class: "shortcut-field" }, input,
    h("button", { class: "icon-btn", title: "Clear Shortcut", "aria-label": "Clear shortcut", onclick: () => { input.value = ""; onChange(null); } }, icon("close")));
}

/** Chip list editor for short strings (abbreviations, tags, app names). */
function chipsInput(values, { placeholder, validate, onChange, mono = false }) {
  const wrap = h("div", { class: "chips-input" });
  const error = h("div", { class: "field-error", hidden: true });
  const draw = () => {
    const input = h("input", {
      class: mono ? "code" : "",
      placeholder: values.length ? "" : placeholder,
      spellcheck: false,
      onkeydown: (e) => {
        if ((e.key === "Enter" || e.key === "," || e.key === " ") && input.value.trim()) {
          e.preventDefault();
          add(input.value.trim());
        } else if (e.key === "Backspace" && !input.value && values.length) {
          values.pop();
          onChange([...values]);
          draw();
        }
      },
      onblur: () => input.value.trim() && add(input.value.trim()),
    });
    fill(wrap, 
      ...values.map((v, i) =>
        h("span", { class: `chip-item${mono ? " code" : ""}` }, v,
          h("button", { title: "Remove", "aria-label": `Remove ${v}`, onclick: () => { values.splice(i, 1); onChange([...values]); draw(); } }, "×"))),
      input,
    );
    return input;
  };
  const add = (v) => {
    const err = validate ? validate(v, values) : null;
    error.hidden = !err;
    error.textContent = err || "";
    if (err) return;
    values.push(v);
    onChange([...values]);
    draw().focus();
  };
  draw();
  wrap.addEventListener("click", (e) => e.target === wrap && wrap.querySelector("input").focus());
  return h("div", {}, wrap, error);
}

/** Simple modal; resolves with the value passed to `close`, or null on cancel. */
function modal(title, buildBody) {
  return new Promise((resolve) => {
    const close = (value) => {
      overlay.remove();
      resolve(value);
    };
    const overlay = h("div", { class: "overlay", onclick: (e) => e.target === overlay && close(null) },
      h("div", { class: "modal" }, h("h2", {}, title), buildBody(close)));
    document.addEventListener("keydown", function esc(e) {
      if (e.key === "Escape") {
        document.removeEventListener("keydown", esc);
        if (overlay.isConnected) close(null);
      }
    });
    document.body.append(overlay);
    overlay.querySelector("input, textarea, select, button")?.focus();
  });
}

/** Asks for a password (twice when `confirm`). */
function askPassword(title, confirm = false) {
  return modal(title, (close) => {
    const pw = h("input", { type: "password", class: "text-input", placeholder: "Password" });
    const pw2 = confirm ? h("input", { type: "password", class: "text-input", placeholder: "Repeat password" }) : null;
    const err = h("div", { class: "field-error", hidden: true });
    const submit = () => {
      if (!pw.value) return;
      if (pw2 && pw.value !== pw2.value) {
        err.hidden = false;
        err.textContent = "The passwords don’t match.";
        return;
      }
      close(pw.value);
    };
    for (const i of [pw, pw2]) i?.addEventListener("keydown", (e) => e.key === "Enter" && submit());
    return h("div", { class: "modal-body" }, pw, pw2, err,
      h("div", { class: "modal-actions" }, h("button", { class: "btn", onclick: () => close(null) }, "Cancel"),
        h("button", { class: "btn primary", onclick: submit }, "OK")));
  });
}
