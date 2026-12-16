// A speaker of the side bar and of the player.

/** The name of a speaker. With `pick` (the player) a touch picks it and a missing speaker says so under its name; without (the side bar) a click selects it. */
function speakerButton(renderer, pick) {
  const names = el("span", { className: "module_speaker_row__names", title: renderer.model || "" }, el("b", { textContent: renderer.name }));
  if (pick && renderer.not_found) names.append(el("small", { textContent: "Not found" }));
  const button = el("button", { type: "button", className: `module_speaker_row${renderer.active ? " is_active" : ""}` });
  button.disabled = Boolean(pick) && renderer.not_found;
  button.append(el("span", { className: "module_speaker_row__who" }, el("span", { className: "module_speaker_row__dot" }), names));

  button.addEventListener("click", () => {
    // in the side list a click only selects the speaker: its details open, nothing is loaded (B1)
    if (pick) return pick(renderer);
    selectedSpeaker = selectedSpeaker === renderer.name ? null : renderer.name;
    drawSpeakers();
  });
  return button;
}

function loadSpeaker(renderer) {
  closeSide();
  send(`/api/renderers/${renderer.index}`);
}

/** The load button of a speaker: `|>`, and a frosted one for the speaker that is loaded (R6). */
function loadButton(renderer) {
  const active = renderer.active;
  const button = el("button", {
    type: "button",
    className: `part_button as_small module_speaker_row__load${active ? " is_active" : ""}`,
    title: active ? `${renderer.name} is the active speaker` : `Load ${renderer.name}`,
    attrs: { "aria-label": active ? `${renderer.name} is active` : `Load ${renderer.name}` },
    innerHTML: `<svg><use href="#icon_load"/></svg>`,
  });
  button.disabled = active || renderer.not_found;
  button.addEventListener("click", () => loadSpeaker(renderer));
  return button;
}

/** What is said of a speaker that is selected or active: only that it was not found; null when there is nothing to say. */
function speakerDetails(renderer) {
  // the model and the address are not shown: the name and the settings are enough; only a missing speaker says so
  if (!renderer.not_found) return null;
  return el("div", { className: "module_speaker_row__details" }, el("span", { textContent: "Not found" }));
}
