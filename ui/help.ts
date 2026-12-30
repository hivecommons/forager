// The Help page of the app window. scripts/build-help.mjs builds the topics and
// the document into it, so they are there without this script. It adds "Open in a
// separate window" and the foot of the sidebar.

import type { CheckResult } from "./hive-choice.js";
import { works } from "./relay-status.js";
import type { SlowStart } from "./relay-status.js";
import { KIND_ICON, sidebarKind, sidebarLabel, sidebarName } from "./simple-view-model.js";
import type { Mode } from "./simple-view-model.js";
import { followSkin } from "./skin.js";
import { invoke, listen } from "./tauri.js";

followSkin();

interface HelpState {
  mode: Mode;
  hive: { hive_name: string } | null;
  // The running task, if there is one. This page only asks whether there is.
  task?: object | null;
  starting?: SlowStart | null;
  setup: { consent: CheckResult };
  // When the contributor agreed, in seconds since 1970.
  consent_given_at?: number;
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
  const kind = state ? sidebarKind(state, works(state)) : "disconnected";
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = state ? sidebarLabel(state) : "Not connected";
  byId("sidebar-hive").textContent = state ? sidebarName(state) : "";
}

// The topic "What you agreed to" starts with when that was. The document itself
// cannot say it, so its own first paragraph stays while Forager does not know.
function renderAgreed(state: HelpState): void {
  const first = document.querySelector('[data-topic="what-you-agreed-to"] p');
  if (first === null) return;
  if (state.setup.consent !== "Ok") {
    first.textContent = "You have not agreed to this yet. Forager asks you before any task runs.";
  } else if (state.consent_given_at !== undefined) {
    const day = new Date(state.consent_given_at * 1000).toLocaleDateString("en-GB", {
      day: "numeric",
      month: "long",
      year: "numeric",
    });
    first.textContent = `You agreed to this on ${day}, for every hive you choose and every AI tool.`;
  }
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
  const render = (state: HelpState | null): void => {
    renderSidebar(state);
    if (state) renderAgreed(state);
  };
  const receive = (state: HelpState | null): void => {
    told = true;
    render(state);
  };
  void listen<HelpState>("forager://state", receive);
  void listen<null>("forager://disconnected", () => receive(null));
  // The answer is older than anything told in the meantime.
  const now = await invoke<HelpState>("get_state").catch(() => null);
  if (!told) render(now);
});
