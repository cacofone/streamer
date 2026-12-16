// The speakers of the side bar, as a slim list: the names, A to Z. Only the speaker that was clicked opens, to show how it is
// set and the button of its settings; the others are one line each, so the list stays short however many there are.

function sortedByName(renderers) {
  return [...renderers].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
}

/** Opens the row of the selected speaker and folds the others, in place, so that the change is animated. */
function syncSpeakerSelection() {
  for (const li of byId("deck_side__speakers").children) {
    const selected = li.dataset.name === selectedSpeaker;
    li.classList.toggle("is_selected", selected);
    const more = li.querySelector(".module_speaker_list__more");
    if (more) {
      more.classList.toggle("is_open", selected);
      more.inert = !selected;
    }
  }
}

/** The folded part of a row: its details and its settings, there always so that they can unfold with an animation. */
function speakerMore(renderer, selected) {
  const more = el("div", { className: `module_speaker_list__more${selected ? " is_open" : ""}` }, el("div", { className: "module_speaker_list__more_inner" }, ...[speakerDetails(renderer), settingsRow(renderer)].filter(Boolean)));
  more.inert = !selected;
  return more;
}

/** The rows of the speakers. With `pick` (the player) they are plain rows; without (the side bar) a row opens, when it is clicked, to its details and settings. */
function speakerRows(renderers, pick) {
  return sortedByName(renderers).map((renderer) => {
    const selected = !pick && selectedSpeaker === renderer.name;
    const row = el(
      "li",
      { className: `${renderer.active ? "is_active" : ""}${selected ? " is_selected" : ""}`.trim(), dataset: { name: renderer.name } },
      el("div", { className: "module_speaker_list__head" }, speakerButton(renderer, pick), loadButton(renderer)),
    );
    if (!pick) row.append(speakerMore(renderer, selected));
    return row;
  });
}
