// "Help with this page": a button that names a help page in `data-help-page`,
// and a section of it in `data-help-section`. The Help window opens there,
// beside the page, which stays as it is, so the two can be read together. The
// two values are read when the button is pressed, so a page may change them
// while it is open.

import { followSkin } from "./skin.js";
import { invoke } from "./tauri.js";

// Says under the page's header that Help did not open. Leaving for the Help page
// instead would lose what was typed or picked here.
function showFailure(button: HTMLElement): HTMLElement {
  const failure = document.createElement("p");
  failure.className = "text-danger";
  failure.setAttribute("role", "alert");
  const next = document.querySelector(".sidebar")
    ? "Choose Help in the sidebar to read it here."
    : "Press the button to try again.";
  failure.textContent = `The Help window could not be opened. ${next}`;
  button.closest(".page-header")?.after(failure);
  return failure;
}

followSkin();

document.addEventListener("DOMContentLoaded", () => {
  for (const button of document.querySelectorAll<HTMLElement>("[data-help-page]")) {
    let failure: HTMLElement | null = null;
    button.addEventListener("click", async () => {
      const page = button.dataset.helpPage;
      const section = button.dataset.helpSection ?? null;
      try {
        await invoke("open_help", { page, section });
        failure?.remove();
      } catch (err) {
        console.error("Failed to open help:", err);
        failure?.remove();
        failure = showFailure(button);
      }
    });
  }
});
