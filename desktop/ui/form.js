// Fill-in form shown before inserting a snippet with {input:…}, {choice:…} and similar fields.
"use strict";

let answered = false;

function submit(values) {
  if (answered) return;
  answered = true;
  invoke("form_submit", { values });
}

function build({ label, fields }) {
  answered = false;
  const readers = [];
  const controls = fields.map((f) => {
    let control;
    if (f.kind === "choice") {
      control = h("select", {}, f.options.map((o) => h("option", { value: o, selected: o === f.default }, o)));
      readers.push(() => [f.name, control.value]);
    } else if (f.kind === "multi") {
      const boxes = f.options.map((o) => h("input", { type: "checkbox", value: o }));
      control = h("div", { class: "checks" }, boxes.map((b) => h("label", { class: "inline" }, b, b.value)));
      readers.push(() => [f.name, boxes.filter((b) => b.checked).map((b) => b.value).join(",")]);
    } else if (f.kind === "date") {
      control = h("input", { type: "date", class: "text-input", value: f.default || new Date().toISOString().slice(0, 10) });
      readers.push(() => [f.name, control.value]);
    } else if (f.kind === "number") {
      control = h("input", { type: "number", class: "text-input", value: f.default, step: "any" });
      readers.push(() => [f.name, control.value]);
    } else {
      control = h("input", { type: "text", class: "text-input", value: f.default });
      readers.push(() => [f.name, control.value]);
    }
    return h("label", { class: "form-field" }, h("span", {}, f.name), control);
  });
  const done = () => submit(Object.fromEntries(readers.map((r) => r())));
  fill($("#form"), 
    h("h2", {}, label || "Fill In Snippet"),
    ...controls,
    h("div", { class: "modal-actions" },
      h("button", { class: "btn", onclick: () => submit(null) }, "Cancel"),
      h("button", { class: "btn primary", onclick: done }, "Insert")),
  );
  $("#form").onkeydown = (e) => {
    if (e.key === "Escape") submit(null);
    else if (e.key === "Enter" && (e.metaKey || e.ctrlKey || e.target.tagName !== "TEXTAREA")) { e.preventDefault(); done(); }
  };
  requestAnimationFrame(() => {
    $("#form").querySelector("input, textarea, select")?.focus();
    fitWindow();
  });
}

listen("form-open", (e) => build(e.payload));
invoke("take_popup_payload", { label: "form" }).then((payload) => payload && build(payload));

const FORM_WIDTH = 480;
const FORM_MAX_HEIGHT = 720;

/** Sizes the form window to its fields instead of leaving empty space below them. */
function fitWindow() {
  const { getCurrentWindow } = window.__TAURI__.window;
  const { LogicalSize } = window.__TAURI__.dpi;
  const FORM_BOTTOM_PADDING = 24;
  const bottom = $("#form").getBoundingClientRect().bottom;
  const height = Math.min(FORM_MAX_HEIGHT, Math.ceil(bottom + FORM_BOTTOM_PADDING));
  getCurrentWindow().setSize(new LogicalSize(FORM_WIDTH, height)).catch(() => {});
}
