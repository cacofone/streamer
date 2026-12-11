// The side bar on small screens.
"use strict";

function openSide() {
  byId("deck_side").classList.add("is_open");
  byId("frame_shell__side_scrim").hidden = false;
  // the list is what has been found; one more search runs while it is open
  send("/api/renderers/list");
}

function closeSide() {
  byId("deck_side").classList.remove("is_open");
  byId("frame_shell__side_scrim").hidden = true;
}
