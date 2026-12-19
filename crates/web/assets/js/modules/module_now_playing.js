// What plays: the title and the subtitle, which roll when they are wider than their box.
let width = window.innerWidth;
window.addEventListener("resize", () => (width = window.innerWidth));

/** What the station sends, what is sent to the speaker, and what happens in between: the
 * resolution is said once when it is the same on both sides. */
function drawMeta(meta, now) {
  const format = spaced(now.quality || "");
  const source = [format, now.container].filter(Boolean).join(" · ");
  const sent = now.sent ? (now.sent.same ? "PCM" : `${now.sent.resolution} PCM`) : "";
  const path = now.path ? pathLabel(now.path) : "";
  const key = `${source}\n${sent}\n${path}\n${now.path ? now.path.kind : ""}\n${width}`;
  const changed = now.path && now.path.detail ? `(${now.path.detail})` : "";
  meta.title = [source, sent && `→ ${sent}`, path, changed].filter(Boolean).join("  ");
  // only a change is drawn: the line is read on every update
  if (meta.dataset.key === key) return;
  meta.dataset.key = key;
  const line = document.createElement("span");
  line.className = "module_now_playing__meta_text";
  const roll = document.createElement("span");
  roll.className = "module_now_playing__roll";
  const one = document.createElement("span");
  one.append(source);
  if (sent) one.append(chevron(), sent);
  roll.append(one);
  line.append(roll);
  const nodes = [line];
  if (path) {
    const mark = document.createElement("span");
    mark.className = `part_path_marker as_${now.path.kind.replace("-", "_")}`;
    if (now.path.kind !== "converted") mark.innerHTML = '<svg><use href="#icon_check"/></svg>';
    mark.append(path);
    nodes.push(mark);
  }
  meta.classList.remove("is_scrolling");
  meta.replaceChildren(...nodes);
  rollIfWider(meta, line, roll, one, key);
}

/** A text that does not fit its place moves from right to left and comes round again after a gap, with the rest of
 * the line (the way the audio is sent) staying where it is. It stays still with reduced motion, as a cut-off line. */
function rollIfWider(box, place, roll, one, key) {
  if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  requestAnimationFrame(() => {
    if (box.dataset.key !== key || one.offsetWidth - place.clientWidth < 2) return;
    const copy = one.cloneNode(true);
    copy.setAttribute("aria-hidden", "true");
    roll.append(copy);
    const gap = parseFloat(getComputedStyle(roll).getPropertyValue("--gap")) || 48;
    const distance = one.offsetWidth + gap;
    // about 22 px a second while it moves; it holds a moment where it starts
    box.style.setProperty("--shift", `${-distance}px`);
    box.style.setProperty("--cycle", `${Math.max(8, distance / 22 / 0.8).toFixed(1)}s`);
    box.classList.add("is_scrolling");
  });
}

/** The line under the title. It is drawn again only when it changes, so that a long one can move
 * without being restarted by every update. The way the audio is sent stays where it is; on a phone
 * a text that does not fit rolls from right to left and comes round again after a gap. */
function drawSubtitle(sub, text, path) {
  const phone = isPhone();
  const key = `${phone}|${width}|${path ? path.kind : ""}|${text}`;
  if (sub.dataset.key === key) return;
  sub.dataset.key = key;
  sub.classList.remove("is_scrolling");
  const parts = [];
  if (path) {
    const mark = document.createElement("span");
    mark.className = `part_path_marker as_${path.kind.replace("-", "_")}`;
    mark.textContent = pathLabel(path);
    parts.push(mark);
    if (text) parts.push(Object.assign(document.createElement("span"), { className: "module_now_playing__separator", textContent: "·" }));
  }
  const tx = document.createElement("span");
  tx.className = "module_now_playing__tx";
  const roll = document.createElement("span");
  roll.className = "module_now_playing__roll";
  const one = document.createElement("span");
  one.textContent = text;
  roll.append(one);
  tx.append(roll);
  parts.push(tx);
  sub.replaceChildren(...parts);
  sub.title = path ? `${pathLabel(path)}${text ? ` · ${text}` : ""}` : text;
  if (phone) rollIfWider(sub, tx, roll, one, key);
}
