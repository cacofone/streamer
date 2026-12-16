// The toast: a message that shows for a while.

const TOAST_MS = 4000;

/** Shows `text` in the toast `element`; `error` warns. It stays for TOAST_MS (4 s, the limit NOTICE of the core), then it fades. */
function toast(element, text, error) {
  element.textContent = text;
  element.className = `part_toast is_shown${error ? " is_error" : ""}`;
  clearTimeout(element.timer);
  element.timer = setTimeout(() => element.classList.remove("is_shown"), TOAST_MS);
}
