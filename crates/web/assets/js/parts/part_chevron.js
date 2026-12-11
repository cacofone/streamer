// The chevron between the parts of a path.

/** The small arrow between what the station sends and what the speaker gets. Its point is at the
 * middle of the height of a capital letter: the arrow stands on the baseline and is as tall as one. */
function chevron() {
  const span = document.createElement("span");
  span.className = "part_chevron";
  span.innerHTML = '<svg viewBox="0 0 6 10" aria-hidden="true"><path d="m1 1 4 4-4 4" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  return span;
}
