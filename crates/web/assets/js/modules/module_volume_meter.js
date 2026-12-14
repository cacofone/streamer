// The volume: its meter, the buttons that repeat while held, and the drag.

/** Sends a volume or mute change, unless the speaker does not allow it while it is stopped (V2): then the notice N2
 * shows, every time, and nothing is sent. The notice belongs to this interface only. */
function sendVolume(path) {
  if (view && view.now.volume_locked) {
    const speaker = view.renderers.find((r) => r.active);
    showNotice({ id: -1, text: `${speaker ? speaker.name : "The speaker"} does not allow volume changes while it is stopped` });
    return;
  }
  send(path);
}

function drawVolume(now) {
  const box = byId("deck_player__volume");
  // locked: greyed out, still showing the volume it is locked on, with a hint that says why
  box.classList.toggle("is_locked", !!now.volume_locked);
  const speaker = view.renderers.find((r) => r.active);
  const hint = now.volume_locked && speaker ? `${speaker.name} does not allow volume changes while it is stopped` : "";
  for (const id of ["deck_player__mute", "deck_player__volume_down", "deck_player__volume_up", "deck_player__volume_hit"]) {
    if (hint) byId(id).title = hint;
    else byId(id).removeAttribute("title");
  }
  box.classList.toggle("is_muted", now.muted);
  bar(byId("deck_player__volume_fill"), now.volume, null);
  if (now.volume == null) byId("deck_player__volume_hit").removeAttribute("aria-valuenow");
  else byId("deck_player__volume_hit").setAttribute("aria-valuenow", String(now.volume));
  byId("deck_player__volume_value").textContent = now.volume == null ? "" : String(now.volume);
  byId("deck_player__mute").firstElementChild.firstElementChild.setAttribute("href", now.muted ? "#icon_mute" : "#icon_vol");
  byId("deck_player__mute").setAttribute("aria-label", now.muted ? "Unmute" : "Mute");
}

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
    sendVolume(path);
    if (view && view.now.volume_locked) return;
    stop();
    first = setTimeout(() => {
      repeat = setInterval(() => send(path), 130);
    }, 450);
  });
  for (const name of ["pointerup", "pointercancel", "pointerleave"]) button.addEventListener(name, stop);
  button.addEventListener("click", (event) => {
    if (event.detail === 0) sendVolume(path);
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
      sendVolume("/api/volume/up");
      drag.sent += 1;
    } else if (drag.target < level) {
      sendVolume("/api/volume/down");
      drag.sent -= 1;
    } else if (drag.released) {
      clearInterval(drag.timer);
      drag = null;
    }
  };
  area.addEventListener("pointerdown", (event) => {
    const volume = view ? view.now.volume : null;
    if (volume == null || event.button > 0) return;
    if (view.now.volume_locked) return sendVolume("/api/volume/up");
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
