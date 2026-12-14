// The page. It draws what the server says the player shows, and sends what is clicked. Nothing is decided
// here: every button is a request to the player, and what comes of it arrives as a new state.
//
// The page is the files of this folder, joined into one script by build.rs: this file first, then the parts, the
// modules, the decks and the frame, and start.js last. They share one scope: this file has the state and the
// helpers, the others draw one component each, and start.js starts.
"use strict";

const byId = (id) => document.getElementById(id);

// A phone is the width where the stylesheet changes the layout (760 px: see the list of widths in tokens.css).
const PHONE = "(max-width: 760px)";

const isPhone = () => window.matchMedia(PHONE).matches;

// An element, built in one go: its properties (className, textContent, type, title, innerHTML), its attributes
// (attrs), its data (dataset), its listeners (on: { click: fn }) and what it holds.
function el(tag, props = {}, ...children) {
  const { attrs, dataset, on, ...own } = props;
  const node = Object.assign(document.createElement(tag), own);
  for (const [name, value] of Object.entries(attrs ?? {})) node.setAttribute(name, value);
  Object.assign(node.dataset, dataset);
  for (const [type, listener] of Object.entries(on ?? {})) node.addEventListener(type, listener);
  node.append(...children);
  return node;
}

let view = null;

let stations = [];

let stationsRev = -1;

let lastNotice = 0;

let lastCue = 0;

let noticeTimer = null;

let speakersKey = "";

/** The name of the speaker that is selected in this interface: its details are open; nothing is loaded (B1). */
let selectedSpeaker = null;

let filterTimer = null;

let featured = null;

/** The address of the station that is selected in this interface: it is only marked, the player does not change (A1). */
let selectedUrl = null;

/** True until the next state is drawn without showing its notice (the page was just opened, or the connection returned). */
let skipNotice = true;

/** The id of the last removal of stations that was handled, so that it is handled once. */
let lastRemoved = null;

/** Why the station list could not be loaded, or null (S4). */
let stationsError = null;

/** Until the station list has been fetched once: the station line says it is loading. */
let stationsLoading = true;


// how the list is ordered: a column and a direction, or none (the order of the playlist)
let sort = JSON.parse(localStorage.getItem("sort") || "null");

/** The types that are shown (a station has any of them); none means all. */
let types = JSON.parse(localStorage.getItem("types") || "[]");

let typeCounts = [];

// the list is the first choice, on every screen; a layout picked by the user is kept
const savedLayout = localStorage.getItem("layout");

let layout = savedLayout === "grid" ? "grid" : "list";

/** Sends a request to the player. The header tells the server it comes from this page. */
/** Names this interface to the server, so that a notice about a press comes back to this page only (M4). */
const clientId = crypto.randomUUID ? crypto.randomUUID() : String(Math.random());

async function send(path) {
  try {
    await fetch(path, { method: "POST", headers: { "x-streamer": "1", "x-client": clientId } });
  } catch (error) {
    showNotice({ id: -1, text: `The server cannot be reached: ${error}`, error: true });
  }
}

/** `24-bit/192 kHz` as `24-bit / 192 kHz`. */
function spaced(format) {
  return format ? format.replace("/", " / ") : "";
}
