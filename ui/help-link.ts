// "Help with this page": a button that names a help page in `data-help-page`,
// and a section of it in `data-help-section`. On a page with the sidebar it goes
// to that place on the Help page, which then offers the way back. A page without
// one (Welcome, consent, the Permissions window) stays as it is, with what was
// ticked or started there: the Help window opens beside it. The two values are
// read when the button is pressed, so a page may change them while it is open.

import { invoke } from "./tauri.js";

// The file, without ".html", of the page the Help page was opened from. Any
// other page than Help forgets it.
sessionStorage.removeItem("help-from");

document.addEventListener("DOMContentLoaded", () => {
  for (const button of document.querySelectorAll<HTMLElement>("[data-help-page]")) {
    button.addEventListener("click", async () => {
      const page = button.dataset.helpPage;
      const section = button.dataset.helpSection ?? null;
      if (document.querySelector(".sidebar")) {
        const here = window.location.pathname.replace(/^\/|\.html$/g, "");
        sessionStorage.setItem("help-from", here);
        // The names scripts/build-help.mjs gives the files.
        const file = page === "getting-started" ? "help.html" : `help-${page}.html`;
        window.location.href = section === null ? file : `${file}#${section}`;
        return;
      }
      try {
        await invoke("open_help", { page, section });
      } catch (err) {
        console.error("Failed to open help:", err);
      }
    });
  }
});
