// The page: it draws what the server says the player shows, and sends what is clicked. Nothing is
// decided here: every button is a request to the player, and what comes of it arrives as a new
// state.
"use strict";

const byId = (id) => document.getElementById(id);

let view = null;
let stations = [];
let stationsRev = -1;
let lastNotice = 0;
let lastCue = 0;
let noticeTimer = null;
let speakersKey = "";
let filterTimer = null;
let featured = null;
// how long a picked station stays picked when it is not played
const PICK_SECONDS = 5;
let pickTimer = null;

// how the list is ordered: a column and a direction, or none (the order of the playlist)
let sort = JSON.parse(localStorage.getItem("sort") || "null");
/** The types that are shown (a station has any of them); none means all. */
let types = JSON.parse(localStorage.getItem("types") || "[]");
let typeCounts = [];
// the list is the first choice on a phone; a layout picked by the user is kept
const savedLayout = localStorage.getItem("layout");
let layout = savedLayout ? (savedLayout === "list" ? "list" : "grid") : matchMedia("(max-width: 760px)").matches ? "list" : "grid";

/** Sends a request to the player. The header tells the server it comes from this page. */
async function send(path) {
  try {
    await fetch(path, { method: "POST", headers: { "x-streamer": "1" } });
  } catch (error) {
    showNotice({ id: -1, text: `The server cannot be reached: ${error}`, error: true });
  }
}

// ---- the state ----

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

// ---- speakers ----

function drawSpeakers() {
  const active = view.renderers.find((r) => r.active);
  let status = "";
  if (view.search === "connecting") status = `Connecting to ${view.connecting_to}...`;
  else if (view.search !== "idle") status = "Searching for speakers...";
  else if (!view.renderers.length) status = "No speakers found";
  byId("search-status").textContent = status;

  const key = JSON.stringify([view.renderers, view.search]);
  if (key !== speakersKey) {
    speakersKey = key;
    byId("speakers").replaceChildren(
      ...view.renderers.map((r) => {
        const item = document.createElement("li");
        item.append(speakerButton(r, "speaker"));
        return item;
      }),
    );
    byId("pick-list").replaceChildren(...view.renderers.map((r) => speakerButton(r, "")));
  }
  // no speaker is in use: the page asks for one, as soon as there is one to pick
  const ask = !active && view.renderers.length > 0;
  byId("pick").hidden = !ask;
}

function speakerButton(renderer, className) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = `${className}${renderer.active ? " active" : ""}`.trim();
  if (className) {
    const dot = document.createElement("span");
    dot.className = "dot";
    const names = document.createElement("span");
    names.className = "names";
    const name = document.createElement("b");
    name.textContent = renderer.name;
    const where = document.createElement("small");
    where.textContent = [renderer.model, renderer.address].filter(Boolean).join(" · ");
    names.append(name, where);
    button.append(dot, names);
  } else {
    button.textContent = renderer.name;
  }
  button.addEventListener("click", () => {
    closeSide();
    send(`/api/renderers/${renderer.index}`);
  });
  return button;
}

// ---- the player bar ----

function drawPlayer() {
  const now = view.now;
  const hasRenderer = view.renderers.some((r) => r.active);
  for (const id of ["pause", "stop", "volume-down", "volume-up", "mute"]) byId(id).disabled = !hasRenderer;

  byId("spinner").hidden = !(now.phase === "loading" || now.phase === "resuming");
  let title = "Nothing playing";
  if (now.phase === "reading") title = "Reading the speaker...";
  else if (now.phase === "none") title = hasRenderer ? "Nothing playing" : "Choose a speaker";
  else if (now.title) title = now.title;
  byId("title").textContent = title;

  const track = now.phase === "loading" ? null : now.track;
  const trackLine = track ? [track.headline, track.details].filter(Boolean).join(" · ") : "";
  const time = now.position ? (now.duration ? `${now.position} / ${now.duration}` : now.position) : "";
  const speaker = view.renderers.find((r) => r.active);
  let subText = trackLine || time || (speaker ? speaker.name : "");
  let subPath = null;
  // the name of the computer when it is known (the address is what was typed to get here, and says little)
  const named = !/^[\d.]+$|:/.test(location.hostname) ? location.hostname : view.host;
  byId("topbar-sub").textContent = [named || location.host, speaker ? speaker.name : "No speaker"].join(" · ");
  // on a phone there is no row for the next station: what happens is said where the station is
  const next = now.next;
  if (next && window.matchMedia("(max-width: 760px)").matches) {
    byId("title").textContent = `Switching to ${next.name}`;
    subText = next.plays_in != null ? `Starts in ${next.plays_in} s` : `Getting ready · ${next.buffer}%`;
  }

  setArt(byId("np-art"), now.title || "", now.logo);

  let word = "";
  let kind = "";
  if (now.phase === "loading") [word, kind] = ["Loading", "loading"];
  else if (now.phase === "resuming") [word, kind] = ["Resuming", "resuming"];
  else if (now.phase === "state") [word, kind] = [now.state || "", now.state || ""];
  byId("state").textContent = word;
  byId("state").className = `state ${kind}`;
  // on a phone the state has no row of its own: it is said under the title when it is not simply "playing"
  if (window.matchMedia("(max-width: 760px)").matches && kind && kind !== "playing" && !now.next) {
    const said = word.charAt(0).toUpperCase() + word.slice(1);
    const filling = (kind === "loading" || kind === "resuming") && now.buffer != null ? `${now.buffer}%` : "";
    subText = [said, filling, subText].filter(Boolean).join(" · ");
  }
  // on a phone the line with the signal path is not there: it leads the line under the title
  if (window.matchMedia("(max-width: 760px)").matches && now.path && !now.next) {
    subPath = now.path;
  }
  drawSubtitle(subText, subPath);
  byId("pause").firstElementChild.firstElementChild.setAttribute(
    "href",
    now.pause_action === "pause" ? "#i-pause" : "#i-play",
  );
  byId("pause").setAttribute("aria-label", now.pause_action === "pause" ? "Pause" : "Resume");

  // while the buffer fills for the start the bar shows how near it is to ready; afterwards, how much it holds
  const loading = now.buffer != null && now.buffer < 100;
  const shown = loading ? now.buffer : now.fullness;
  bar(byId("buffer-fill"), shown, shown == null ? null : bufferLevel(shown));
  byId("buffer-val").textContent = now.buffer == null ? "" : `${now.buffer}%`;

  drawMeta(now);
  drawVolume(now);
  drawNext(now);
}

/** `24-bit/192 kHz` as `24-bit / 192 kHz`. */
function spaced(format) {
  return format ? format.replace("/", " / ") : "";
}

/** The small arrow between what the station sends and what the speaker gets. Its point is at the
 * middle of the height of a capital letter: the arrow stands on the baseline and is as tall as one. */
function chevron() {
  const span = document.createElement("span");
  span.className = "chev";
  span.innerHTML = '<svg viewBox="0 0 6 10" aria-hidden="true"><path d="m1 1 4 4-4 4" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  return span;
}

/** What the station sends, what is sent to the speaker, and what happens in between: the
 * resolution is said once when it is the same on both sides. */
function drawMeta(now) {
  const format = spaced(now.quality ? now.quality.split("|")[0].trim() : "");
  const source = [format, now.container].filter(Boolean).join(" · ");
  const sent = now.sent ? (now.sent.same ? "PCM" : `${now.sent.resolution} PCM`) : "";
  const path = now.path ? pathLabel(now.path) : "";
  const key = `${source}\n${sent}\n${path}\n${now.path ? now.path.kind : ""}`;
  const meta = byId("meta");
  const changed = now.path && now.path.detail ? `(${now.path.detail})` : "";
  meta.title = [source, sent && `→ ${sent}`, path, changed].filter(Boolean).join("  ");
  // only a change is drawn: the line is read on every update
  if (meta.dataset.key === key) return;
  meta.dataset.key = key;
  const line = document.createElement("span");
  line.className = "meta-text";
  line.append(source);
  if (sent) line.append(chevron(), sent);
  const nodes = [line];
  if (path) {
    const mark = document.createElement("span");
    mark.className = `path ${now.path.kind}`;
    if (now.path.kind !== "converted") mark.innerHTML = '<svg><use href="#i-check"/></svg>';
    mark.append(path);
    nodes.push(mark);
  }
  meta.replaceChildren(...nodes);
}

/** The line under the title. It is drawn again only when it changes, so that a long one can move
 * without being restarted by every update. The way the audio is sent stays where it is; on a phone
 * a text that does not fit rolls from right to left and comes round again after a gap. */
function drawSubtitle(text, path) {
  const sub = byId("subtitle");
  const phone = window.matchMedia("(max-width: 760px)").matches;
  const key = `${phone}|${window.innerWidth}|${path ? path.kind : ""}|${text}`;
  if (sub.dataset.key === key) return;
  sub.dataset.key = key;
  sub.classList.remove("scrolls");
  const parts = [];
  if (path) {
    const mark = document.createElement("span");
    mark.className = `path ${path.kind}`;
    mark.textContent = pathLabel(path);
    parts.push(mark);
    if (text) parts.push(Object.assign(document.createElement("span"), { className: "dot", textContent: "·" }));
  }
  const tx = document.createElement("span");
  tx.className = "tx";
  const roll = document.createElement("span");
  roll.className = "roll";
  const one = document.createElement("span");
  one.textContent = text;
  roll.append(one);
  tx.append(roll);
  parts.push(tx);
  sub.replaceChildren(...parts);
  sub.title = path ? `${pathLabel(path)}${text ? ` · ${text}` : ""}` : text;
  if (!phone || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  requestAnimationFrame(() => {
    if (sub.dataset.key !== key || one.offsetWidth - tx.clientWidth < 2) return;
    // a second copy follows after a gap, so the text comes round from the right
    const copy = one.cloneNode(true);
    copy.setAttribute("aria-hidden", "true");
    roll.append(copy);
    const gap = parseFloat(getComputedStyle(roll).getPropertyValue("--gap")) || 48;
    const distance = one.offsetWidth + gap;
    // about 22 px a second while it moves; it holds a moment where it starts
    sub.style.setProperty("--shift", `${-distance}px`);
    sub.style.setProperty("--cycle", `${Math.max(8, distance / 22 / 0.8).toFixed(1)}s`);
    sub.classList.add("scrolls");
  });
}

function pathLabel(path) {
  if (path.kind === "direct") return "Direct";
  if (path.kind === "bit-perfect") return "Bit-perfect";
  // what changed (rate, depth) is in the tooltip of the line; the word is a plain "Resampled"
  return "Resampled";
}

function drawVolume(now) {
  const box = byId("volume");
  box.classList.toggle("muted-on", now.muted);
  bar(byId("volume-fill"), now.volume, null);
  byId("volume-val").textContent = now.volume == null ? "" : String(now.volume);
  byId("mute").firstElementChild.firstElementChild.setAttribute("href", now.muted ? "#i-mute" : "#i-vol");
  byId("mute").setAttribute("aria-label", now.muted ? "Unmute" : "Mute");
}

function drawNext(now) {
  const next = now.next;
  // the row keeps its place when there is no next station, so nothing around it moves
  byId("next").classList.toggle("idle", !next);
  if (!next) return;
  const counting = next.plays_in != null;
  byId("next-name").textContent = next.name;
  bar(byId("next-fill"), counting ? 100 : next.buffer, null);
  // one chip for both: the buffer filling, then the seconds until it is heard. The cancel
  // button keeps its place, dimmed, when it cannot be used, so nothing around it changes size.
  byId("next-num").textContent = String(counting ? next.plays_in : next.buffer);
  byId("next-unit").textContent = counting ? "s" : "%";
  byId("cancel").disabled = !now.can_cancel;
}

/** Fills a bar `percent` wide; `level` shades it (a buffer is dim when it is nearly empty). */
function bar(fill, percent, level) {
  fill.style.width = `${Math.max(0, Math.min(100, percent || 0))}%`;
  fill.className = level || "";
}

function bufferLevel(percent) {
  return percent >= 60 ? "good" : percent >= 30 ? "low" : "empty";
}

function showNotice(notice) {
  // On a phone the player card says it too (Switching to ..., Starts in ..., the state), so the pills for a
  // switch (Loading, Playing, Paused, Stopped) would only repeat it, one after the other. The volume is the
  // exception: the phone card has no number for it, so its pill is the only feedback.
  const phone = window.matchMedia("(max-width: 760px)").matches;
  const feedback = /^(Volume \d+|Muted|Unmuted)$/.test(notice.text);
  if (notice.echo && !(phone && feedback)) return;
  const element = byId("notice");
  element.textContent = notice.text;
  element.className = `toast show${notice.error ? " error" : ""}`;
  clearTimeout(noticeTimer);
  // time to read it, longer for an error, then it fades
  const hold = 3000 + 45 * notice.text.length + (notice.error ? 4000 : 0);
  noticeTimer = setTimeout(() => element.classList.remove("show"), hold);
}

// ---- the stations ----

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

// ---- the side bar on small screens ----

function openSide() {
  byId("side").classList.add("open");
  byId("scrim").hidden = false;
  // the list is what has been found; one more search runs while it is open
  send("/api/renderers/list");
}

function closeSide() {
  byId("side").classList.remove("open");
  byId("scrim").hidden = true;
}

// ---- wiring ----

// ---- the volume: every change is one level, whether it is a tap, a hold or a drag ----

/** A press sends one step; holding it sends more, slowly at first and then steadily. A key press
 * (Enter or Space on the focused button) is a click without a pointer: it sends one step. */
function holdToRepeat(button, path) {
  let first = null;
  let repeat = null;
  const stop = () => {
    clearTimeout(first);
    clearInterval(repeat);
  };
  button.addEventListener("pointerdown", (event) => {
    if (button.disabled || event.button > 0) return;
    send(path);
    stop();
    first = setTimeout(() => {
      repeat = setInterval(() => send(path), 130);
    }, 450);
  });
  for (const name of ["pointerup", "pointercancel", "pointerleave"]) button.addEventListener(name, stop);
  button.addEventListener("click", (event) => {
    if (event.detail === 0) send(path);
  });
  button.addEventListener("contextmenu", (event) => event.preventDefault());
}

/** Dragging along the volume bar changes the volume by the levels the finger passes, one step for each
 * level, as soon as it is passed. A touch alone does not change it: it starts from the level it is at. */
function dragVolume(area) {
  let drag = null;
  const effective = () => drag.base + drag.sent;
  const pump = () => {
    if (!drag) return;
    const level = effective();
    if (drag.target > level) {
      send("/api/volume/up");
      drag.sent += 1;
    } else if (drag.target < level) {
      send("/api/volume/down");
      drag.sent -= 1;
    } else if (drag.released) {
      clearInterval(drag.timer);
      drag = null;
    }
  };
  area.addEventListener("pointerdown", (event) => {
    const volume = view ? view.now.volume : null;
    if (volume == null || event.button > 0) return;
    event.preventDefault();
    area.setPointerCapture(event.pointerId);
    const width = area.getBoundingClientRect().width || 1;
    // a level is as wide as the bar is for the 100 levels
    drag = { id: event.pointerId, startX: event.clientX, base: volume, sent: 0, target: volume, perLevel: width / 100, released: false };
    drag.timer = setInterval(pump, 80);
  });
  area.addEventListener("pointermove", (event) => {
    if (!drag || event.pointerId !== drag.id) return;
    const levels = Math.round((event.clientX - drag.startX) / drag.perLevel);
    drag.target = Math.max(0, Math.min(100, drag.base + levels));
  });
  const release = (event) => {
    if (!drag || event.pointerId !== drag.id) return;
    drag.released = true;
  };
  area.addEventListener("pointerup", release);
  area.addEventListener("pointercancel", release);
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
  markSort();
  drawSheet();
  loadStations();
}

function markSort() {
  for (const button of document.querySelectorAll("#list-head .sort")) {
    const active = sort && sort.by === button.dataset.sort;
    button.classList.toggle("active", !!active);
    button.setAttribute("aria-sort", active ? (sort.dir === "asc" ? "ascending" : "descending") : "none");
    button.querySelector(".arrow").textContent = active ? (sort.dir === "asc" ? "▲" : "▼") : "";
  }
}

// ---- the player card on a phone: it gives a little with the scroll and springs back ----

// ---- the equaliser bars in whole device pixels (see the .bars rule in the stylesheet) ----

function fitBars() {
  const scale = window.devicePixelRatio || 1;
  const root = document.documentElement.style;
  root.setProperty("--dp", `${(1 / scale).toFixed(5)}px`);
  root.setProperty("--bw", String(Math.max(2, Math.round(3 * scale))));
  root.setProperty("--bg", String(Math.max(2, Math.round(4 * scale))));
}

// ---- layout readout: open the page with ?debug to see where the player card is and why ----

function layoutReadout() {
  if (!/[?&]debug\b/.test(location.search)) return;
  const probe = document.createElement("div");
  probe.style.cssText = "position:fixed;visibility:hidden;left:0;top:0;padding-bottom:env(safe-area-inset-bottom,0px);height:0";
  document.body.append(probe);
  const box = document.createElement("pre");
  box.style.cssText = "position:fixed;z-index:99;left:8px;top:64px;margin:0;padding:6px 8px;font:11px/1.3 ui-monospace,monospace;color:#0f0;background:rgb(0 0 0/.8);border-radius:6px;pointer-events:none;white-space:pre";
  document.body.append(box);
  const px = (n) => Math.round(n * 10) / 10;
  const draw = () => {
    const card = byId("player").getBoundingClientRect();
    const shell = document.querySelector(".shell").getBoundingClientRect();
    const main = document.querySelector(".main").getBoundingClientRect();
    const vv = window.visualViewport;
    box.textContent = [
      `inner ${innerWidth}x${innerHeight}  visual ${px(vv.width)}x${px(vv.height)} @${px(vv.offsetTop)}`,
      `html ${document.documentElement.clientHeight}  body scroll ${scrollY}/${document.body.scrollTop}/${document.documentElement.scrollTop}`,
      `shell ${px(shell.top)}..${px(shell.bottom)}  main ${px(main.top)}..${px(main.bottom)}`,
      `card ${px(card.top)}..${px(card.bottom)}  below card ${px(innerHeight - card.bottom)}`,
      `safe-bottom ${px(probe.getBoundingClientRect().height)}`,
      `transform ${getComputedStyle(byId("player")).transform}`,
      `margin-bottom ${getComputedStyle(byId("player")).marginBottom}`,
    ].join("\n");
  };
  setInterval(draw, 400);
  draw();
}

// ---- the filter and sort sheet ----

const SORTS = [
  ["name", "Name"],
  ["quality", "Quality"],
  ["bitrate", "Bitrate"],
  ["format", "Format"],
  ["songs", "Song titles"],
];

async function loadTypes() {
  try {
    typeCounts = await (await fetch("/api/types")).json();
  } catch {
    return;
  }
  // a type that no station has any more is not kept
  types = types.filter((kind) => typeCounts.some((t) => t.name === kind));
  drawSheet();
}

function chip(label, pressed, onClick, extra) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "chip";
  button.setAttribute("aria-pressed", String(pressed));
  button.append(label);
  if (extra) {
    const small = document.createElement("small");
    small.textContent = extra;
    button.append(small);
  }
  button.addEventListener("click", onClick);
  return button;
}

function drawSheet() {
  byId("type-chips").replaceChildren(
    ...typeCounts.map((t) => chip(t.name, types.includes(t.name), () => toggleType(t.name), String(t.count))),
  );
  byId("sort-chips").replaceChildren(
    ...SORTS.map(([by, label]) => {
      const active = sort && sort.by === by;
      return chip(label, !!active, () => sortBy(by), active ? (sort.dir === "asc" ? "▲" : "▼") : "");
    }),
  );
  byId("sheet-done").textContent = `Show ${stations.length} station${stations.length === 1 ? "" : "s"}`;
  byId("sheet-clear").hidden = !types.length && !sort;
  const badge = byId("filter-badge");
  const on = types.length + (sort ? 1 : 0);
  badge.hidden = !on;
  badge.textContent = String(on);
}

function toggleType(kind) {
  types = types.includes(kind) ? types.filter((k) => k !== kind) : [...types, kind];
  if (types.length) localStorage.setItem("types", JSON.stringify(types));
  else localStorage.removeItem("types");
  drawSheet();
  loadStations();
}

function clearFilters() {
  types = [];
  sort = null;
  localStorage.removeItem("types");
  localStorage.removeItem("sort");
  markSort();
  drawSheet();
  loadStations();
}

function openSheet() {
  drawSheet();
  byId("sheet").hidden = false;
  byId("sheet-scrim").hidden = false;
  byId("sheet-done").focus();
}

function closeSheet() {
  byId("sheet").hidden = true;
  byId("sheet-scrim").hidden = true;
  byId("open-filter").focus();
}

// ---- the theme: System follows the device, Light and Dark are fixed ----

const systemLight = window.matchMedia("(prefers-color-scheme: light)");

function applyTheme() {
  const choice = localStorage.getItem("theme") || "system";
  document.documentElement.dataset.theme = choice === "system" ? (systemLight.matches ? "light" : "dark") : choice;
  for (const button of document.querySelectorAll("[data-theme-choice]")) {
    button.setAttribute("aria-pressed", String(button.dataset.themeChoice === choice));
  }
}

function setTheme(choice) {
  if (choice === "system") localStorage.removeItem("theme");
  else localStorage.setItem("theme", choice);
  applyTheme();
}

/** Shows a layout. Only a choice made by the user is remembered, not the default for the screen. */
function setLayout(next, remember = true) {
  layout = next;
  if (remember) localStorage.setItem("layout", layout);
  byId("view-grid").setAttribute("aria-pressed", String(layout === "grid"));
  byId("view-list").setAttribute("aria-pressed", String(layout === "list"));
  byId("grid").className = `grid${layout === "list" ? " list" : ""}`;
  byId("list-head").hidden = layout !== "list";
  byId("list-sentinel").hidden = layout !== "list";
}

function wire() {
  byId("pause").addEventListener("click", () => send("/api/pause"));
  byId("stop").addEventListener("click", () => send("/api/stop"));
  holdToRepeat(byId("volume-up"), "/api/volume/up");
  holdToRepeat(byId("volume-down"), "/api/volume/down");
  dragVolume(byId("volume-hit"));
  byId("mute").addEventListener("click", () => send("/api/mute"));
  byId("cancel").addEventListener("click", () => send("/api/cancel"));
  byId("check-all").addEventListener("click", () => send("/api/check"));
  byId("check-all-top").addEventListener("click", () => send("/api/check"));
  byId("hero-play").addEventListener("click", () => featured && send(`/api/play/${featured.index}`));
  byId("search-again").addEventListener("click", () => send("/api/renderers/search"));
  byId("open-side").addEventListener("click", openSide);
  byId("close-side").addEventListener("click", closeSide);
  layoutReadout();
  byId("scrim").addEventListener("click", closeSide);
  byId("open-filter").addEventListener("click", openSheet);
  byId("sheet-done").addEventListener("click", closeSheet);
  byId("sheet-scrim").addEventListener("click", closeSheet);
  byId("sheet-clear").addEventListener("click", clearFilters);
  byId("view-grid").addEventListener("click", () => setLayout("grid"));
  byId("view-list").addEventListener("click", () => setLayout("list"));
  byId("filter").addEventListener("input", () => {
    clearTimeout(filterTimer);
    filterTimer = setTimeout(() => loadStations(), 120);
  });
  byId("filter").addEventListener("keydown", (event) => {
    // Enter plays the first station that the search found
    if (event.key === "Enter" && stations.length) {
      send(`/api/play/${stations[0].index}`);
      byId("filter").blur();
    }
  });
  document.addEventListener("keydown", onKey);
  for (const button of document.querySelectorAll("#list-head .sort")) {
    button.addEventListener("click", () => sortBy(button.dataset.sort));
  }
  markSort();
  setLayout(layout, false);
  for (const button of document.querySelectorAll("[data-theme-choice]")) {
    button.addEventListener("click", () => setTheme(button.dataset.themeChoice));
  }
  // on System the page follows the device when it changes, for example at sunset
  systemLight.addEventListener("change", applyTheme);
  applyTheme();
}

function onKey(event) {
  if (event.ctrlKey || event.metaKey || event.altKey) return;
  const typing = event.target === byId("filter");
  if (event.key === "Escape") {
    if (!byId("sheet").hidden) return closeSheet();
    if (byId("side").classList.contains("open")) return closeSide();
    if (view && view.now.can_cancel) return send("/api/cancel");
    if (byId("filter").value) {
      byId("filter").value = "";
      loadStations();
    }
    byId("filter").blur();
    return;
  }
  if (typing) return;
  const actions = {
    p: "/api/pause",
    s: "/api/stop",
    "+": "/api/volume/up",
    "=": "/api/volume/up",
    "-": "/api/volume/down",
    m: "/api/mute",
  };
  if (event.key === "/") {
    event.preventDefault();
    byId("filter").focus();
  } else if (actions[event.key]) {
    send(actions[event.key]);
  }
}

// the header of the list is "stuck" while it floats at the top: the page then makes it flat and
// as wide as the page. The marker above it tells when it has scrolled out of view.
new IntersectionObserver(
  ([entry]) => {
    const floating = !entry.isIntersecting && entry.boundingClientRect.top < (entry.rootBounds?.top ?? 0);
    byId("list-head").classList.toggle("stuck", floating);
  },
  { root: document.querySelector(".main") },
).observe(byId("list-sentinel"));

fitBars();
// a change of zoom or of screen changes the scale
window.addEventListener("resize", fitBars);
wire();
loadFeatured();
loadTypes();
loadStations();
connect();
