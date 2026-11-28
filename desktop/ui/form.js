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
      control = h("textarea", { class: "text-input", rows: 1, value: f.default, style: "height:auto;min-height:34px;padding-top:7px;resize:vertical" });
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
  requestAnimationFrame(() => $("#form").querySelector("input, textarea, select")?.focus());
}

listen("form-open", (e) => build(e.payload));
invoke("take_popup_payload", { label: "form" }).then((payload) => payload && build(payload));
