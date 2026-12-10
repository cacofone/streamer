// The theme: System follows the device, Light and Dark are fixed. Dark is the default, until the user chooses.
"use strict";

const systemLight = window.matchMedia("(prefers-color-scheme: light)");

function applyTheme() {
  const choice = localStorage.getItem("theme") || "dark";
  document.documentElement.dataset.theme = choice === "system" ? (systemLight.matches ? "light" : "dark") : choice;
  for (const button of document.querySelectorAll("[data-theme-choice]")) {
    button.setAttribute("aria-pressed", String(button.dataset.themeChoice === choice));
  }
}

function setTheme(choice) {
  // System is a choice too, and is kept: with no choice at all the theme is dark
  localStorage.setItem("theme", choice);
  applyTheme();
}

/** Shows a layout. Only a choice made by the user is remembered, not the default for the screen. */
