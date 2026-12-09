// The speakers in the side bar.
"use strict";

function drawSpeakers() {
  const active = view.renderers.find((r) => r.active);
  let status = "";
  if (view.search === "connecting") status = `Connecting to ${view.connecting_to}...`;
  else if (view.search !== "idle") status = "Searching for speakers...";
  else if (!view.renderers.length) status = "No speakers found";
  byId("search-status").textContent = status;

  const key = JSON.stringify([view.renderers, view.search]);
  if (key !== speakersKey) {
    speakersKey = key;
    byId("speakers").replaceChildren(
      ...view.renderers.map((r) => {
        return el("li", { className: r.active ? "active" : "" }, speakerButton(r, "speaker"), limitPicker(r));
      }),
    );
    byId("pick-list").replaceChildren(...view.renderers.map((r) => speakerButton(r, "")));
    if (ceilingFor !== null) drawCeiling();
  }
  // no speaker is in use: the page asks for one, as soon as there is one to pick
  const ask = !active && view.renderers.length > 0;
  byId("pick").hidden = !ask;
}

// The best format a speaker is sent, under its name, and the button that opens the choice. "Auto" is the best there
// is: a speaker that closes a stream it was sent is found out and sent less from then on, and that shows here too,
// because otherwise the page only shows that every station is "Resampled" and not why.
function limitPicker(renderer) {
  const open = el("button", {
    type: "button",
    className: "btn-frost sm",
    title: "Choose the best format sent to this speaker",
    attrs: { "aria-haspopup": "dialog", "aria-label": `Ceiling for ${renderer.name}` },
    on: { click: () => openCeiling(renderer.index) },
  });
  open.innerHTML = '<svg><use href="#i-quality"/></svg>';
  return el(
    "div",
    { className: `limit${renderer.limit ? " set" : ""}` },
    el("span", { className: "limit-text" }, el("span", { textContent: "Ceiling" }), el("b", { textContent: renderer.limit || "Auto" })),
    open,
  );
}

// ---- the ceiling sheet ----

let ceilingFor = null;

function openCeiling(index) {
  ceilingFor = index;
  drawCeiling();
  byId("ceiling").hidden = false;
  byId("ceiling-scrim").hidden = false;
  byId("ceiling-chips").querySelector("[aria-pressed=true]")?.focus();
}

function closeCeiling() {
  ceilingFor = null;
  byId("ceiling").hidden = true;
  byId("ceiling-scrim").hidden = true;
}

function drawCeiling() {
  const renderer = view.renderers.find((r) => r.index === ceilingFor);
  if (!renderer) return closeCeiling();
  const formats = view.formats;
  // what was found may lie between the steps: it is offered as it is, so that it can be seen
  const found = renderer.limit && !formats.slice(1).includes(renderer.limit) ? [renderer.limit] : [];
  // a format is two lines in its chip: the depth, and the rate under it
  const two = (f) => f.split(" / ");
  const options = [
    ["auto", "Auto", formats[0]],
    ...formats.slice(1).map((f, i) => [String(i + 1), ...two(f)]),
    ...found.map((f) => [f, ...two(f)]),
  ];
  byId("ceiling-title").textContent = `Ceiling · ${renderer.name}`;
  byId("ceiling-note").textContent =
    "The best format sent to this speaker, from the next station on. Auto sends the best there is, and less to a speaker that does not take it.";
  const current = renderer.limit || "auto";
  byId("ceiling-chips").replaceChildren(
    ...options.map(([value, label, extra]) =>
      chip(label, value === "auto" ? current === "auto" : current === `${label} / ${extra}`, () => chooseCeiling(renderer, value), extra),
    ),
  );
}

function chooseCeiling(renderer, value) {
  send(`/api/renderers/${renderer.index}/limit/${value}`);
  closeCeiling();
}

function speakerButton(renderer, className) {
  const button = el("button", { type: "button", className: `${className}${renderer.active ? " active" : ""}`.trim() });
  if (className) {
    const where = [renderer.model, renderer.address].filter(Boolean).join(" · ");
    button.append(
      el(
        "span",
        { className: "who" },
        el("span", { className: "dot" }),
        el("span", { className: "names" }, el("b", { textContent: renderer.name }), el("small", { textContent: where })),
      ),
    );
  } else {
    button.textContent = renderer.name;
  }
  button.addEventListener("click", () => {
    closeSide();
    send(`/api/renderers/${renderer.index}`);
  });
  return button;
}
