// The start. It loads last.

// the header of the list is "stuck" while it floats at the top: the page then makes it flat and
// as wide as the page. The marker above it tells when it has scrolled out of view.
new IntersectionObserver(
  ([entry]) => {
    const floating = !entry.isIntersecting && entry.boundingClientRect.top < (entry.rootBounds?.top ?? 0);
    byId("deck_library__list_head").classList.toggle("is_stuck", floating);
  },
  { root: document.querySelector(".frame_main") },
).observe(byId("deck_library__list_sentinel"));

new ResizeObserver(fitScrollbar).observe(document.querySelector(".deck_library"));

window.addEventListener("resize", fitScrollbar);

// a change of zoom or of screen changes the scale of the equaliser bars
fitBars();

window.addEventListener("resize", fitBars);

wire();

loadFeatured();

loadTypes();

loadStations();

connect();

// a phone drops the connection of a page in the background, and the player stays dimmed until the browser
// gets to connect again: a page that is shown again connects at once
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) connect();
});
