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
    const more = li.querySelector(".module_speaker_more");
    if (more) {
      more.classList.toggle("is_open", selected);
      more.inert = !selected;
    }
  }
}

function speakerPicker(renderers) {
  return sortedByName(renderers).map((renderer) => {
    const selected = selectedSpeaker === renderer.name;
    // a row opens only when it is clicked: loading a speaker does not open it
    // the details and the settings are always there, folded: they unfold when the row is clicked, so the change can be animated
    const more = el("div", { className: `module_speaker_more${selected ? " is_open" : ""}` }, el("div", { className: "module_speaker_more__inner" }, ...[speakerDetails(renderer), settingsRow(renderer)].filter(Boolean)));
    more.inert = !selected;
    return el(
      "li",
      { className: `${renderer.active ? "is_active" : ""}${selected ? " is_selected" : ""}`.trim(), dataset: { name: renderer.name } },
      el("div", { className: "module_speaker_head" }, speakerButton(renderer, "module_speaker_row"), loadButton(renderer)),
      more,
    );
  });
}
