// The sort of the list: the header of its columns.

/** Marks the column of the header `head` that `order` sorts by, and which way. */
function markSort(head, order) {
  for (const button of head.querySelectorAll(".module_sort_header__sort")) {
    const active = order && order.by === button.dataset.sort;
    button.classList.toggle("is_active", !!active);
    // a button is not given aria-sort (only a column header may have it): it is pressed, and says which way
    button.setAttribute("aria-pressed", String(!!active));
    const name = button.firstChild.textContent;
    if (active) button.setAttribute("aria-label", `${name}, ${order.dir === "asc" ? "ascending" : "descending"}`);
    else button.removeAttribute("aria-label");
    button.querySelector(".module_sort_header__arrow").textContent = active ? (order.dir === "asc" ? "▲" : "▼") : "";
  }
}
