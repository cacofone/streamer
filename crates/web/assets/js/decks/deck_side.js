// The side bar: the speakers, and the drawer on small screens.

function drawSpeakers() {
  const active = view.renderers.find((r) => r.active);
  let status = "";
  if (view.search === "connecting") status = `Connecting to ${view.connecting_to}...`;
  else if (view.search !== "idle") status = "Searching...";
  else if (!view.renderers.length) status = "No speakers found";
  // the state of the search is said by the refresh row itself, so nothing appears and nothing moves
  byId("deck_side__search_status").textContent = status || "Refresh speakers";
  byId("deck_side__refresh_speakers").disabled = view.search !== "idle";

  const key = JSON.stringify([view.renderers, view.search]);
  if (key !== speakersKey) {
    speakersKey = key;
    const on = { selected: selectedSpeaker, select: selectSpeaker, load: loadSpeaker, settings: openSettings, formats: view.formats };
    byId("deck_side__speakers").replaceChildren(...speakerRows(view.renderers, on));
    byId("deck_library__pick_list").replaceChildren(...sortedByName(view.renderers).map((r) => chip(r.name, false, () => loadSpeaker(r))));
    if (settingsFor !== null) drawSettings();
    if (speakersOpen()) drawSpeakerList();
  }
  syncSpeakerSelection(byId("deck_side__speakers"), selectedSpeaker);
  // no speaker is in use: the page asks for one, as soon as there is one to pick
  byId("deck_library__pick").hidden = Boolean(active) || view.renderers.length === 0;
}

/** In the side list a click only selects the speaker: its details open, nothing is loaded (B1). */
function selectSpeaker(renderer) {
  selectedSpeaker = selectedSpeaker === renderer.name ? null : renderer.name;
  drawSpeakers();
}

function loadSpeaker(renderer) {
  closeSide();
  send(`/api/renderers/${renderer.index}`);
}

function openSide() {
  byId("deck_side").classList.add("is_open");
  byId("frame_shell__side_scrim").hidden = false;
  // the list is what has been found; one more search runs while it is open
  send("/api/renderers/list");
}

function closeSide() {
  byId("deck_side").classList.remove("is_open");
  byId("frame_shell__side_scrim").hidden = true;
}
