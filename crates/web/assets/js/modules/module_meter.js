// The meters of the player: the station that loads behind the one that plays (as_next), and the volume (as_volume) with
// its buttons that repeat while held.

/** The next station in the meter `root`: one value for both, the buffer filling, then the seconds until it is heard. */
function drawNext(root, next) {
  // the row keeps its place when there is no next station, so nothing around it moves
  root.classList.toggle("is_idle", !next);
  if (!next) return;
  const counting = next.plays_in != null;
  root.querySelector(".module_meter__name").textContent = next.name;
  bar(root.querySelector(".part_bar__fill"), counting ? 100 : next.buffer, null);
  root.querySelector(".module_meter__number").textContent = String(counting ? next.plays_in : next.buffer);
  root.querySelector(".module_meter__unit").textContent = counting ? "s" : "%";
}

/** The volume in the meter `root`. Locked, it is greyed out, still showing the volume it is locked on, and `hint` says why. */
function drawVolume(root, now, hint) {
  root.classList.toggle("is_locked", !!now.volume_locked);
  for (const element of root.querySelectorAll("button, .part_bar")) {
    if (hint) element.title = hint;
    else element.removeAttribute("title");
  }
  root.classList.toggle("is_muted", now.muted);
  bar(root.querySelector(".part_bar__fill"), now.volume, null);
  root.querySelector(".part_bar").setAttribute("aria-valuenow", String(now.volume ?? 0));
  const mute = root.querySelector(".module_meter__label .part_button");
  mute.firstElementChild.firstElementChild.setAttribute("href", now.muted ? "#icon_mute" : "#icon_vol");
  mute.setAttribute("aria-label", now.muted ? "Unmute" : "Mute");
}

/** A press calls `press` once; holding it calls it again, slowly at first and then steadily, unless `press` said no
 * (false). A key press (Enter or Space on the focused button) is a click without a pointer: it presses once. */
function holdToRepeat(button, press) {
  let first = null;
  let repeat = null;
  const stop = () => {
    clearTimeout(first);
    clearInterval(repeat);
  };
  button.addEventListener("pointerdown", (event) => {
    if (button.disabled || event.button > 0 || !press()) return;
    stop();
    first = setTimeout(() => {
      repeat = setInterval(press, 130);
    }, 450);
  });
  for (const name of ["pointerup", "pointercancel", "pointerleave"]) button.addEventListener(name, stop);
  button.addEventListener("click", (event) => {
    if (event.detail === 0) press();
  });
  button.addEventListener("contextmenu", (event) => event.preventDefault());
}
