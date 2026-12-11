// The stations: the featured one, the list or the grid, the cards and the logos.
"use strict";

/** Fetches the stations the search lets through; `show` is the index of one to bring into view. */
async function loadStations(show) {
  const filter = byId("filter").value;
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
    const card = document.querySelector(`.card[data-index="${show}"]`);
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
  const hero = byId("hero");
  hero.classList.remove("pending");
  hero.hidden = !featured;
  if (!featured) return;
  byId("hero-eyebrow").textContent = featured.hi_res ? "Featured Hi-Res Stream" : "Featured Stream";
  byId("hero-title").textContent = featured.name;
  byId("hero-sub").textContent = [spaced(featured.format), featured.container].filter(Boolean).join(" · ");
  setArt(byId("hero-art"), featured.name, featured.logo);
  byId("glow").style.setProperty("--hue", hue(featured.name));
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
  element.classList.remove("has-logo");
  element.style.setProperty("--hue", hue(name));
  const mark = document.createElement("span");
  mark.className = "initials";
  mark.textContent = name ? initials(name) : "♪";
  const parts = [mark];
  if (logo) {
    const image = document.createElement("img");
    image.alt = "";
    image.loading = "lazy";
    image.referrerPolicy = "no-referrer";
    image.src = logo;
    // the colour and the initials show until the logo has arrived, or for good when it does not
    image.className = "logo";
    image.addEventListener("load", () => {
      image.classList.add("loaded");
      element.classList.add("has-logo");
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
  const grid = byId("grid");
  const round = ++drawn;
  grid.className = `grid${layout === "list" ? " list" : ""}`;
  grid.replaceChildren(...stations.slice(0, CARD_CHUNK).map(card));
  byId("count").textContent = `${stations.length} station${stations.length === 1 ? "" : "s"}`;
  drawSheet();
  byId("nav-count").textContent = String(stations.length);
  byId("empty").hidden = stations.length > 0;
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

const BARS = '<span class="bars" aria-hidden="true"><i></i><i></i><i></i></span>';
const PLAY_ICON = '<svg><use href="#i-play"/></svg>';

function card(station) {
  const hi = station.hi_res ? " hi" : "";
  const article = el("article", { className: "card", dataset: { index: station.index, url: station.url, name: station.name } });

  const art = el("div", { className: "art" });
  setArt(art, station.name, station.logo);
  art.append(
    el("span", { className: "btn-orange eq", innerHTML: BARS }),
    el("button", { type: "button", className: "btn-orange play", innerHTML: PLAY_ICON, attrs: { "aria-label": `Play ${station.name}` } }),
  );

  // what matters most about a station is its resolution: the better ones are tinted
  const sub = el("p", { className: `sub res${hi}`, textContent: station.format ? spaced(station.format) : station.container });
  // the columns of the list layout (the grid layout does not show them)
  const cell = (kind, text) => el("span", { className: `cell ${kind}`, textContent: text });
  const meta = el(
    "div",
    { className: "meta" },
    el("h2", { className: "name", textContent: station.name }),
    sub,
    cell("c-info", station.songs === "yes" ? "Yes" : ""),
    cell("c-format", station.container),
    cell(`c-quality res${hi}`, spaced(station.format)),
    cell("c-kbps", station.kbps ? `${station.kbps} kbps` : ""),
  );

  // in the list layout the play button (or the bars of the station that plays) is at the right edge of the row
  const rowPlay = el("button", { type: "button", className: "btn-frost row-play", innerHTML: PLAY_ICON, attrs: { "aria-label": `Play ${station.name}` } });
  const rowEq = el("span", { className: "row-eq", innerHTML: BARS });

  // the ring that shows a station loading: round the play button of the grid, or of the row
  art.append(el("span", { className: "ring", attrs: { "aria-hidden": "true" } }));
  const rowRing = el("span", { className: "ring row-ring", attrs: { "aria-hidden": "true" } });

  article.append(art, meta, rowPlay, rowEq, rowRing);
  article.addEventListener("click", (event) => {
    if (event.target.closest(".play, .row-play")) {
      send(`/api/play/${station.index}`);
    } else {
      // a click on the card only picks the station; its play button starts it
      for (const other of byId("grid").querySelectorAll(".picked")) other.classList.remove("picked");
      article.classList.add("picked");
      // a pick that is not used is let go after a few seconds
      clearTimeout(pickTimer);
      pickTimer = setTimeout(() => article.classList.remove("picked"), PICK_SECONDS * 1000);
    }
  });
  return article;
}

function markPlaying() {
  const url = view ? view.playing_url : null;
  for (const element of byId("grid").children) {
    element.classList.toggle("playing", !!url && element.dataset.url === url);
  }
  markLoading();
}
