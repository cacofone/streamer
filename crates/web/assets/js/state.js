// The page. It draws what the server says the player shows, and sends what is clicked. Nothing is decided
// here: every button is a request to the player, and what comes of it arrives as a new state.
//
// The page is the files of this folder, loaded in the order index.html lists them. They are plain scripts that
// share one scope: this file has the state and the helpers, the others draw one part each, and main.js starts.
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
