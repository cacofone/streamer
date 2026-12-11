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
  for (const button of document.querySelectorAll("#list-head .sort")) {
    const active = sort && sort.by === button.dataset.sort;
    button.classList.toggle("active", !!active);
    button.setAttribute("aria-sort", active ? (sort.dir === "asc" ? "ascending" : "descending") : "none");
    button.querySelector(".arrow").textContent = active ? (sort.dir === "asc" ? "▲" : "▼") : "";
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
    { type: "button", className: "chip", attrs: { "aria-pressed": String(pressed) }, on: { click: onClick } },
    label,
    ...(extra ? [el("small", { textContent: extra })] : []),
  );
}

function drawSheet() {
  byId("type-chips").replaceChildren(
    ...typeCounts.map((t) => chip(t.name, types.includes(t.name), () => toggleType(t.name), String(t.count))),
  );
  byId("sort-chips").replaceChildren(
    ...SORTS.map(([by, label]) => {
      const active = sort && sort.by === by;
      return chip(label, !!active, () => sortBy(by), active ? (sort.dir === "asc" ? "▲" : "▼") : "");
    }),
  );
  // "all" is only true while nothing narrows the list: no genre, and nothing typed in the search
  const narrowed = types.length > 0 || byId("filter").value.trim() !== "";
  byId("sheet-done").textContent = narrowed ? `Show ${stations.length} station${stations.length === 1 ? "" : "s"}` : "Show all stations";
  byId("sheet-clear").disabled = !types.length && !sort;
  const badge = byId("filter-badge");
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
  byId("sheet").hidden = false;
  byId("sheet-scrim").hidden = false;
  byId("sheet-done").focus();
}

function closeSheet() {
  byId("sheet").hidden = true;
  byId("sheet-scrim").hidden = true;
  byId("open-filter").focus();
}
