// The page: the width of its scrollbar.

// the player is outside the scrolling page, so it needs to know how wide the page's scrollbar is to end where the list ends
function fitScrollbar() {
  const main = document.querySelector(".frame_main");
  document.documentElement.style.setProperty("--sbw", `${main.offsetWidth - main.clientWidth}px`);
}
