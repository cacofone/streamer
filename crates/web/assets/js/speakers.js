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
        return el("li", {}, speakerButton(r, "speaker"), limitPicker(r));
      }),
    );
    byId("pick-list").replaceChildren(...view.renderers.map((r) => speakerButton(r, "")));
  }
  // no speaker is in use: the page asks for one, as soon as there is one to pick
  const ask = !active && view.renderers.length > 0;
  byId("pick").hidden = !ask;
}

// The best format a speaker is sent. "Auto" is the best there is: a speaker that closes a stream it was sent is
// found out and sent less from then on, and that shows here too, because otherwise the page only shows that every
// station is "Resampled" and not why. A choice counts from the next station on.
function limitPicker(renderer) {
  const formats = view.formats;
  // what was found may lie between the steps: it is shown as it is
  const found = renderer.limit && !formats.slice(1).includes(renderer.limit) ? [renderer.limit] : [];
  const options = [["auto", `Auto (${formats[0]})`], ...formats.slice(1).map((f, i) => [String(i + 1), f]), ...found.map((f) => [f, f])];
  const select = el(
    "select",
    { title: "The best format sent to this speaker, from the next station on", on: { change: () => send(`/api/renderers/${renderer.index}/limit/${select.value}`) } },
    ...options.map(([value, text]) => el("option", { value, textContent: text })),
  );
  select.value = renderer.limit ? (formats.indexOf(renderer.limit) > 0 ? String(formats.indexOf(renderer.limit)) : renderer.limit) : "auto";
  return el("label", { className: `limit${renderer.limit ? " set" : ""}` }, el("span", { textContent: "Max" }), select);
}

function speakerButton(renderer, className) {
  const button = el("button", { type: "button", className: `${className}${renderer.active ? " active" : ""}`.trim() });
  if (className) {
    const where = [renderer.model, renderer.address].filter(Boolean).join(" · ");
    button.append(
      el("span", { className: "dot" }),
      el("span", { className: "names" }, el("b", { textContent: renderer.name }), el("small", { textContent: where })),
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
