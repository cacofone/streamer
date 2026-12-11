// The playback and quality choices of one speaker.

// What a speaker is set to, under its name, and the button that opens the settings. Quality is for the relay only: a
// speaker that is given the station itself is sent no format. "Auto" is the best there is, and 16-bit/44.1 kHz for a
// speaker that does not play it; what was found shows here too, because otherwise the page only shows that every
// station is "Resampled" and not why.
function settingsSummary(renderer) {
  if (renderer.playback === "direct") return "Direct";
  if (renderer.quality !== null) return `Relay · ${view.formats[renderer.quality]}`;
  return renderer.learned ? `Relay · Auto (${renderer.learned})` : "Relay · Auto";
}

function settingsRow(renderer) {
  const open = el("button", {
    type: "button",
    className: "part_button_frost as_small",
    title: "Settings of this speaker",
    attrs: { "aria-haspopup": "dialog", "aria-label": `Settings for ${renderer.name}` },
    on: { click: () => openSettings(renderer.index) },
  });
  open.innerHTML = '<svg><use href="#icon_gear"/></svg>';
  const set = renderer.playback === "direct" || renderer.quality !== null || renderer.learned;
  return el(
    "div",
    { className: `module_playback_limit${set ? " is_set" : ""}` },
    el("span", { className: "module_playback_limit__text" }, el("span", { textContent: "Playback" }), el("b", { textContent: settingsSummary(renderer) })),
    open,
  );
}

function choosePlayback(renderer, mode) {
  send(`/api/renderers/${renderer.index}/playback/${mode}`);
}

function chooseQuality(renderer, value) {
  send(`/api/renderers/${renderer.index}/quality/${value}`);
}
