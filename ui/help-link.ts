// "Help with this page": a button that names a help page in `data-help-page`,
// and a section of it in `data-help-section`, opens that place in the Help
// window. The help pages are the ones scripts/build-help.mjs builds from
// docs/. The two values are read when the button is pressed, so a page may
// change them while it is open.

import { invoke } from "./tauri.js";

document.addEventListener("DOMContentLoaded", () => {
  for (const button of document.querySelectorAll<HTMLElement>("[data-help-page]")) {
    button.addEventListener("click", async () => {
      const page = button.dataset.helpPage;
      const section = button.dataset.helpSection ?? null;
      try {
        await invoke("open_help", { page, section });
      } catch (err) {
        console.error("Failed to open help:", err);
      }
    });
  }
});
