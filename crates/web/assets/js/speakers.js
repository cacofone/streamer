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
        const item = document.createElement("li");
        item.append(speakerButton(r, "speaker"));
        return item;
      }),
    );
    byId("pick-list").replaceChildren(...view.renderers.map((r) => speakerButton(r, "")));
  }
  // no speaker is in use: the page asks for one, as soon as there is one to pick
  const ask = !active && view.renderers.length > 0;
  byId("pick").hidden = !ask;
}

function speakerButton(renderer, className) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = `${className}${renderer.active ? " active" : ""}`.trim();
  if (className) {
    const dot = document.createElement("span");
    dot.className = "dot";
    const names = document.createElement("span");
    names.className = "names";
    const name = document.createElement("b");
    name.textContent = renderer.name;
    const where = document.createElement("small");
    where.textContent = [renderer.model, renderer.address].filter(Boolean).join(" · ");
    names.append(name, where);
    button.append(dot, names);
  } else {
    button.textContent = renderer.name;
  }
  button.addEventListener("click", () => {
    closeSide();
    send(`/api/renderers/${renderer.index}`);
  });
  return button;
}
