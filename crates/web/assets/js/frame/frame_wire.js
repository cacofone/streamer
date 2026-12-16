// The wiring of the buttons and the keys.

function wire() {
  byId("deck_player__pause").addEventListener("click", () => pressPlay());
  byId("deck_player__stop").addEventListener("click", () => send("/api/stop"));
  byId("deck_player__art").addEventListener("click", showCurrentStation);
  byId("deck_library__retry").addEventListener("click", () => loadStations());
  holdToRepeat(byId("deck_player__volume_up"), () => sendVolume("/api/volume/up"));
  holdToRepeat(byId("deck_player__volume_down"), () => sendVolume("/api/volume/down"));
  byId("deck_player__mute").addEventListener("click", () => sendVolume("/api/mute"));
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
  byId("deck_player__grab").addEventListener("click", toggleSpeakers);
  wireSpeakerSwipe();
  byId("deck_settings_sheet__close").addEventListener("click", closeSettings);
  byId("deck_filter_sheet__clear").addEventListener("click", clearFilters);
  byId("deck_library__view_grid").addEventListener("click", () => setLayout("grid"));
  byId("deck_library__view_list").addEventListener("click", () => setLayout("list"));
  byId("deck_head__search_input").addEventListener("input", () => {
    clearTimeout(filterTimer);
    filterTimer = setTimeout(() => loadStations(), 120);
  });
  byId("deck_head__search_input").addEventListener("keydown", (event) => {
    // Enter selects the first station that the search found; a second Enter plays it (F2). The station that plays is
    // left alone, and while a station starts or switches the press goes to the server, which answers with N3.
    if (event.key === "Enter" && stations.length) {
      const first = stations[0];
      const changing = view && (view.now.phase === "loading" || view.now.next);
      if (!changing && view && view.playing_url === first.url) return;
      if (!changing && selectedUrl !== first.url) {
        selectedUrl = first.url;
        markPlaying();
        document.querySelector(`.module_station_card[data-url="${CSS.escape(first.url)}"]`)?.scrollIntoView({ block: "nearest" });
        return;
      }
      send(`/api/play/${first.index}`);
      byId("deck_head__search_input").blur();
    }
  });
  document.addEventListener("keydown", onKey);
  for (const button of document.querySelectorAll("#deck_library__list_head .module_sort_header__sort")) {
    button.addEventListener("click", () => sortBy(button.dataset.sort));
  }
  markSort(byId("deck_library__list_head"), sort);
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
    if (speakersOpen()) return closeSpeakers();
    if (byId("deck_side").classList.contains("is_open")) return closeSide();
    if (byId("deck_head__search_input").value) {
      byId("deck_head__search_input").value = "";
      loadStations();
    }
    byId("deck_head__search_input").blur();
    return;
  }
  if (typing) return;
  const actions = {
    s: "/api/stop",
    "+": "/api/volume/up",
    "=": "/api/volume/up",
    "-": "/api/volume/down",
    m: "/api/mute",
  };
  if (event.key === "p") {
    pressPlay();
  } else if (event.key === "/") {
    event.preventDefault();
    byId("deck_head__search_input").focus();
  } else if (actions[event.key]) {
    if (actions[event.key].startsWith("/api/volume") || actions[event.key] === "/api/mute") sendVolume(actions[event.key]);
    else send(actions[event.key]);
  }
}

/** Play or pause: a station that is only selected while nothing plays is started; otherwise the server decides. */
function pressPlay() {
  const chosen = restingSelection();
  send(chosen ? `/api/play/${chosen.index}` : "/api/pause");
}
