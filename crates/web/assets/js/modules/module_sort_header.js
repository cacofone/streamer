// The sort of the list: the header of its columns.

/** A click on a column goes best first (A to Z for text), then the other way, then back to the order of the playlist. */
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
    // a button is not given aria-sort (only a column header may have it): it is pressed, and says which way
    button.setAttribute("aria-pressed", String(!!active));
    const name = button.firstChild.textContent;
    if (active) button.setAttribute("aria-label", `${name}, ${sort.dir === "asc" ? "ascending" : "descending"}`);
    else button.removeAttribute("aria-label");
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
