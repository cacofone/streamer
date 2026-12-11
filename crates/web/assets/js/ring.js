// The ring round the play button of the station that loads: the buffer fills its first half, a countdown the second.
"use strict";

/** The station that loads, and how full its buffer is (in percent; none when it is not known). */
function loadingNow() {
  if (!view) return null;
  const now = view.now;
  // a station that loads behind the one that plays
  if (now.next) return { name: now.next.name, percent: now.next.buffer, playsIn: now.next.plays_in };
  // a station that was just asked for, with nothing playing yet: the renderer has no state to show
  if (now.phase === "loading" && !now.state && now.title) return { name: now.title, percent: now.buffer };
  return null;
}

/** How long the second half of the ring, the countdown to the station being heard, takes when nothing says. */
const COUNTDOWN_MS = 3000;

/**
 * Sets how far the ring goes. The first half is the buffer of this program filling; the second half is the countdown
 * to the station playing. It never goes back: a lower reading, or none, leaves it where it is.
 */
function setRing(card, loading) {
  const rings = card.querySelectorAll(".part_ring");
  const set = (value, spin, milliseconds) => {
    for (const ring of rings) {
      ring.classList.toggle("is_spinning", spin);
      ring.style.transition = milliseconds ? `--p ${milliseconds}ms linear, opacity var(--dur-ring-fade) ease` : "";
      ring.style.setProperty("--p", value);
    }
  };
  // a buffer that is never read (a speaker that fetches the station itself) is shown as an arc that turns
  if (loading.percent == null && card.bufferPercent == null) return set(25, true, 0);
  card.bufferPercent = Math.max(loading.percent ?? 0, card.bufferPercent ?? 0);
  if (card.bufferPercent < 100) {
    // the first half: 0 to 100 percent of the buffer is 12 o'clock to 6 o'clock
    return set(Math.max(card.bufferPercent / 2, 2), false, 0);
  }
  // the second half: the countdown. With the seconds to go it follows them; without, it runs for a fixed time and waits
  // at the end for the renderer to say it plays
  if (loading.playsIn != null) {
    card.countdownTotal = Math.max(card.countdownTotal ?? 0, loading.playsIn, 1);
    const done = 1 - loading.playsIn / card.countdownTotal;
    return set(Math.min(50 + 50 * done, 99), false, 0);
  }
  if (!card.countdownStarted) {
    card.countdownStarted = true;
    set(99, false, COUNTDOWN_MS);
  }
}

/** How long the ring waits for the renderer to say it plays, once the station is not loading any more. */
const RING_WAIT_MS = 6000;
/** How long the fade takes, as --dur-ring-fade says. */
const RING_FADE_MS = 500;

/** Marks the card of the station that loads, and lets the ring of the one that has stopped loading finish. */
function markLoading() {
  const loading = loadingNow();
  for (const card of byId("deck_library__grid").children) {
    if (loading && card.dataset.name === loading.name) {
      const waiting = card.classList.contains("is_finishing") && !card.classList.contains("is_fading");
      if (!card.classList.contains("is_loading") && !waiting) {
        // a new start: the ring begins again at the top, without sweeping back from the last one
        card.bufferPercent = null;
        card.countdownTotal = null;
        card.countdownStarted = false;
        for (const ring of card.querySelectorAll(".part_ring")) {
          ring.style.transition = "none";
          ring.style.setProperty("--p", 0);
          void ring.offsetWidth;
          ring.style.transition = "";
        }
      }
      clearTimeout(card.ringTimer);
      card.classList.remove("is_finishing", "is_fading");
      card.classList.add("is_loading");
      setRing(card, loading);
    } else if (card.classList.contains("is_loading")) {
      endLoading(card);
    } else if (card.classList.contains("is_finishing") && !card.classList.contains("is_fading") && card.classList.contains("is_playing")) {
      completeRing(card);
    }
  }
}

/** The station is not loading any more: the ring stays where it is until the renderer plays it (or gives up waiting). */
function endLoading(card) {
  card.classList.remove("is_loading");
  card.classList.add("is_finishing");
  clearTimeout(card.ringTimer);
  if (card.classList.contains("is_playing")) return completeRing(card);
  card.ringTimer = setTimeout(() => fadeRing(card), RING_WAIT_MS);
}

/** It plays: the ring is completed, and fades. */
function completeRing(card) {
  clearTimeout(card.ringTimer);
  for (const ring of card.querySelectorAll(".part_ring")) {
    ring.classList.remove("is_spinning");
    // the countdown ends: the rest of the circle is closed quickly
    ring.style.transition = "--p var(--dur-ring-close) linear, opacity var(--dur-ring-fade) ease";
    ring.style.setProperty("--p", 100);
  }
  fadeRing(card);
}

function fadeRing(card) {
  card.classList.add("is_fading");
  card.ringTimer = setTimeout(() => card.classList.remove("is_finishing", "is_fading"), RING_FADE_MS);
}
