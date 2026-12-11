// The layout, the wiring of the buttons and keys, and the start. It loads last.
"use strict";

function setLayout(next, remember = true) {
  layout = next;
  if (remember) localStorage.setItem("layout", layout);
  byId("deck_library__view_grid").setAttribute("aria-pressed", String(layout === "grid"));
  byId("deck_library__view_list").setAttribute("aria-pressed", String(layout === "list"));
  byId("deck_library__grid").className = `deck_library__grid${layout === "list" ? " as_list" : ""}`;
  byId("deck_library__list_head").hidden = layout !== "list";
  byId("deck_library__list_sentinel").hidden = layout !== "list";
}

function wire() {
  byId("deck_player__pause").addEventListener("click", () => send("/api/pause"));
  byId("deck_player__stop").addEventListener("click", () => send("/api/stop"));
  holdToRepeat(byId("deck_player__volume_up"), "/api/volume/up");
  holdToRepeat(byId("deck_player__volume_down"), "/api/volume/down");
  dragVolume(byId("deck_player__volume_hit"));
  byId("deck_player__mute").addEventListener("click", () => send("/api/mute"));
  byId("deck_player__cancel").addEventListener("click", () => send("/api/cancel"));
  byId("deck_side__check_all").addEventListener("click", () => send("/api/check"));
  byId("deck_head__hero_play").addEventListener("click", () => featured && send(`/api/play/${featured.index}`));
  byId("deck_side__refresh_speakers").addEventListener("click", () => send("/api/renderers/search"));
  byId("deck_head__open_side").addEventListener("click", openSide);
  byId("deck_side__close").addEventListener("click", closeSide);
  byId("frame_shell__side_scrim").addEventListener("click", closeSide);
  byId("deck_head__open_filter").addEventListener("click", openSheet);
  byId("deck_filter_sheet__done").addEventListener("click", closeSheet);
  byId("deck_filter_sheet__close").addEventListener("click", closeSheet);
  byId("frame_shell__filter_scrim").addEventListener("click", closeSheet);
  byId("frame_shell__settings_scrim").addEventListener("click", closeSettings);
  byId("deck_settings_sheet__close").addEventListener("click", closeSettings);
  byId("deck_filter_sheet__clear").addEventListener("click", clearFilters);
  byId("deck_library__view_grid").addEventListener("click", () => setLayout("grid"));
  byId("deck_library__view_list").addEventListener("click", () => setLayout("list"));
  byId("deck_head__search_input").addEventListener("input", () => {
    clearTimeout(filterTimer);
    filterTimer = setTimeout(() => loadStations(), 120);
  });
  byId("deck_head__search_input").addEventListener("keydown", (event) => {
    // Enter plays the first station that the search found
    if (event.key === "Enter" && stations.length) {
      send(`/api/play/${stations[0].index}`);
      byId("deck_head__search_input").blur();
    }
  });
  document.addEventListener("keydown", onKey);
  for (const button of document.querySelectorAll("#deck_library__list_head .module_sort_header__sort")) {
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
  const typing = event.target === byId("deck_head__search_input");
  if (event.key === "Escape") {
    if (!byId("deck_settings_sheet").hidden) return closeSettings();
    if (!byId("deck_filter_sheet").hidden) return closeSheet();
    if (byId("deck_side").classList.contains("is_open")) return closeSide();
    if (view && view.now.can_cancel) return send("/api/cancel");
    if (byId("deck_head__search_input").value) {
      byId("deck_head__search_input").value = "";
      loadStations();
    }
    byId("deck_head__search_input").blur();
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
    byId("deck_head__search_input").focus();
  } else if (actions[event.key]) {
    send(actions[event.key]);
  }
}

// the header of the list is "stuck" while it floats at the top: the page then makes it flat and
// as wide as the page. The marker above it tells when it has scrolled out of view.
new IntersectionObserver(
  ([entry]) => {
    const floating = !entry.isIntersecting && entry.boundingClientRect.top < (entry.rootBounds?.top ?? 0);
    byId("deck_library__list_head").classList.toggle("is_stuck", floating);
  },
  { root: document.querySelector(".frame_main") },
).observe(byId("deck_library__list_sentinel"));

// the player is outside the scrolling page, so it needs to know how wide the page's scrollbar is to end where the list ends
function fitScrollbar() {
  const main = document.querySelector(".frame_main");
  document.documentElement.style.setProperty("--sbw", `${main.offsetWidth - main.clientWidth}px`);
}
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
