// The label of a path.

function pathLabel(path) {
  if (path.kind === "direct") return "Direct";
  if (path.kind === "bit-perfect") return "Bit-perfect";
  // what changed (rate, depth) is in the tooltip of the line; the word is a plain "Resampled"
  return "Resampled";
}
