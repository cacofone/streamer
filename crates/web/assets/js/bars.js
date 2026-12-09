// The equaliser bars in whole device pixels (see the .bars rule in the stylesheet).
"use strict";

function fitBars() {
  const scale = window.devicePixelRatio || 1;
  const root = document.documentElement.style;
  root.setProperty("--bar-dp", `${(1 / scale).toFixed(5)}px`);
  root.setProperty("--bar-w", String(Math.max(2, Math.round(3 * scale))));
  root.setProperty("--bar-gap", String(Math.max(2, Math.round(4 * scale))));
}
