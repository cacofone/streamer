// A speaker of the side bar.

function speakerButton(renderer, className) {
  const button = el("button", { type: "button", className: `${className}${renderer.active ? " is_active" : ""}`.trim() });
  if (className) {
    button.append(
      el(
        "span",
        { className: "module_speaker_row__who" },
        el("span", { className: "part_dot" }),
        el("span", { className: "module_speaker_row__names", title: renderer.model || "" }, el("b", { textContent: renderer.name })),
      ),
    );
  } else {
    button.textContent = renderer.name;
  }
  button.addEventListener("click", () => {
    closeSide();
    send(`/api/renderers/${renderer.index}`);
  });
  return button;
}
