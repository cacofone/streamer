// The station that loads behind the one that plays.

function drawNext(now) {
  const next = now.next;
  // the row keeps its place when there is no next station, so nothing around it moves
  byId("deck_player__next").classList.toggle("is_idle", !next);
  if (!next) return;
  const counting = next.plays_in != null;
  byId("deck_player__next_name").textContent = next.name;
  bar(byId("deck_player__next_fill"), counting ? 100 : next.buffer, null);
  // one chip for both: the buffer filling, then the seconds until it is heard. Stop is the way
  // out of a switch (one change at a time).
  byId("deck_player__next_number").textContent = String(counting ? next.plays_in : next.buffer);
  byId("deck_player__next_unit").textContent = counting ? "s" : "%";
}
