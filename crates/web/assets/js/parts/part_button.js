// A chip: a choice, as a pill button.

function chip(label, pressed, onClick, extra) {
  return el(
    "button",
    { type: "button", className: "part_button as_pill", attrs: { "aria-pressed": String(pressed) }, on: { click: onClick } },
    label,
    ...(extra ? [el("small", { textContent: extra })] : []),
  );
}
