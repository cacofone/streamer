// A bar that fills to a percent, and the level its colour shows.

/** Fills a bar `percent` wide; `level` shades it (a buffer is dim when it is nearly empty). */
function bar(fill, percent, level) {
  fill.style.transform = `scaleX(${Math.max(0, Math.min(100, percent || 0)) / 100})`;
  fill.className = level ? `part_bar__fill is_${level}` : "part_bar__fill";
}

function bufferLevel(percent) {
  return percent >= 60 ? "good" : percent >= 30 ? "low" : "empty";
}
