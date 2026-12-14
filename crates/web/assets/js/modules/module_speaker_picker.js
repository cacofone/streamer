// The speakers of the side bar, as a slim list: the names, A to Z. Only the speaker that was clicked opens, to show how it is
// set and the button of its settings; the others are one line each, so the list stays short however many there are.

function sortedByName(renderers) {
  return [...renderers].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
}

function speakerPicker(renderers) {
  return sortedByName(renderers).map((renderer) => {
    const selected = selectedSpeaker === renderer.name;
    // a row opens only when it is clicked: loading a speaker does not open it
    const open = selected;
    return el(
      "li",
      { className: `${renderer.active ? "is_active" : ""}${selected ? " is_selected" : ""}`.trim() },
      el("div", { className: "module_speaker_head" }, speakerButton(renderer, "module_speaker_row"), loadButton(renderer)),
      ...(open ? [speakerDetails(renderer), settingsRow(renderer)].filter(Boolean) : []),
    );
  });
}
