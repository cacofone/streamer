// The settings sheet of one speaker.

// ---- the settings sheet ----
let settingsFor = null;

function openSettings(index) {
  settingsFor = index;
  drawSettings();
  byId("deck_settings_sheet").hidden = false;
  byId("frame_shell__settings_scrim").hidden = false;
  byId("deck_settings_sheet__playback_chips").querySelector("[aria-pressed=true]")?.focus();
}

function closeSettings() {
  settingsFor = null;
  byId("deck_settings_sheet").hidden = true;
  byId("frame_shell__settings_scrim").hidden = true;
}

function drawSettings() {
  const renderer = view.renderers.find((r) => r.index === settingsFor);
  if (!renderer) return closeSettings();
  byId("deck_settings_sheet__title").textContent = `Settings · ${renderer.name}`;
  byId("deck_settings_sheet__about").textContent = [renderer.model, renderer.address].filter(Boolean).join(" · ");
  // a card of this computer is always played through Streamer: there is nothing to choose
  for (const id of ["title", "chips", "note"]) byId(`deck_settings_sheet__playback_${id}`).hidden = renderer.local;
  byId("deck_settings_sheet__playback_chips").replaceChildren(
    chip("Relay", renderer.playback === "relay", () => choosePlayback(renderer, "relay"), "Via Streamer"),
    chip("Direct", renderer.playback === "direct", () => choosePlayback(renderer, "direct"), "Speaker fetches"),
  );
  byId("deck_settings_sheet__playback_note").textContent =
    renderer.playback === "direct"
      ? "The speaker is given the station's own address and fetches it itself, so this computer need not keep running. If it will not play a station, set it to Relay."
      : "The stream goes through this computer as WAV, so any station plays and songs switch without a gap.";
  byId("deck_settings_sheet__quality_part").hidden = renderer.playback === "direct";
  // a format is two lines in its chip: the depth, and the rate under it
  const two = (f) => f.split(" / ");
  const options = [["auto", "Auto", "best"], ...view.formats.map((f, i) => [String(i), ...two(f)]).filter(([value]) => renderer.offered.includes(Number(value)))];
  const current = renderer.quality === null ? "auto" : String(renderer.quality);
  byId("deck_settings_sheet__quality_chips").replaceChildren(...options.map(([value, label, extra]) => chip(label, value === current, () => chooseQuality(renderer, value), extra)));
  byId("deck_settings_sheet__quality_note").textContent =
    renderer.quality === null
      ? "Auto sends the best format, and 16-bit/44.1 kHz to a speaker that does not play it. What works is remembered."
      : "This format is always sent. If the speaker will not play it, the start fails.";
  const forget = byId("deck_settings_sheet__forget_format");
  forget.hidden = !renderer.learned || renderer.quality !== null;
  forget.textContent = renderer.learned ? `Forget what was found (${renderer.learned})` : "Forget what was found";
  forget.onclick = () => send(`/api/renderers/${renderer.index}/forget`);
  // a speaker that is not found: the settings can be read, not changed (B10)
  for (const button of byId("deck_settings_sheet").querySelectorAll(".part_chip, #deck_settings_sheet__forget_format")) button.disabled = renderer.not_found;
}
