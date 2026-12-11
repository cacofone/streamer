// The featured station.

/** Fetches the station to feature. */
async function loadFeatured() {
  try {
    const response = await fetch("/api/featured");
    featured = await response.json();
    drawHero();
  } catch {
    // the page is drawn again at the next change
  }
}

function drawHero() {
  const hero = byId("deck_head__hero");
  hero.classList.remove("is_pending");
  hero.hidden = !featured;
  if (!featured) return;
  byId("deck_head__hero_eyebrow").textContent = featured.hi_res ? "Featured Hi-Res Stream" : "Featured Stream";
  byId("deck_head__hero_title").textContent = featured.name;
  byId("deck_head__hero_sub").textContent = [spaced(featured.format), featured.container].filter(Boolean).join(" · ");
  setArt(byId("deck_head__hero_art"), featured.name, featured.logo);
  byId("frame_glow").style.setProperty("--hue", hue(featured.name));
}
