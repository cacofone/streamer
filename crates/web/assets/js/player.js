// The player bar: what plays, the buffer, the volume, the next station and the messages.
"use strict";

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
  // the word is the label of the bar beside it: while it plays the bar is the buffer, and "Buffer" says what it shows;
  // the other states (Loading, Paused, Stopped) say what is happening to it
  byId("state").textContent = kind === "playing" ? "Buffer" : word;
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
  // the number is what the bar shows: the start-up fill, then how full the buffer is
  byId("buffer-val").textContent = shown == null ? "" : `${shown}%`;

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
  const key = `${source}\n${sent}\n${path}\n${now.path ? now.path.kind : ""}\n${window.innerWidth}`;
  const meta = byId("meta");
  const changed = now.path && now.path.detail ? `(${now.path.detail})` : "";
  meta.title = [source, sent && `→ ${sent}`, path, changed].filter(Boolean).join("  ");
  // only a change is drawn: the line is read on every update
  if (meta.dataset.key === key) return;
  meta.dataset.key = key;
  const line = document.createElement("span");
  line.className = "meta-text";
  const roll = document.createElement("span");
  roll.className = "roll";
  const one = document.createElement("span");
  one.append(source);
  if (sent) one.append(chevron(), sent);
  roll.append(one);
  line.append(roll);
  const nodes = [line];
  if (path) {
    const mark = document.createElement("span");
    mark.className = `path ${now.path.kind}`;
    if (now.path.kind !== "converted") mark.innerHTML = '<svg><use href="#i-check"/></svg>';
    mark.append(path);
    nodes.push(mark);
  }
  meta.classList.remove("scrolls");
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
    box.classList.add("scrolls");
  });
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
  if (phone) rollIfWider(sub, tx, roll, one, key);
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
  const feedback = /^(Volume \d+|Muted|Unmuted)$/.test(notice.text);
  if (notice.echo && !feedback) return;
  const element = byId("notice");
  element.textContent = notice.text;
  element.className = `toast show${notice.error ? " error" : ""}`;
  clearTimeout(noticeTimer);
  // time to read it, longer for an error, then it fades
  const hold = 3000 + 45 * notice.text.length + (notice.error ? 4000 : 0);
  noticeTimer = setTimeout(() => element.classList.remove("show"), hold);
}
