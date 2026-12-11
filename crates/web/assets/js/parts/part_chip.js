// A chip of the filter sheet.

function chip(label, pressed, onClick, extra) {
  return el(
    "button",
    { type: "button", className: "part_chip", attrs: { "aria-pressed": String(pressed) }, on: { click: onClick } },
    label,
    ...(extra ? [el("small", { textContent: extra })] : []),
  );
}
