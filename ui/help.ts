// The Help page of the app window. scripts/build-help.mjs builds the topics and
// the document into it, so they are there without this script. It adds "Open in a
// separate window" and the foot of the sidebar.

import type { SlowStart } from "./relay-status.js";
import { KIND_ICON, sidebarKind, sidebarLabel } from "./simple-view-model.js";
import type { Mode } from "./simple-view-model.js";
import { invoke, listen } from "./tauri.js";

interface HelpState {
  mode: Mode;
  hive: { hive_name: string } | null;
  // The running task, if there is one. This page only asks whether there is.
  task?: object | null;
  starting?: SlowStart | null;
}

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

// The section the address names, such as "#preferences".
const section = (): HTMLElement | null =>
  document.getElementById(decodeURIComponent(window.location.hash.slice(1)));

// The browser scrolls to the section. The keyboard and a screen reader go on
// from there too.
function focusSection(): void {
  const heading = section();
  if (heading === null) return;
  heading.tabIndex = -1;
  heading.focus({ preventScroll: true });
}

// What Forager is doing, at the foot of the sidebar, in the words and the shape
// the Status page has for it.
function renderSidebar(state: HelpState | null): void {
  const kind = state ? sidebarKind(state, Boolean(state.task)) : "disconnected";
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = state ? sidebarLabel(state) : "Not connected";
  byId("sidebar-hive").textContent = state?.hive?.hive_name ?? "";
}

document.addEventListener("DOMContentLoaded", async () => {
  focusSection();
  window.addEventListener("hashchange", focusSection);

  byId("btn-open-window").addEventListener("click", async () => {
    try {
      await invoke("open_help", {
        page: document.querySelector("article")?.dataset.topic,
        section: section()?.id ?? null,
      });
    } catch (err) {
      console.error("Failed to open help:", err);
    }
  });

  let told = false;
  const receive = (state: HelpState | null): void => {
    told = true;
    renderSidebar(state);
  };
  void listen<HelpState>("forager://state", receive);
  void listen<null>("forager://disconnected", () => receive(null));
  // The answer is older than anything told in the meantime.
  const now = await invoke<HelpState>("get_state").catch(() => null);
  if (!told) renderSidebar(now);
});
