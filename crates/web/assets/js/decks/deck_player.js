// The player bar: what plays, the buffer, the volume, the next station and the messages.

function drawPlayer() {
  const now = view.now;
  const hasRenderer = view.renderers.some((r) => r.active);
  for (const id of ["deck_player__pause", "deck_player__stop", "deck_player__volume_down", "deck_player__volume_up", "deck_player__mute"]) byId(id).disabled = !hasRenderer;

  byId("deck_player__spinner").hidden = !(now.phase === "loading" || now.phase === "resuming");
  let title = "Nothing playing";
  if (now.phase === "reading") title = "Reading the speaker...";
  else if (now.phase === "none") title = hasRenderer ? "Nothing playing" : "Choose a speaker";
  else if (now.title) title = now.title;
  byId("deck_player__title").textContent = title;

  const track = now.phase === "loading" ? null : now.track;
  const trackLine = track ? [track.headline, track.details].filter(Boolean).join(" · ") : "";
  const time = now.position ? (now.duration ? `${now.position} / ${now.duration}` : now.position) : "";
  const speaker = view.renderers.find((r) => r.active);
  let subText = trackLine || time || (speaker ? speaker.name : "");
  let subPath = null;
  // the name of the computer when it is known (the address is what was typed to get here, and says little)
  const named = !/^[\d.]+$|:/.test(location.hostname) ? location.hostname : view.host;
  byId("deck_head__topbar_sub").textContent = [named || location.host, speaker ? speaker.name : "No speaker"].join(" · ");
  // on a phone there is no row for the next station: what happens is said where the station is
  const next = now.next;
  if (next && isPhone()) {
    byId("deck_player__title").textContent = `Switching to ${next.name}`;
    subText = next.plays_in != null ? `Starts in ${next.plays_in} s` : `Getting ready · ${next.buffer}%`;
  }

  setArt(byId("deck_player__art"), now.title || "", now.logo);

  let word = "";
  let kind = "";
  if (now.phase === "loading") [word, kind] = ["Loading", "loading"];
  else if (now.phase === "resuming") [word, kind] = ["Resuming", "resuming"];
  else if (now.phase === "state") [word, kind] = [now.state || "", now.state || ""];
  // the word is the label of the bar beside it: while it plays the bar is the buffer, and "Buffer" says what it shows;
  // the other states (Loading, Paused, Stopped) say what is happening to it
  byId("deck_player__state").textContent = kind === "playing" ? "Buffer" : word;
  byId("deck_player__state").className = `module_buffer_line__state${kind ? ` is_${kind}` : ""}`;
  // on a phone the state has no row of its own: it is said under the title when it is not simply "playing"
  if (isPhone() && kind && kind !== "playing" && !now.next) {
    const said = word.charAt(0).toUpperCase() + word.slice(1);
    const filling = (kind === "loading" || kind === "resuming") && now.buffer != null ? `${now.buffer}%` : "";
    subText = [said, filling, subText].filter(Boolean).join(" · ");
  }
  // on a phone the line with the signal path is not there: it leads the line under the title
  if (isPhone() && now.path && !now.next) {
    subPath = now.path;
  }
  drawSubtitle(subText, subPath);
  byId("deck_player__pause").firstElementChild.firstElementChild.setAttribute(
    "href",
    now.pause_action === "pause" ? "#icon_pause" : "#icon_play",
  );
  byId("deck_player__pause").setAttribute("aria-label", now.pause_action === "pause" ? "Pause" : "Resume");

  // while the buffer fills for the start the bar shows how near it is to ready; afterwards, how much it holds
  const loading = now.buffer != null && now.buffer < 100;
  const shown = loading ? now.buffer : now.fullness;
  bar(byId("deck_player__buffer_fill"), shown, shown == null ? null : bufferLevel(shown));
  // the number is what the bar shows: the start-up fill, then how full the buffer is
  byId("deck_player__buffer_value").textContent = shown == null ? "" : `${shown}%`;

  drawMeta(now);
  drawVolume(now);
  drawNext(now);
}
