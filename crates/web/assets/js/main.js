// The layout, the wiring of the buttons and keys, and the start. It loads last.
"use strict";

function setLayout(next, remember = true) {
  layout = next;
  if (remember) localStorage.setItem("layout", layout);
  byId("view-grid").setAttribute("aria-pressed", String(layout === "grid"));
  byId("view-list").setAttribute("aria-pressed", String(layout === "list"));
  byId("grid").className = `grid${layout === "list" ? " list" : ""}`;
  byId("list-head").hidden = layout !== "list";
  byId("list-sentinel").hidden = layout !== "list";
}

function wire() {
  byId("pause").addEventListener("click", () => send("/api/pause"));
  byId("stop").addEventListener("click", () => send("/api/stop"));
  holdToRepeat(byId("volume-up"), "/api/volume/up");
  holdToRepeat(byId("volume-down"), "/api/volume/down");
  dragVolume(byId("volume-hit"));
  byId("mute").addEventListener("click", () => send("/api/mute"));
  byId("cancel").addEventListener("click", () => send("/api/cancel"));
  byId("check-all").addEventListener("click", () => send("/api/check"));
  byId("hero-play").addEventListener("click", () => featured && send(`/api/play/${featured.index}`));
  byId("refresh-speakers").addEventListener("click", () => send("/api/renderers/search"));
  byId("open-side").addEventListener("click", openSide);
  byId("close-side").addEventListener("click", closeSide);
  byId("scrim").addEventListener("click", closeSide);
  byId("open-filter").addEventListener("click", openSheet);
  byId("sheet-done").addEventListener("click", closeSheet);
  byId("sheet-close").addEventListener("click", closeSheet);
  byId("sheet-scrim").addEventListener("click", closeSheet);
  byId("settings-scrim").addEventListener("click", closeSettings);
  byId("settings-close").addEventListener("click", closeSettings);
  byId("sheet-clear").addEventListener("click", clearFilters);
  byId("view-grid").addEventListener("click", () => setLayout("grid"));
  byId("view-list").addEventListener("click", () => setLayout("list"));
  byId("filter").addEventListener("input", () => {
    clearTimeout(filterTimer);
    filterTimer = setTimeout(() => loadStations(), 120);
  });
  byId("filter").addEventListener("keydown", (event) => {
    // Enter plays the first station that the search found
    if (event.key === "Enter" && stations.length) {
      send(`/api/play/${stations[0].index}`);
      byId("filter").blur();
    }
  });
  document.addEventListener("keydown", onKey);
  for (const button of document.querySelectorAll("#list-head .sort")) {
    button.addEventListener("click", () => sortBy(button.dataset.sort));
  }
  markSort();
  setLayout(layout, false);
  for (const button of document.querySelectorAll("[data-theme-choice]")) {
    button.addEventListener("click", () => setTheme(button.dataset.themeChoice));
  }
  // on System the page follows the device when it changes, for example at sunset
  systemLight.addEventListener("change", applyTheme);
  applyTheme();
}

function onKey(event) {
  if (event.ctrlKey || event.metaKey || event.altKey) return;
  const typing = event.target === byId("filter");
  if (event.key === "Escape") {
    if (!byId("settings").hidden) return closeSettings();
    if (!byId("sheet").hidden) return closeSheet();
    if (byId("side").classList.contains("open")) return closeSide();
    if (view && view.now.can_cancel) return send("/api/cancel");
    if (byId("filter").value) {
      byId("filter").value = "";
      loadStations();
    }
    byId("filter").blur();
    return;
  }
  if (typing) return;
  const actions = {
    p: "/api/pause",
    s: "/api/stop",
    "+": "/api/volume/up",
    "=": "/api/volume/up",
    "-": "/api/volume/down",
    m: "/api/mute",
  };
  if (event.key === "/") {
    event.preventDefault();
    byId("filter").focus();
  } else if (actions[event.key]) {
    send(actions[event.key]);
  }
}

// the header of the list is "stuck" while it floats at the top: the page then makes it flat and
// as wide as the page. The marker above it tells when it has scrolled out of view.
new IntersectionObserver(
  ([entry]) => {
    const floating = !entry.isIntersecting && entry.boundingClientRect.top < (entry.rootBounds?.top ?? 0);
    byId("list-head").classList.toggle("stuck", floating);
  },
  { root: document.querySelector(".main") },
).observe(byId("list-sentinel"));

// the player is outside the scrolling page, so it needs to know how wide the page's scrollbar is to end where the list ends
function fitScrollbar() {
  const main = document.querySelector(".main");
  document.documentElement.style.setProperty("--sbw", `${main.offsetWidth - main.clientWidth}px`);
}
new ResizeObserver(fitScrollbar).observe(document.querySelector(".content"));
window.addEventListener("resize", fitScrollbar);
// a change of zoom or of screen changes the scale of the equaliser bars
fitBars();
window.addEventListener("resize", fitBars);
wire();
loadFeatured();
loadTypes();
loadStations();
connect();
