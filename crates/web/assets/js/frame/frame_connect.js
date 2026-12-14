// The connection to the server: the events it sends, and what is drawn from them.

function connect() {
  const events = new EventSource("/api/events");
  events.onmessage = (message) => {
    document.body.classList.remove("is_offline");
    draw(JSON.parse(message.data));
  };
  events.onerror = () => {
    byId("deck_side__search_status").textContent = "Reconnecting to the server...";
    // the server cannot be reached: the player is not shown as if it were current, and the controls are off (E4)
    document.body.classList.add("is_offline");
    byId("deck_player__state").textContent = "Connection lost";
    for (const button of document.querySelectorAll("#deck_player button")) button.disabled = true;
    // a notice that comes while the connection was lost is not shown when it returns (E8)
    skipNotice = true;
  };
}

function draw(next) {
  view = next;
  document.body.classList.toggle("is_playing", view.now.state === "playing" && view.now.phase === "state");
  drawSpeakers();
  drawPlayer();
  if (skipNotice) {
    // the first state after the page opened or the connection returned: its notice is old news (E8)
    skipNotice = false;
    lastNotice = view.notice ? view.notice.id : lastNotice;
  }
  if (view.notice && view.notice.id !== lastNotice) {
    lastNotice = view.notice.id;
    // a notice about a press is for the interface that pressed; a failure is for all (M4)
    if (!view.notice.to || view.notice.to === clientId) showNotice(view.notice);
  }
  byId("deck_side__check_progress").textContent = view.checking ? `${view.checking[0]}/${view.checking[1]}` : "";
  byId("deck_side__check_all").disabled = !!view.checking;
  if (view.stations_rev !== stationsRev) {
    stationsRev = view.stations_rev;
    loadFeatured();
    loadStations();
  } else {
    markPlaying();
  }
  // a station that was removed from the list for good is no longer selected (A8)
  if (view.removed && view.removed.id !== lastRemoved) {
    lastRemoved = view.removed.id;
    if (selectedUrl && view.removed.urls.includes(selectedUrl)) {
      selectedUrl = null;
      markPlaying();
    }
  }
  if (view.selected && view.selected.id !== lastCue) {
    lastCue = view.selected.id;
    // the player chose this station by itself: it is shown, whatever the search
    byId("deck_head__search_input").value = "";
    loadStations(view.selected.index);
  }
}
