// The volume: every change is one level, whether it is a tap, a hold or a drag.
"use strict";

/** A press sends one step; holding it sends more, slowly at first and then steadily. A key press
 * (Enter or Space on the focused button) is a click without a pointer: it sends one step. */
function holdToRepeat(button, path) {
  let first = null;
  let repeat = null;
  const stop = () => {
    clearTimeout(first);
    clearInterval(repeat);
  };
  button.addEventListener("pointerdown", (event) => {
    if (button.disabled || event.button > 0) return;
    send(path);
    stop();
    first = setTimeout(() => {
      repeat = setInterval(() => send(path), 130);
    }, 450);
  });
  for (const name of ["pointerup", "pointercancel", "pointerleave"]) button.addEventListener(name, stop);
  button.addEventListener("click", (event) => {
    if (event.detail === 0) send(path);
  });
  button.addEventListener("contextmenu", (event) => event.preventDefault());
}

/** Dragging along the volume bar changes the volume by the levels the finger passes, one step for each
 * level, as soon as it is passed. A touch alone does not change it: it starts from the level it is at. */
function dragVolume(area) {
  let drag = null;
  const effective = () => drag.base + drag.sent;
  const pump = () => {
    if (!drag) return;
    const level = effective();
    if (drag.target > level) {
      send("/api/volume/up");
      drag.sent += 1;
    } else if (drag.target < level) {
      send("/api/volume/down");
      drag.sent -= 1;
    } else if (drag.released) {
      clearInterval(drag.timer);
      drag = null;
    }
  };
  area.addEventListener("pointerdown", (event) => {
    const volume = view ? view.now.volume : null;
    if (volume == null || event.button > 0) return;
    event.preventDefault();
    area.setPointerCapture(event.pointerId);
    const width = area.getBoundingClientRect().width || 1;
    // a level is as wide as the bar is for the 100 levels
    drag = { id: event.pointerId, startX: event.clientX, base: volume, sent: 0, target: volume, perLevel: width / 100, released: false };
    drag.timer = setInterval(pump, 80);
  });
  area.addEventListener("pointermove", (event) => {
    if (!drag || event.pointerId !== drag.id) return;
    const levels = Math.round((event.clientX - drag.startX) / drag.perLevel);
    drag.target = Math.max(0, Math.min(100, drag.base + levels));
  });
  const release = (event) => {
    if (!drag || event.pointerId !== drag.id) return;
    drag.released = true;
  };
  area.addEventListener("pointerup", release);
  area.addEventListener("pointercancel", release);
}

/** A click on a column goes best first (A to Z for text), then the other way, then back to the order of the playlist. */
