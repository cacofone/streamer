// The speakers in the player: swiping the player up makes it taller, and the speakers are listed in the room under its
// controls; a swipe down (or the handle) folds it again, and choosing a speaker leaves it open. The side bar stays the place of the settings and of the search.

const SWIPE = 40;

const speakersOpen = () => byId("deck_player__speakers").classList.contains("is_open");

function setSpeakers(open) {
  if (open) drawSpeakerList();
  byId("deck_player__speakers").classList.toggle("is_open", open);
  byId("deck_player__speakers").inert = !open;
  byId("deck_player").classList.toggle("has_speakers", open);
  byId("deck_player__grab").setAttribute("aria-expanded", String(open));
}

const openSpeakers = () => setSpeakers(true);
const closeSpeakers = () => setSpeakers(false);
const toggleSpeakers = () => setSpeakers(!speakersOpen());

function drawSpeakerList() {
  const rows = sortedByName(view.renderers).map(speakerPick);
  byId("deck_player__speaker_list").replaceChildren(...(rows.length ? rows : [el("li", { className: "module_speaker_pick__none", textContent: "No speakers found" })]));
}

/** One speaker as a row of the list, as a station is: its tile, its name and what a touch does (the speaker in use has the same button, in the accent colour). */
function speakerPick(renderer) {
  const row = el(
    "button",
    {
      type: "button",
      className: `module_speaker_pick__row${renderer.active ? " is_active" : ""}`,
      disabled: renderer.not_found,
      attrs: { "aria-current": String(renderer.active) },
      // the player stays open: the list shows the new speaker in use when the server says so
      on: { click: () => !renderer.active && send(`/api/renderers/${renderer.index}`) },
    },
    el("span", { className: "module_speaker_pick__dot" }),
    el("span", { className: "module_speaker_pick__name", textContent: renderer.name }),
    el("span", { className: "module_speaker_pick__tail", innerHTML: `<svg><use href="#icon_load"/></svg>` }),
  );
  if (renderer.not_found) row.querySelector(".module_speaker_pick__name").append(el("small", { textContent: "Not found" }));
  return el("li", {}, row);
}

/** A swipe up of the player opens the speakers, a swipe down closes them; the buttons, the volume and the list keep their own touches. */
function wireSpeakerSwipe() {
  const player = byId("deck_player");
  let startY = null;
  let startX = 0;
  player.addEventListener("pointerdown", (event) => {
    const own = event.target.closest("button, .module_volume_meter, .deck_player__speakers");
    startY = isPhone() && (!own || own.id === "deck_player__grab") ? event.clientY : null;
    startX = event.clientX;
  });
  player.addEventListener("pointermove", (event) => {
    if (startY === null) return;
    const up = startY - event.clientY;
    if (Math.abs(up) <= SWIPE || Math.abs(up) <= Math.abs(event.clientX - startX)) return;
    startY = null;
    if (up > 0) openSpeakers();
    else closeSpeakers();
  });
  for (const end of ["pointerup", "pointercancel"]) player.addEventListener(end, () => (startY = null));
}
