// The speakers in the player: swiping the player up makes it taller, and the speakers are listed in the room under its
// controls; a swipe down (or the handle) folds it again, and choosing a speaker leaves it open. The side bar stays the place of the settings and of the search.

const SWIPE = 40;

const speakersOpen = () => byId("deck_player__speakers").classList.contains("is_open");

function setSpeakers(open) {
  if (open) drawSpeakerList();
  byId("deck_player__speakers").classList.toggle("is_open", open);
  byId("deck_player__speakers").inert = !open;
  byId("deck_player").classList.toggle("is_with_speakers", open);
  byId("deck_player__grab").setAttribute("aria-expanded", String(open));
}

const openSpeakers = () => setSpeakers(true);
const closeSpeakers = () => setSpeakers(false);
const toggleSpeakers = () => setSpeakers(!speakersOpen());

function drawSpeakerList() {
  // the player stays open: the list shows the new speaker in use when the server says so
  const rows = speakerRows(view.renderers, { pick: (renderer) => !renderer.active && send(`/api/renderers/${renderer.index}`), load: loadSpeaker });
  byId("deck_player__speaker_list").replaceChildren(...(rows.length ? rows : [el("li", { className: "module_speaker_list__none", textContent: "No speakers found" })]));
}

/** A swipe up of the player opens the speakers, a swipe down closes them; the buttons, the volume and the list keep their own touches. */
function wireSpeakerSwipe() {
  const player = byId("deck_player");
  let startY = null;
  let startX = 0;
  player.addEventListener("pointerdown", (event) => {
    const own = event.target.closest("button, .module_meter.as_volume, .deck_player__speakers");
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
