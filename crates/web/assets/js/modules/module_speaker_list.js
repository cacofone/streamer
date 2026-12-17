// The speakers of the side bar, as a slim list: the names, A to Z. Only the speaker that was clicked opens, to show how it is
// set and the button of its settings; the others are one line each, so the list stays short however many there are.

function sortedByName(renderers) {
  return [...renderers].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
}

/** Opens the row of the speaker named `selected` in `list` and folds the others, in place, so that the change is animated. */
function syncSpeakerSelection(list, selected) {
  for (const li of list.children) {
    const open = li.dataset.name === selected;
    li.classList.toggle("is_selected", open);
    const more = li.querySelector(".module_speaker_list__more");
    if (more) {
      more.classList.toggle("is_open", open);
      more.inert = !open;
    }
  }
}

/** The folded part of a row: its details and its settings, there always so that they can unfold with an animation. */
function speakerMore(renderer, selected, on) {
  const more = el("div", { className: `module_speaker_list__more${selected ? " is_open" : ""}` }, el("div", { className: "module_speaker_list__more_inner" }, ...[speakerDetails(renderer), settingsRow(renderer, on.formats, on.settings)].filter(Boolean)));
  more.inert = !selected;
  return more;
}

/** The rows of the speakers; `on.load` loads one. With `on.pick` (the player) they are plain rows that a touch picks; without (the
 * side bar) a click calls `on.select`, and the row of `on.selected` opens to its details and settings (`on.formats`, `on.settings`). */
function speakerRows(renderers, on) {
  return sortedByName(renderers).map((renderer) => {
    const selected = !on.pick && on.selected === renderer.name;
    const row = el(
      "li",
      { className: `util_interactive${renderer.active ? " is_active" : ""}${selected ? " is_selected" : ""}`, dataset: { name: renderer.name } },
      el("div", { className: "module_speaker_list__head" }, speakerButton(renderer, on.pick, on.select), loadButton(renderer, on.load)),
    );
    if (!on.pick) row.append(speakerMore(renderer, selected, on));
    return row;
  });
}
