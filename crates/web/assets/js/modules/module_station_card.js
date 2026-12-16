// A station of the list or the grid: the card, and its row.

const PLAY_ICON = '<svg><use href="#icon_play"/></svg>';

/** A station; `row` lays it out as a row of the list (as_row), with columns. */
function card(station, row) {
  const hi = station.hi_res ? " is_hi_res" : "";
  const article = el("article", { className: `module_station_card${row ? " as_row" : ""}`, dataset: { index: station.index, url: station.url, name: station.name } });

  const art = el("div", { className: "part_art" });
  setArt(art, station.name, station.logo);
  art.append(
    el("span", { className: "part_button as_brand module_station_card__eq", innerHTML: BARS }),
    el("button", { type: "button", className: "part_button as_brand module_station_card__play", innerHTML: PLAY_ICON, attrs: { "aria-label": `Play ${station.name}` } }),
  );

  // what matters most about a station is its resolution: the better ones are tinted
  const sub = el("p", { className: `module_station_card__sub is_resolution${hi}`, textContent: station.format ? spaced(station.format) : station.container });
  // the columns of the list layout (the grid layout does not show them)
  const cell = (kind, text) => el("span", { className: `module_station_card__row_cell ${kind}`, textContent: text });
  const meta = el(
    "div",
    { className: "module_station_card__meta" },
    el("h3", { className: "module_station_card__name", textContent: station.name }),
    sub,
    cell("module_station_card__row_info", station.songs === "yes" ? "Yes" : ""),
    cell("module_station_card__row_format", station.container),
    cell(`module_station_card__row_quality is_resolution${hi}`, spaced(station.format)),
    cell("module_station_card__row_kbps", station.kbps ? `${station.kbps} kbps` : ""),
  );

  // in the list layout the play button (or the bars of the station that plays) is at the right edge of the row
  const rowPlay = el("button", { type: "button", className: "part_button module_station_card__row_play", innerHTML: PLAY_ICON, attrs: { "aria-label": `Play ${station.name}` } });
  const rowEq = el("span", { className: "module_station_card__row_eq", innerHTML: BARS });

  // the ring that shows a station loading: round the play button of the grid, or of the row
  art.append(el("span", { className: "part_ring", attrs: { "aria-hidden": "true" } }));
  const rowRing = el("span", { className: "part_ring module_station_card__row_ring", attrs: { "aria-hidden": "true" } });

  article.append(art, meta, rowPlay, rowEq, rowRing);
  article.addEventListener("click", (event) => {
    if (event.target.closest(".module_station_card__play, .module_station_card__row_play")) {
      // a station that is played is selected and current (A3); with no active speaker nothing changes (A2a)
      if (view && view.renderers.some((r) => r.active) && !(view.now.phase === "loading" || view.now.next)) {
        selectedUrl = station.url;
        markPlaying();
      }
      send(`/api/play/${station.index}`);
    } else {
      // a click on the card only selects the station, in this interface: the player does not change (A1)
      selectedUrl = station.url;
      markPlaying();
    }
  });
  return article;
}
