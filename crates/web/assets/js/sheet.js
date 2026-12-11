// Sorting and the filter and sort sheet.
"use strict";

function sortBy(column) {
  // the best comes first: the highest quality and bit rate lead, names and formats start at A
  const first = column === "quality" || column === "bitrate" ? "desc" : "asc";
  const other = first === "asc" ? "desc" : "asc";
  if (!sort || sort.by !== column) sort = { by: column, dir: first };
  else if (sort.dir === first) sort = { by: column, dir: other };
  else sort = null;
  if (sort) localStorage.setItem("sort", JSON.stringify(sort));
  else localStorage.removeItem("sort");
  markSort();
  drawSheet();
  loadStations();
}

function markSort() {
  for (const button of document.querySelectorAll("#deck_library__list_head .module_sort_header__sort")) {
    const active = sort && sort.by === button.dataset.sort;
    button.classList.toggle("is_active", !!active);
    button.setAttribute("aria-sort", active ? (sort.dir === "asc" ? "ascending" : "descending") : "none");
    button.querySelector(".module_sort_header__arrow").textContent = active ? (sort.dir === "asc" ? "▲" : "▼") : "";
  }
}

// ---- the filter and sort sheet ----

const SORTS = [
  ["name", "Name"],
  ["quality", "Quality"],
  ["bitrate", "Bitrate"],
  ["format", "Format"],
  ["songs", "Song titles"],
];

async function loadTypes() {
  try {
    typeCounts = await (await fetch("/api/types")).json();
  } catch {
    return;
  }
  // a type that no station has any more is not kept
  types = types.filter((kind) => typeCounts.some((t) => t.name === kind));
  drawSheet();
}

function chip(label, pressed, onClick, extra) {
  return el(
    "button",
    { type: "button", className: "part_chip", attrs: { "aria-pressed": String(pressed) }, on: { click: onClick } },
    label,
    ...(extra ? [el("small", { textContent: extra })] : []),
  );
}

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

function toggleType(kind) {
  types = types.includes(kind) ? types.filter((k) => k !== kind) : [...types, kind];
  if (types.length) localStorage.setItem("types", JSON.stringify(types));
  else localStorage.removeItem("types");
  drawSheet();
  loadStations();
}

function clearFilters() {
  types = [];
  sort = null;
  localStorage.removeItem("types");
  localStorage.removeItem("sort");
  markSort();
  drawSheet();
  loadStations();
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
