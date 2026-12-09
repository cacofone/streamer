// The connection to the server: the state arrives as events, and every one is drawn.
"use strict";

function connect() {
  const events = new EventSource("/api/events");
  events.onmessage = (message) => draw(JSON.parse(message.data));
  events.onerror = () => {
    byId("search-status").textContent = "Reconnecting to the server...";
  };
}

function draw(next) {
  view = next;
  document.body.classList.toggle("is-playing", view.now.state === "playing" && view.now.phase === "state");
  drawSpeakers();
  drawPlayer();
  if (view.notice && view.notice.id !== lastNotice) {
    lastNotice = view.notice.id;
    showNotice(view.notice);
  }
  byId("checking").textContent = view.checking ? `${view.checking[0]}/${view.checking[1]}` : "";
  byId("check-all").disabled = !!view.checking;
  byId("check-all-top").disabled = !!view.checking;
  byId("check-all-top").lastElementChild.textContent = view.checking
    ? `Checking ${view.checking[0]}/${view.checking[1]}`
    : "Check all streams";
  if (view.stations_rev !== stationsRev) {
    stationsRev = view.stations_rev;
    loadFeatured();
    loadStations();
  } else {
    markPlaying();
  }
  if (view.selected && view.selected.id !== lastCue) {
    lastCue = view.selected.id;
    // the player chose this station by itself: it is shown, whatever the search
    byId("filter").value = "";
    loadStations(view.selected.index);
  }
}
