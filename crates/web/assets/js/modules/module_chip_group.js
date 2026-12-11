// The types of the filter sheet.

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
