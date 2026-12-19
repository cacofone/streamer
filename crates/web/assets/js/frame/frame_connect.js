// The connection to the server: the events it sends, and what is drawn from them.

let eventSource;

/** The featured station in the head, and its colour in the glow behind the page. */
function drawFeatured() {
  drawHero(byId("deck_head__hero"), featured);
  if (featured) byId("frame_glow").style.setProperty("--hue", hue(featured.name));
}

function connect() {
  eventSource?.close();
  // the first state of a new connection is old news for a notice (E8)
  skipNotice = true;
  const events = (eventSource = new EventSource("/api/events"));
  events.onmessage = (message) => {
    draw(JSON.parse(message.data));
  };
  // the browser connects again by itself; a notice that comes while the connection was lost is not shown when it returns (E8)
  events.onerror = () => {
    skipNotice = true;
  };
}

// a page nobody sees is not drawn: the latest state is drawn once when it is seen again, and a notice meanwhile is old news (E8)
document.addEventListener("visibilitychange", () => view && draw(view));

function draw(next) {
  view = next;
  if (document.hidden) return void (skipNotice = true);
  document.body.classList.toggle("is_playing", view.now.state === "playing" && view.now.phase === "state");
  drawSpeakers();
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
    loadStations();
  }
  // the cards and the player, once
  markPlaying();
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
