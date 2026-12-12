// The speakers of the side bar, as a slim list: the names, A to Z. Only the speaker in use opens, to show how it is
// set and the button of its settings; the others are one line each, so the list stays short however many there are.

function sortedByName(renderers) {
  return [...renderers].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
}

function speakerPicker(renderers) {
  return sortedByName(renderers).map((renderer) =>
    el(
      "li",
      { className: renderer.active ? "is_active" : "" },
      speakerButton(renderer, "module_speaker_row"),
      ...(renderer.active ? [settingsRow(renderer)] : []),
    ),
  );
}
