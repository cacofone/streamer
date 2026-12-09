// The side bar on small screens.
"use strict";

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
