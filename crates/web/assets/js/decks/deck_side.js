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
    byId("deck_side__speakers").replaceChildren(
      ...view.renderers.map((r) => {
        return el("li", { className: r.active ? "is_active" : "" }, speakerButton(r, "module_speaker_row"), settingsRow(r));
      }),
    );
    byId("deck_library__pick_list").replaceChildren(...view.renderers.map((r) => speakerButton(r, "")));
    if (settingsFor !== null) drawSettings();
  }
  // no speaker is in use: the page asks for one, as soon as there is one to pick
  const ask = !active && view.renderers.length > 0;
  byId("deck_library__pick").hidden = !ask;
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
