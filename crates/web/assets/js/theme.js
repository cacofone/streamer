// The theme: System follows the device, Light and Dark are fixed.
"use strict";

const systemLight = window.matchMedia("(prefers-color-scheme: light)");

function applyTheme() {
  const choice = localStorage.getItem("theme") || "system";
  document.documentElement.dataset.theme = choice === "system" ? (systemLight.matches ? "light" : "dark") : choice;
  for (const button of document.querySelectorAll("[data-theme-choice]")) {
    button.setAttribute("aria-pressed", String(button.dataset.themeChoice === choice));
  }
}

function setTheme(choice) {
  if (choice === "system") localStorage.removeItem("theme");
  else localStorage.setItem("theme", choice);
  applyTheme();
}

/** Shows a layout. Only a choice made by the user is remembered, not the default for the screen. */
