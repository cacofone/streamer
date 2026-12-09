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
        return el("li", {}, speakerButton(r, "speaker"), ...(r.limit ? [limitNote(r)] : []));
      }),
    );
    byId("pick-list").replaceChildren(...view.renderers.map((r) => speakerButton(r, "")));
  }
  // no speaker is in use: the page asks for one, as soon as there is one to pick
  const ask = !active && view.renderers.length > 0;
  byId("pick").hidden = !ask;
}

// A speaker that closed a stream it was sent is sent less from then on. It is said here, with the way back, because
// otherwise the page only shows that every station is "Resampled" and not why.
function limitNote(renderer) {
  const reset = el("button", {
    type: "button",
    textContent: "Reset",
    title: "Send the best format again from the next station on",
    on: { click: () => send(`/api/renderers/${renderer.index}/limit/reset`) },
  });
  return el("div", { className: "limit" }, el("span", { textContent: `Max ${renderer.limit}` }), reset);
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
