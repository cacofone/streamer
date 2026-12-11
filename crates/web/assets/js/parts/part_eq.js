// The equaliser bars: their markup, and the scale of their width for the screen.

const BARS = '<span class="part_eq" aria-hidden="true"><i class="part_eq__bar"></i><i class="part_eq__bar"></i><i class="part_eq__bar"></i></span>';

function fitBars() {
  const scale = window.devicePixelRatio || 1;
  const root = document.documentElement.style;
  root.setProperty("--bar-dp", `${(1 / scale).toFixed(5)}px`);
  root.setProperty("--bar-w", String(Math.max(2, Math.round(3 * scale))));
  root.setProperty("--bar-gap", String(Math.max(2, Math.round(4 * scale))));
}
