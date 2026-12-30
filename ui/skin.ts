// The skin of Forager's pages in the browser: the colours, the font and the
// corners of a hive's skin. The server writes them as skin.css, which every page
// loads. This keeps an open page up to date when another skin is chosen, or
// another hive whose skin is worn.

import { inBrowser, listen } from "./tauri.ts";

export interface SkinState {
  // The skin chosen for every hive. None is that of the hive Forager works for.
  skin?: string;
  hive?: { hub_url?: string } | null;
  http_unaccepted?: boolean;
}

/// The choice that means the skin of the hive Forager works for, the same word
/// the service knows (`crates/forager-core/src/skin/mod.rs`). No skin is named
/// this, so every built-in one can be chosen and kept.
export const OF_THE_HIVE = "of-the-hive";

/// What the skin depends on: skin.css is the same as long as this is.
export function wornSkin(state: SkinState): string {
  if (state.skin !== undefined) return state.skin;
  return state.http_unaccepted ? OF_THE_HIVE : `${OF_THE_HIVE} ${state.hive?.hub_url ?? ""}`;
}

let worn: string | null = null;
let asked = 0;

// The new stylesheet is there before the old one goes, so the page does not show
// Forager's own look in between.
function putOn(): void {
  const before = document.querySelectorAll<HTMLLinkElement>("link[data-skin]");
  const link = document.createElement("link");
  link.rel = "stylesheet";
  link.dataset.skin = "";
  link.href = `skin.css?${++asked}`;
  link.addEventListener("load", () => before.forEach((old) => old.remove()));
  link.addEventListener("error", () => link.remove());
  [...before].at(-1)?.after(link);
}

/// Follow the state from now on.
export function followSkin(): void {
  if (!inBrowser()) return;
  void listen<SkinState>("forager://state", (state) => {
    const now = wornSkin(state);
    if (worn !== null && worn !== now) putOn();
    worn = now;
  });
}
