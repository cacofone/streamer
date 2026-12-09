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
  drawStations();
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

function drawStations() {
  const grid = byId("grid");
  grid.className = `grid${layout === "list" ? " list" : ""}`;
  grid.replaceChildren(...stations.map(card));
  byId("count").textContent = `${stations.length} station${stations.length === 1 ? "" : "s"}`;
  drawSheet();
  byId("nav-count").textContent = String(stations.length);
  byId("empty").hidden = stations.length > 0;
  markPlaying();
}

function card(station) {
  const article = document.createElement("article");
  article.className = "card";
  article.dataset.index = station.index;
  article.dataset.url = station.url;

  const art = document.createElement("div");
  art.className = "art";
  setArt(art, station.name, station.logo);
  const eq = document.createElement("span");
  eq.className = "eq";
  eq.innerHTML = '<span class="bars" aria-hidden="true"><i></i><i></i><i></i><i></i></span>';
  const play = document.createElement("button");
  play.type = "button";
  play.className = "play";
  play.setAttribute("aria-label", `Play ${station.name}`);
  play.innerHTML = '<svg><use href="#i-play"/></svg>';
  art.append(eq, play);

  const meta = document.createElement("div");
  meta.className = "meta";
  const name = document.createElement("h3");
  name.className = "name";
  name.textContent = station.name;
  const sub = document.createElement("p");
  sub.className = "sub";
  // what matters most about a station is its resolution: the better ones are tinted
  sub.textContent = station.format ? spaced(station.format) : station.container;
  sub.className = `sub res${station.hi_res ? " hi" : ""}`;
  // the columns of the list layout (the grid layout does not show them)
  const cell = (kind, text) => {
    const span = document.createElement("span");
    span.className = `cell ${kind}`;
    span.textContent = text;
    return span;
  };
  const songs = station.songs === "yes" ? "Yes" : "";
  meta.append(
    name,
    sub,
    cell("c-info", songs),
    cell("c-format", station.container),
    cell(`c-quality res${station.hi_res ? " hi" : ""}`, spaced(station.format)),
    cell("c-kbps", station.kbps ? `${station.kbps} kbps` : ""),
  );

  // in the list layout the play button (or the bars of the station that plays) is at the right edge of the row
  const rowPlay = document.createElement("button");
  rowPlay.type = "button";
  rowPlay.className = "row-play";
  rowPlay.setAttribute("aria-label", `Play ${station.name}`);
  rowPlay.innerHTML = '<svg><use href="#i-play"/></svg>';
  const rowEq = document.createElement("span");
  rowEq.className = "row-eq";
  rowEq.innerHTML = '<span class="bars" aria-hidden="true"><i></i><i></i><i></i><i></i></span>';

  article.append(art, meta, rowPlay, rowEq);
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
}
