// The library: the stations as a list or a grid, and their layout.

/** Shows a layout. Only a choice made by the user is remembered, not the default for the screen. */
function setLayout(next, remember = true) {
  layout = next;
  if (remember) localStorage.setItem("layout", layout);
  byId("deck_library__view_grid").setAttribute("aria-pressed", String(layout === "grid"));
  byId("deck_library__view_list").setAttribute("aria-pressed", String(layout === "list"));
  byId("deck_library__grid").className = `deck_library__grid${layout === "list" ? " as_list" : ""}`;
  for (const station of byId("deck_library__grid").children) station.classList.toggle("as_row", layout === "list");
  byId("deck_library__list_head").hidden = layout !== "list";
  byId("deck_library__list_sentinel").hidden = layout !== "list";
}

/** Fetches the stations the search lets through; `show` is the index of one to bring into view. */
async function loadStations(show) {
  const filter = byId("deck_head__search_input").value;
  try {
    const order = sort ? `&sort=${sort.by}&dir=${sort.dir}` : "";
    const kinds = types.length ? `&types=${encodeURIComponent(types.join(","))}` : "";
    const response = await fetch(`/api/stations?filter=${encodeURIComponent(filter)}${order}${kinds}`);
    stationsError = response.ok ? null : `the server answered ${response.status}`;
    stations = response.ok ? await response.json() : [];
  } catch (error) {
    stationsError = error.message || "no answer";
    stations = [];
  }
  // a list that cannot be loaded is an empty notice that says why, with a retry (S4)
  stationsLoading = false;
  await drawStations();
  if (stationsError) return;
  if (show != null) {
    const card = document.querySelector(`.module_station_card[data-index="${show}"]`);
    if (card) card.scrollIntoView({ block: "center", behavior: "smooth" });
  }
}

/** How many cards are made at once: a long list is built over several frames, so the page answers in between. */
const CARD_CHUNK = 12;

let drawn = 0;

/** Draws the cards; the first chunk at once, the rest a chunk per frame. Resolves when all are there. */
function drawStations() {
  const grid = byId("deck_library__grid");
  const round = ++drawn;
  const on = { row: layout === "list", play: playStation, select: selectStation };
  grid.replaceChildren(...stations.slice(0, CARD_CHUNK).map((s) => card(s, on)));
  byId("deck_library__count").textContent = `${stations.length} station${stations.length === 1 ? "" : "s"}`;
  drawSheet();
  byId("deck_side__stations_count").textContent = String(stations.length);
  byId("deck_library__empty").hidden = stations.length > 0;
  byId("deck_library__empty_text").textContent = stationsError ? `The station list could not be loaded: ${stationsError}.` : "No station matches your search.";
  byId("deck_library__retry").hidden = !stationsError;
  markPlaying();
  return new Promise((done) => {
    let next = CARD_CHUNK;
    const more = () => {
      // a newer list has been drawn since: this one is dropped
      if (round !== drawn) return done();
      if (next >= stations.length) return done();
      grid.append(...stations.slice(next, next + CARD_CHUNK).map((s) => card(s, on)));
      next += CARD_CHUNK;
      markPlaying();
      requestAnimationFrame(more);
    };
    requestAnimationFrame(more);
  });
}

/** A press of a station's play button: it is selected and current (A3); with no active speaker nothing changes (A2a). */
function playStation(station) {
  if (view && view.renderers.some((r) => r.active) && !(view.now.phase === "loading" || view.now.next)) selectStation(station);
  send(`/api/play/${station.index}`);
}

/** A click on a station only selects it, in this interface: the player does not change (A1). */
function selectStation(station) {
  selectedUrl = station.url;
  markPlaying();
}

function markPlaying() {
  const url = view ? view.playing_url : null;
  // one card is highlighted: the station the player shows. A selection counts only when the player shows it, that is
  // while nothing plays; then it takes the place of the station the player had (A1)
  const chosen = view ? restingSelection() : null;
  const selected = chosen ? chosen.url : null;
  const picked = view && !chosen ? view.picked_url : null;
  const down = view ? view.down_urls : [];
  for (const element of byId("deck_library__grid").children) {
    element.classList.toggle("is_playing", !!url && element.dataset.url === url);
    element.classList.toggle("is_picked", !!picked && element.dataset.url === picked);
    element.classList.toggle("is_selected", !!selected && element.dataset.url === selected);
    element.classList.toggle("is_down", down.includes(element.dataset.url));
  }
  markLoading();
  // while nothing plays the player shows the selected station (A1)
  if (view) drawPlayer();
}

/** A click on the station icon of the player (A9): the list scrolls to the current station and selects it; when a
 * search or filter hides it, nothing changes and the notice N6 says so (on this interface only). */
function showCurrentStation() {
  const name = view && view.now.title;
  if (!name) return;
  const known = view.playing_url || view.picked_url;
  const station = stations.find((s) => (known ? s.url === known : s.name === name));
  if (!station) {
    showNotice({ id: -1, text: `${name} is hidden by the search or filter` });
    return;
  }
  selectedUrl = station.url;
  markPlaying();
  // the cards are drawn a chunk per frame: wait for this one for a moment
  let tries = 0;
  const scroll = () => {
    const card = document.querySelector(`.module_station_card[data-url="${CSS.escape(station.url)}"]`);
    if (card) card.scrollIntoView({ block: "center", behavior: "smooth" });
    else if (++tries < 60) requestAnimationFrame(scroll);
  };
  scroll();
}

/** The station that loads, and how full its buffer is (in percent; none when it is not known). */
function loadingNow() {
  if (!view) return null;
  const now = view.now;
  // a station that loads behind the one that plays
  if (now.next) return { name: now.next.name, percent: now.next.buffer, playsIn: now.next.plays_in };
  // a station that was just asked for, with nothing playing yet: the renderer has no state to show
  if (now.phase === "loading" && !now.state && now.title) return { name: now.title, percent: now.buffer };
  return null;
}

/** Marks the card of the station that loads, and lets the ring of the one that has stopped loading finish. */
function markLoading() {
  const loading = loadingNow();
  for (const card of byId("deck_library__grid").children) {
    if (loading && card.dataset.name === loading.name) {
      const waiting = card.classList.contains("is_finishing") && !card.classList.contains("is_fading");
      if (!card.classList.contains("is_loading") && !waiting) restartRing(card);
      clearTimeout(card.ringTimer);
      card.classList.remove("is_finishing", "is_fading");
      card.classList.add("is_loading");
      setRing(card, loading);
    } else if (card.classList.contains("is_loading")) {
      endLoading(card);
    } else if (card.classList.contains("is_finishing") && !card.classList.contains("is_fading") && card.classList.contains("is_playing")) {
      completeRing(card);
    }
  }
}

/** A click on a column goes best first (A to Z for text), then the other way, then back to the order of the playlist. */
function sortBy(column) {
  // the best comes first: the highest quality and bit rate lead, names and formats start at A
  const first = column === "quality" || column === "bitrate" ? "desc" : "asc";
  const other = first === "asc" ? "desc" : "asc";
  if (!sort || sort.by !== column) sort = { by: column, dir: first };
  else if (sort.dir === first) sort = { by: column, dir: other };
  else sort = null;
  if (sort) localStorage.setItem("sort", JSON.stringify(sort));
  else localStorage.removeItem("sort");
  markSort(byId("deck_library__list_head"), sort);
  drawSheet();
  loadStations();
}
