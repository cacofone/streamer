// The filter and sort sheet.

function drawSheet() {
  byId("deck_filter_sheet__type_chips").replaceChildren(
    ...typeCounts.map((t) => chip(t.name, types.includes(t.name), () => toggleType(t.name), String(t.count))),
  );
  byId("deck_filter_sheet__sort_chips").replaceChildren(
    ...SORTS.map(([by, label]) => {
      const active = sort && sort.by === by;
      return chip(label, !!active, () => sortBy(by), active ? (sort.dir === "asc" ? "▲" : "▼") : "");
    }),
  );
  // "all" is only true while nothing narrows the list: no genre, and nothing typed in the search
  const narrowed = types.length > 0 || byId("deck_head__search_input").value.trim() !== "";
  byId("deck_filter_sheet__done").textContent = narrowed ? `Show ${stations.length} station${stations.length === 1 ? "" : "s"}` : "Show all stations";
  byId("deck_filter_sheet__clear").disabled = !types.length && !sort;
  const badge = byId("deck_head__filter_badge");
  const on = types.length + (sort ? 1 : 0);
  badge.hidden = !on;
  badge.textContent = String(on);
}

function openSheet() {
  drawSheet();
  byId("deck_filter_sheet").hidden = false;
  byId("frame_shell__filter_scrim").hidden = false;
  byId("deck_filter_sheet__done").focus();
}

function closeSheet() {
  byId("deck_filter_sheet").hidden = true;
  byId("frame_shell__filter_scrim").hidden = true;
  byId("deck_head__open_filter").focus();
}
