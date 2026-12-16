// The featured station.

/** Shows `station` in the hero `root`; with none the hero hides. */
function drawHero(root, station) {
  root.classList.remove("is_pending");
  root.hidden = !station;
  if (!station) return;
  root.querySelector(".module_hero__eyebrow").textContent = station.hi_res ? "Featured Hi-Res Stream" : "Featured Stream";
  root.querySelector("h2").textContent = station.name;
  root.querySelector(".module_hero__sub").textContent = [spaced(station.format), station.container].filter(Boolean).join(" · ");
  setArt(root.querySelector(".module_hero__art"), station.name, station.logo);
}
