// The player bar: what plays, the buffer, the volume, the next station and the messages.
"use strict";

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

/** `24-bit/192 kHz` as `24-bit / 192 kHz`. */
function spaced(format) {
  return format ? format.replace("/", " / ") : "";
}

/** The small arrow between what the station sends and what the speaker gets. Its point is at the
 * middle of the height of a capital letter: the arrow stands on the baseline and is as tall as one. */
function chevron() {
  const span = document.createElement("span");
  span.className = "part_chevron";
  span.innerHTML = '<svg viewBox="0 0 6 10" aria-hidden="true"><path d="m1 1 4 4-4 4" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  return span;
}

/** What the station sends, what is sent to the speaker, and what happens in between: the
 * resolution is said once when it is the same on both sides. */
function drawMeta(now) {
  const format = spaced(now.quality || "");
  const source = [format, now.container].filter(Boolean).join(" · ");
  const sent = now.sent ? (now.sent.same ? "PCM" : `${now.sent.resolution} PCM`) : "";
  const path = now.path ? pathLabel(now.path) : "";
  const key = `${source}\n${sent}\n${path}\n${now.path ? now.path.kind : ""}\n${window.innerWidth}`;
  const meta = byId("deck_player__meta");
  const changed = now.path && now.path.detail ? `(${now.path.detail})` : "";
  meta.title = [source, sent && `→ ${sent}`, path, changed].filter(Boolean).join("  ");
  // only a change is drawn: the line is read on every update
  if (meta.dataset.key === key) return;
  meta.dataset.key = key;
  const line = document.createElement("span");
  line.className = "module_now_playing__meta_text";
  const roll = document.createElement("span");
  roll.className = "module_now_playing__roll";
  const one = document.createElement("span");
  one.append(source);
  if (sent) one.append(chevron(), sent);
  roll.append(one);
  line.append(roll);
  const nodes = [line];
  if (path) {
    const mark = document.createElement("span");
    mark.className = `part_path_marker as_${now.path.kind.replace("-", "_")}`;
    if (now.path.kind !== "converted") mark.innerHTML = '<svg><use href="#icon_check"/></svg>';
    mark.append(path);
    nodes.push(mark);
  }
  meta.classList.remove("is_scrolling");
  meta.replaceChildren(...nodes);
  rollIfWider(meta, line, roll, one, key);
}

/** A text that does not fit its place moves from right to left and comes round again after a gap, with the rest of
 * the line (the way the audio is sent) staying where it is. It stays still with reduced motion, as a cut-off line. */
function rollIfWider(box, place, roll, one, key) {
  if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  requestAnimationFrame(() => {
    if (box.dataset.key !== key || one.offsetWidth - place.clientWidth < 2) return;
    const copy = one.cloneNode(true);
    copy.setAttribute("aria-hidden", "true");
    roll.append(copy);
    const gap = parseFloat(getComputedStyle(roll).getPropertyValue("--gap")) || 48;
    const distance = one.offsetWidth + gap;
    // about 22 px a second while it moves; it holds a moment where it starts
    box.style.setProperty("--shift", `${-distance}px`);
    box.style.setProperty("--cycle", `${Math.max(8, distance / 22 / 0.8).toFixed(1)}s`);
    box.classList.add("is_scrolling");
  });
}

/** The line under the title. It is drawn again only when it changes, so that a long one can move
 * without being restarted by every update. The way the audio is sent stays where it is; on a phone
 * a text that does not fit rolls from right to left and comes round again after a gap. */
function drawSubtitle(text, path) {
  const sub = byId("deck_player__subtitle");
  const phone = isPhone();
  const key = `${phone}|${window.innerWidth}|${path ? path.kind : ""}|${text}`;
  if (sub.dataset.key === key) return;
  sub.dataset.key = key;
  sub.classList.remove("is_scrolling");
  const parts = [];
  if (path) {
    const mark = document.createElement("span");
    mark.className = `part_path_marker as_${path.kind.replace("-", "_")}`;
    mark.textContent = pathLabel(path);
    parts.push(mark);
    if (text) parts.push(Object.assign(document.createElement("span"), { className: "module_now_playing__separator", textContent: "·" }));
  }
  const tx = document.createElement("span");
  tx.className = "module_now_playing__tx";
  const roll = document.createElement("span");
  roll.className = "module_now_playing__roll";
  const one = document.createElement("span");
  one.textContent = text;
  roll.append(one);
  tx.append(roll);
  parts.push(tx);
  sub.replaceChildren(...parts);
  sub.title = path ? `${pathLabel(path)}${text ? ` · ${text}` : ""}` : text;
  if (phone) rollIfWider(sub, tx, roll, one, key);
}

function pathLabel(path) {
  if (path.kind === "direct") return "Direct";
  if (path.kind === "bit-perfect") return "Bit-perfect";
  // what changed (rate, depth) is in the tooltip of the line; the word is a plain "Resampled"
  return "Resampled";
}

function drawVolume(now) {
  const box = byId("deck_player__volume");
  box.classList.toggle("is_muted", now.muted);
  bar(byId("deck_player__volume_fill"), now.volume, null);
  if (now.volume == null) byId("deck_player__volume_hit").removeAttribute("aria-valuenow");
  else byId("deck_player__volume_hit").setAttribute("aria-valuenow", String(now.volume));
  byId("deck_player__volume_value").textContent = now.volume == null ? "" : String(now.volume);
  byId("deck_player__mute").firstElementChild.firstElementChild.setAttribute("href", now.muted ? "#icon_mute" : "#icon_vol");
  byId("deck_player__mute").setAttribute("aria-label", now.muted ? "Unmute" : "Mute");
}

function drawNext(now) {
  const next = now.next;
  // the row keeps its place when there is no next station, so nothing around it moves
  byId("deck_player__next").classList.toggle("is_idle", !next);
  if (!next) return;
  const counting = next.plays_in != null;
  byId("deck_player__next_name").textContent = next.name;
  bar(byId("deck_player__next_fill"), counting ? 100 : next.buffer, null);
  // one chip for both: the buffer filling, then the seconds until it is heard. The cancel
  // button keeps its place, dimmed, when it cannot be used, so nothing around it changes size.
  byId("deck_player__next_number").textContent = String(counting ? next.plays_in : next.buffer);
  byId("deck_player__next_unit").textContent = counting ? "s" : "%";
  byId("deck_player__cancel").disabled = !now.can_cancel;
}

/** Fills a bar `percent` wide; `level` shades it (a buffer is dim when it is nearly empty). */
function bar(fill, percent, level) {
  fill.style.width = `${Math.max(0, Math.min(100, percent || 0))}%`;
  fill.className = level ? `part_bar__fill is_${level}` : "part_bar__fill";
}

function bufferLevel(percent) {
  return percent >= 60 ? "good" : percent >= 30 ? "low" : "empty";
}

function showNotice(notice) {
  // On a phone the player card says it too (Switching to ..., Starts in ..., the state), so the pills for a
  // switch (Loading, Playing, Paused, Stopped) would only repeat it, one after the other. The volume is the
  // exception: the phone card has no number for it, so its pill is the only feedback.
  const feedback = /^(Volume \d+|Muted|Unmuted)$/.test(notice.text);
  if (notice.echo && !feedback) return;
  const element = byId("deck_player__notice");
  element.textContent = notice.text;
  element.className = `part_toast is_shown${notice.error ? " is_error" : ""}`;
  clearTimeout(noticeTimer);
  // time to read it, longer for an error, then it fades
  const hold = 3000 + 45 * notice.text.length + (notice.error ? 4000 : 0);
  noticeTimer = setTimeout(() => element.classList.remove("is_shown"), hold);
}
