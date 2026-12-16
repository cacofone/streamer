// The player bar: what plays, the buffer, the volume, the next station and the messages.

/** The station that is selected in this interface while nothing plays: it replaces the station in the player, and Play
 * starts it. Nothing is sent to the server by selecting (A1). Null while a station plays, is paused or starts. */
function restingSelection() {
  if (!selectedUrl || !view) return null;
  const now = view.now;
  const atRest = now.phase === "none" || (now.phase === "state" && (now.state === "stopped" || now.state === "idle"));
  if (!atRest || now.next) return null;
  const station = stations.find((s) => s.url === selectedUrl);
  return station && station.name !== now.title ? station : null;
}

function drawPlayer() {
  const real = view.now;
  const chosen = restingSelection();
  // the chosen station is shown in place of the one the player had: its name and logo, no stale song or art
  const now = chosen ? { ...real, title: chosen.name, logo: chosen.logo || null, track: null, quality: null, container: chosen.container || null } : real;
  const speaker = view.renderers.find((r) => r.active);
  const hasRenderer = Boolean(speaker);
  for (const id of ["deck_player__pause", "deck_player__stop", "deck_player__volume_down", "deck_player__volume_up", "deck_player__mute"]) byId(id).disabled = !hasRenderer;

  // there is nothing to stop when the speaker is stopped or idle, or nothing is loaded: the button is greyed out
  const atRest = now.phase === "none" || (now.phase === "state" && (now.state === "stopped" || now.state === "idle"));
  byId("deck_player__stop").disabled = !hasRenderer || atRest;
  // with no station there is nothing to play or resume: "Select a station" is what the page asks for
  // paused with no speaker (the speaker is gone, K1): Play is disabled until a speaker is loaded
  const pausedWithoutSpeaker = !hasRenderer && now.phase === "state" && now.state === "paused";
  byId("deck_player__pause").disabled = !hasRenderer || (!now.title && now.phase !== "reading");
  // one change at a time: while a station starts or a switch is under way, Play/Pause is inactive and says why
  const changing = now.phase === "loading" ? now.title : now.next ? now.next.name : null;
  byId("deck_player__pause").classList.toggle("is_inactive", !!changing);
  byId("deck_player__pause").setAttribute("aria-disabled", String(!!changing));
  byId("deck_player__pause").title = changing ? `Wait until ${changing} plays` : "Pause / resume (p)";

  byId("deck_player__spinner").hidden = !(now.phase === "loading" || now.phase === "resuming");
  // the first line is the station and the second the speaker, always; what is missing says what to choose, and when
  // both are missing only the station is asked for, so the two lines do not say the same thing twice
  let title = now.title || (stationsLoading ? "Loading stations..." : "Select a station");
  if (now.phase === "reading") title = "Reading the speaker...";
  byId("deck_player__title").textContent = title;

  const track = now.phase === "loading" ? null : now.track;
  const trackLine = track ? [track.headline, track.details].filter(Boolean).join(" · ") : "";
  // the speaker is always the line under the station; the song follows it, when the station tells one
  // no time: speakers report it differently (or not at all), and for a live station it only says how long ago it was
  // started. A stream that is stopped or paused says that instead (on a phone the state is added below, for every state)
  const foreignWord = now.phase === "state" && now.state === "playing" && now.paused_because ? now.paused_because : "";
  const stateWord = now.phase === "state" && now.state && now.state !== "playing" && !isPhone() ? [now.state.charAt(0).toUpperCase() + now.state.slice(1), now.paused_because].filter(Boolean).join(": ") : "";
  const heldWord = foreignWord || stateWord;
  let subText = [speaker ? speaker.name : "", trackLine || heldWord].filter(Boolean).join(" · ");
  // a missing speaker is asked for under the station, but not when the station is asked for as well; with no station the line is only the speaker
  // while the remembered speaker is looked for, and when none is found, the speaker line says so (S2e, S3)
  if (!speaker && view.search === "connecting" && view.connecting_to) subText = `Looking for ${view.connecting_to}...`;
  else if (!speaker && view.search === "idle" && !view.renderers.length) subText = "No speakers found";
  else if (!speaker) subText = now.title ? (pausedWithoutSpeaker ? `Paused${now.paused_because ? `: ${now.paused_because}` : ""} · Select a speaker` : "Select a speaker") : "";
  else if (!now.title) subText = speaker.name;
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
  if (now.phase === "loading") [word, kind] = ["Buffering", "loading"];
  else if (now.reconnecting && now.phase === "state" && now.state === "playing") [word, kind] = ["Reconnecting", "loading"];
  else if (now.starved && now.phase === "state" && now.state === "playing") [word, kind] = ["Buffering", "loading"];
  else if (now.phase === "resuming") [word, kind] = ["Resuming", "resuming"];
  else if (now.phase === "state") [word, kind] = [now.state || "", now.state || ""];
  // the word is the label of the bar beside it, and the bar is the buffer: it says "Buffer", whatever the speaker does.
  // Only the start (Loading, Resuming) is a word about the buffer, which is what fills then
  const aboutBuffer = kind === "loading" || kind === "resuming";
  byId("deck_player__state").textContent = aboutBuffer ? word : "Buffer";
  // a speaker set to Direct fetches the stream itself: there is no buffer here, so nothing about one is shown
  byId("deck_player__state").closest(".module_buffer_line").classList.toggle("is_direct", !!speaker && speaker.playback === "direct");
  byId("deck_player__state").className = `module_buffer_line__state${kind === "playing" || aboutBuffer ? ` is_${kind}` : ""}`;
  // on a phone the state has no row of its own: it is said under the title when it is not simply "playing"
  if (isPhone() && kind && kind !== "playing" && !now.next) {
    const said = word.charAt(0).toUpperCase() + word.slice(1) + (now.paused_because ? `: ${now.paused_because}` : "");
    const filling = (kind === "loading" || kind === "resuming") && now.buffer != null ? `${now.buffer}%` : "";
    subText = [said, filling, subText].filter(Boolean).join(" · ");
  }
  // on a phone the line with the signal path is not there: it leads the line under the title
  if (isPhone() && now.path && !now.next) {
    subPath = now.path;
  }
  drawSubtitle(byId("deck_player__subtitle"), subText, subPath);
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

  drawMeta(byId("deck_player__meta"), now);
  drawVolume(byId("deck_player__volume"), now, now.volume_locked ? lockedVolume(false) : "");
  drawNext(byId("deck_player__next"), now.next);
}

/** Why the volume cannot change: the speaker does not allow it while it is stopped (V2); "" when no speaker is in use, unless `any`. */
function lockedVolume(any) {
  const speaker = view.renderers.find((r) => r.active);
  return speaker || any ? `${speaker ? speaker.name : "The speaker"} does not allow volume changes while it is stopped` : "";
}

/** Sends a volume or mute change, unless the speaker does not allow it while it is stopped: then the notice N2 shows, every
 * time, nothing is sent, and the answer is false. The notice belongs to this interface only. */
function sendVolume(path) {
  if (view && view.now.volume_locked) {
    showNotice({ id: -1, text: lockedVolume(true) });
    return false;
  }
  send(path);
  return true;
}

function showNotice(notice) {
  // On a phone the player card says it too (Switching to ..., Starts in ..., the state), so the pills for a
  // switch (Loading, Playing, Paused, Stopped) would only repeat it, one after the other. The volume is the
  // exception: the phone card has no number for it, so its pill is the only feedback.
  const feedback = /^(Volume \d+|Muted|Unmuted)$/.test(notice.text);
  if (notice.echo && !feedback) return;
  toast(byId("deck_player__notice"), notice.text, notice.error);
}
