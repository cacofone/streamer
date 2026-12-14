// The library: the stations as a list or a grid, and their layout.

/** Shows a layout. Only a choice made by the user is remembered, not the default for the screen. */
function setLayout(next, remember = true) {
  layout = next;
  if (remember) localStorage.setItem("layout", layout);
  byId("deck_library__view_grid").setAttribute("aria-pressed", String(layout === "grid"));
  byId("deck_library__view_list").setAttribute("aria-pressed", String(layout === "list"));
  byId("deck_library__grid").className = `deck_library__grid${layout === "list" ? " as_list" : ""}`;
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
  grid.className = `deck_library__grid${layout === "list" ? " as_list" : ""}`;
  grid.replaceChildren(...stations.slice(0, CARD_CHUNK).map(card));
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
      grid.append(...stations.slice(next, next + CARD_CHUNK).map(card));
      next += CARD_CHUNK;
      markPlaying();
      requestAnimationFrame(more);
    };
    requestAnimationFrame(more);
  });
}

function markPlaying() {
  const url = view ? view.playing_url : null;
  const picked = view ? view.picked_url : null;
  const selected = selectedUrl;
  const down = view ? view.down_urls : [];
  for (const element of byId("deck_library__grid").children) {
    element.classList.toggle("is_playing", !!url && element.dataset.url === url);
    element.classList.toggle("is_picked", !!picked && element.dataset.url === picked);
    element.classList.toggle("is_selected", !!selected && element.dataset.url === selected);
    element.classList.toggle("is_down", down.includes(element.dataset.url));
  }
  markLoading();
  drawStationDetails();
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

/** The details of the station that is selected in this interface (A1); nothing else changes. */
function drawStationDetails() {
  const box = byId("deck_library__details");
  const station = selectedUrl ? stations.find((s) => s.url === selectedUrl) : null;
  box.hidden = !station;
  if (!station) return;
  const facts = [station.container, station.format ? spaced(station.format) : "", station.kbps ? `${station.kbps} kbps` : "", station.songs === "yes" ? "shows songs" : "", view && view.down_urls.includes(station.url) ? "Station is down" : ""].filter(Boolean);
  box.replaceChildren(
    el("b", { textContent: station.name }),
    el("span", { className: "util_muted", textContent: facts.join(" \u00b7 ") }),
    el("button", { type: "button", className: "part_button_frost as_small", attrs: { "aria-label": "Close details" }, innerHTML: '<svg><use href="#icon_x"/></svg>', on: { click: () => { selectedUrl = null; markPlaying(); } } }),
  );
}
