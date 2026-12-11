// The art of a station: its logo, or its initials on a colour taken from its name.

function hue(text) {
  let hash = 0;
  for (const ch of text) hash = (hash * 31 + ch.codePointAt(0)) % 360;
  return hash;
}

function initials(name) {
  const words = name.replace(/[|·–-]/g, " ").split(/\s+/).filter(Boolean);
  return (words.length > 1 ? words[0][0] + words[1][0] : (words[0] || "?").slice(0, 2)).toUpperCase();
}

/** The artwork of a station: its logo over a colour made from its name, which shows without it. */
function setArt(element, name, logo) {
  // the player bar asks on every update: only a different station redraws the logo, so the image
  // that is shown is not thrown away and loaded again
  const key = logo || `name:${name}`;
  if (element.dataset.art === key) return;
  element.dataset.art = key;
  element.classList.remove("is_with_logo");
  element.style.setProperty("--hue", hue(name));
  const mark = document.createElement("span");
  mark.className = "part_art__initials";
  mark.textContent = name ? initials(name) : "♪";
  const parts = [mark];
  if (logo) {
    const image = document.createElement("img");
    image.alt = "";
    image.loading = "lazy";
    image.referrerPolicy = "no-referrer";
    image.src = logo;
    // the colour and the initials show until the logo has arrived, or for good when it does not
    image.className = "part_art__logo";
    image.addEventListener("load", () => {
      image.classList.add("is_loaded");
      element.classList.add("is_with_logo");
    });
    image.addEventListener("error", () => image.remove());
    parts.push(image);
  }
  element.replaceChildren(...parts);
}
