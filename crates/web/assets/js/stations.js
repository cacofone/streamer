// The stations: the featured one, the list or the grid, the cards and the logos.
"use strict";

/** Fetches the stations the search lets through; `show` is the index of one to bring into view. */
async function loadStations(show) {
  const filter = byId("deck_head__search_input").value;
  try {
    const order = sort ? `&sort=${sort.by}&dir=${sort.dir}` : "";
    const kinds = types.length ? `&types=${encodeURIComponent(types.join(","))}` : "";
    const response = await fetch(`/api/stations?filter=${encodeURIComponent(filter)}${order}${kinds}`);
    stations = await response.json();
  } catch {
    return;
  }
  await drawStations();
  if (show != null) {
    const card = document.querySelector(`.module_station_card[data-index="${show}"]`);
    if (card) card.scrollIntoView({ block: "center", behavior: "smooth" });
  }
}

/** Fetches the station to feature. */
async function loadFeatured() {
  try {
    const response = await fetch("/api/featured");
    featured = await response.json();
    drawHero();
  } catch {
    // the page is drawn again at the next change
  }
}

function drawHero() {
  const hero = byId("deck_head__hero");
  hero.classList.remove("is_pending");
  hero.hidden = !featured;
  if (!featured) return;
  byId("deck_head__hero_eyebrow").textContent = featured.hi_res ? "Featured Hi-Res Stream" : "Featured Stream";
  byId("deck_head__hero_title").textContent = featured.name;
  byId("deck_head__hero_sub").textContent = [spaced(featured.format), featured.container].filter(Boolean).join(" · ");
  setArt(byId("deck_head__hero_art"), featured.name, featured.logo);
  byId("frame_glow").style.setProperty("--hue", hue(featured.name));
}

function hue(text) {
  let hash = 0;
  for (const ch of text) hash = (hash * 31 + ch.codePointAt(0)) % 360;
  return hash;
}

function initials(name) {
  const words = name.replace(/[|·–-]/g, " ").split(/\s+/).filter(Boolean);
  return (words.length > 1 ? words[0][0] + words[1][0] : (words[0] || "?").slice(0, 2)).toUpperCase();
}

/** The artwork of a station: its logo over a colour made from its name, which shows without it. */
function setArt(element, name, logo) {
  // the player bar asks on every update: only a different station redraws the logo, so the image
  // that is shown is not thrown away and loaded again
  const key = logo || `name:${name}`;
  if (element.dataset.art === key) return;
  element.dataset.art = key;
  element.classList.remove("is_with_logo");
  element.style.setProperty("--hue", hue(name));
  const mark = document.createElement("span");
  mark.className = "part_art__initials";
  mark.textContent = name ? initials(name) : "♪";
  const parts = [mark];
  if (logo) {
    const image = document.createElement("img");
    image.alt = "";
    image.loading = "lazy";
    image.referrerPolicy = "no-referrer";
    image.src = logo;
    // the colour and the initials show until the logo has arrived, or for good when it does not
    image.className = "part_art__logo";
    image.addEventListener("load", () => {
      image.classList.add("is_loaded");
      element.classList.add("is_with_logo");
    });
    image.addEventListener("error", () => image.remove());
    parts.push(image);
  }
  element.replaceChildren(...parts);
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

const BARS = '<span class="part_eq" aria-hidden="true"><i class="part_eq__bar"></i><i class="part_eq__bar"></i><i class="part_eq__bar"></i></span>';
const PLAY_ICON = '<svg><use href="#icon_play"/></svg>';

function card(station) {
  const hi = station.hi_res ? " is_hi_res" : "";
  const article = el("article", { className: "module_station_card", dataset: { index: station.index, url: station.url, name: station.name } });

  const art = el("div", { className: "part_art" });
  setArt(art, station.name, station.logo);
  art.append(
    el("span", { className: "part_button_orange module_station_card__eq", innerHTML: BARS }),
    el("button", { type: "button", className: "part_button_orange module_station_card__play", innerHTML: PLAY_ICON, attrs: { "aria-label": `Play ${station.name}` } }),
  );

  // what matters most about a station is its resolution: the better ones are tinted
  const sub = el("p", { className: `module_station_card__sub is_resolution${hi}`, textContent: station.format ? spaced(station.format) : station.container });
  // the columns of the list layout (the grid layout does not show them)
  const cell = (kind, text) => el("span", { className: `module_station_row__cell ${kind}`, textContent: text });
  const meta = el(
    "div",
    { className: "module_station_card__meta" },
    el("h2", { className: "module_station_card__name", textContent: station.name }),
    sub,
    cell("module_station_row__info", station.songs === "yes" ? "Yes" : ""),
    cell("module_station_row__format", station.container),
    cell(`module_station_row__quality is_resolution${hi}`, spaced(station.format)),
    cell("module_station_row__kbps", station.kbps ? `${station.kbps} kbps` : ""),
  );

  // in the list layout the play button (or the bars of the station that plays) is at the right edge of the row
  const rowPlay = el("button", { type: "button", className: "part_button_frost module_station_row__play", innerHTML: PLAY_ICON, attrs: { "aria-label": `Play ${station.name}` } });
  const rowEq = el("span", { className: "module_station_row__eq", innerHTML: BARS });

  // the ring that shows a station loading: round the play button of the grid, or of the row
  art.append(el("span", { className: "part_ring", attrs: { "aria-hidden": "true" } }));
  const rowRing = el("span", { className: "part_ring module_station_row__ring", attrs: { "aria-hidden": "true" } });

  article.append(art, meta, rowPlay, rowEq, rowRing);
  article.addEventListener("click", (event) => {
    if (event.target.closest(".module_station_card__play, .module_station_row__play")) {
      send(`/api/play/${station.index}`);
    } else {
      // a click on the card only picks the station; its play button starts it
      for (const other of byId("deck_library__grid").querySelectorAll(".is_picked")) other.classList.remove("is_picked");
      article.classList.add("is_picked");
      // a pick that is not used is let go after a few seconds
      clearTimeout(pickTimer);
      pickTimer = setTimeout(() => article.classList.remove("is_picked"), PICK_SECONDS * 1000);
    }
  });
  return article;
}

function markPlaying() {
  const url = view ? view.playing_url : null;
  for (const element of byId("deck_library__grid").children) {
    element.classList.toggle("is_playing", !!url && element.dataset.url === url);
  }
  markLoading();
}
