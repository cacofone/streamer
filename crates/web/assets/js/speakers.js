// The speakers in the side bar.
"use strict";

function drawSpeakers() {
  const active = view.renderers.find((r) => r.active);
  let status = "";
  if (view.search === "connecting") status = `Connecting to ${view.connecting_to}...`;
  else if (view.search !== "idle") status = "Searching...";
  else if (!view.renderers.length) status = "No speakers found";
  // the state of the search is said by the refresh row itself, so nothing appears and nothing moves
  byId("search-status").textContent = status || "Refresh speakers";
  byId("refresh-speakers").disabled = view.search !== "idle";

  const key = JSON.stringify([view.renderers, view.search]);
  if (key !== speakersKey) {
    speakersKey = key;
    byId("speakers").replaceChildren(
      ...view.renderers.map((r) => {
        return el("li", { className: r.active ? "active" : "" }, speakerButton(r, "speaker"), settingsRow(r));
      }),
    );
    byId("pick-list").replaceChildren(...view.renderers.map((r) => speakerButton(r, "")));
    if (settingsFor !== null) drawSettings();
  }
  // no speaker is in use: the page asks for one, as soon as there is one to pick
  const ask = !active && view.renderers.length > 0;
  byId("pick").hidden = !ask;
}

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
    className: "btn-frost sm",
    title: "Settings of this speaker",
    attrs: { "aria-haspopup": "dialog", "aria-label": `Settings for ${renderer.name}` },
    on: { click: () => openSettings(renderer.index) },
  });
  open.innerHTML = '<svg><use href="#i-gear"/></svg>';
  const set = renderer.playback === "direct" || renderer.quality !== null || renderer.learned;
  return el(
    "div",
    { className: `limit${set ? " set" : ""}` },
    el("span", { className: "limit-text" }, el("span", { textContent: "Playback" }), el("b", { textContent: settingsSummary(renderer) })),
    open,
  );
}

// ---- the settings sheet ----

let settingsFor = null;

function openSettings(index) {
  settingsFor = index;
  drawSettings();
  byId("settings").hidden = false;
  byId("settings-scrim").hidden = false;
  byId("playback-chips").querySelector("[aria-pressed=true]")?.focus();
}

function closeSettings() {
  settingsFor = null;
  byId("settings").hidden = true;
  byId("settings-scrim").hidden = true;
}

function drawSettings() {
  const renderer = view.renderers.find((r) => r.index === settingsFor);
  if (!renderer) return closeSettings();
  byId("settings-title").textContent = `Settings · ${renderer.name}`;
  byId("settings-about").textContent = [renderer.model, renderer.address].filter(Boolean).join(" · ");
  byId("playback-chips").replaceChildren(
    chip("Relay", renderer.playback === "relay", () => choosePlayback(renderer, "relay"), "Via Streamer"),
    chip("Direct", renderer.playback === "direct", () => choosePlayback(renderer, "direct"), "Speaker fetches"),
  );
  byId("playback-note").textContent =
    renderer.playback === "direct"
      ? "The speaker is given the station's own address and fetches it itself, so this computer need not keep running. If it will not play a station, set it to Relay."
      : "The stream goes through this computer as WAV, so any station plays and songs switch without a gap.";
  byId("quality-part").hidden = renderer.playback === "direct";
  // a format is two lines in its chip: the depth, and the rate under it
  const two = (f) => f.split(" / ");
  const options = [["auto", "Auto", "best"], ...view.formats.map((f, i) => [String(i), ...two(f)])];
  const current = renderer.quality === null ? "auto" : String(renderer.quality);
  byId("quality-chips").replaceChildren(...options.map(([value, label, extra]) => chip(label, value === current, () => chooseQuality(renderer, value), extra)));
  byId("quality-note").textContent =
    renderer.quality === null
      ? "Auto sends the best format, and 16-bit/44.1 kHz to a speaker that does not play it. What works is remembered."
      : "This format is always sent. If the speaker will not play it, the start fails.";
  const forget = byId("forget-format");
  forget.hidden = !renderer.learned || renderer.quality !== null;
  forget.textContent = renderer.learned ? `Forget what was found (${renderer.learned})` : "";
  forget.onclick = () => send(`/api/renderers/${renderer.index}/forget`);
}

function choosePlayback(renderer, mode) {
  send(`/api/renderers/${renderer.index}/playback/${mode}`);
}

function chooseQuality(renderer, value) {
  send(`/api/renderers/${renderer.index}/quality/${value}`);
}

function speakerButton(renderer, className) {
  const button = el("button", { type: "button", className: `${className}${renderer.active ? " active" : ""}`.trim() });
  if (className) {
    const where = renderer.model || "";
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
