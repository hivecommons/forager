// The menu's width, which a person can change, and the time and date at its
// foot. Every page with a menu loads this file.

import { startClock } from "./clock.ts";

export const NORMAL_WIDTH = 188; // 11.75rem at 16px
export const SMALLEST_WIDTH = 160;
const KEY_STEP = 16;
const STORAGE_KEY = "forager.sidebar-width";

/// The largest the menu may be: half the window, but never under the smallest.
export function largestWidth(windowWidth: number): number {
  return Math.max(SMALLEST_WIDTH, Math.floor(windowWidth / 2));
}

export function clampWidth(width: number, windowWidth: number): number {
  if (!Number.isFinite(width)) return NORMAL_WIDTH;
  return Math.min(largestWidth(windowWidth), Math.max(SMALLEST_WIDTH, Math.round(width)));
}

/// The width after a key on the edge, or null when the key does nothing there.
export function widthAfterKey(key: string, width: number, windowWidth: number): number | null {
  switch (key) {
    case "ArrowLeft":
      return clampWidth(width - KEY_STEP, windowWidth);
    case "ArrowRight":
      return clampWidth(width + KEY_STEP, windowWidth);
    case "Home":
      return SMALLEST_WIDTH;
    case "End":
      return largestWidth(windowWidth);
    case "Enter":
      return NORMAL_WIDTH;
    default:
      return null;
  }
}

/// The width kept from an earlier visit, or null.
export function parseStored(value: string | null): number | null {
  if (value === null || !/^\d{1,5}$/.test(value)) return null;
  return Number(value);
}

function setWidth(width: number): void {
  document.documentElement.style.setProperty("--sidebar-width", `${width}px`);
}

function readStored(): number | null {
  try {
    return parseStored(localStorage.getItem(STORAGE_KEY));
  } catch {
    return null;
  }
}

function store(width: number): void {
  try {
    localStorage.setItem(STORAGE_KEY, String(width));
  } catch {
    // The width is then kept for this page only.
  }
}

function startResize(app: HTMLElement, sidebar: HTMLElement): void {
  let preferredWidth = readStored() ?? NORMAL_WIDTH;
  let width: number;
  const handle = document.createElement("div");
  handle.className = "sidebar-resize";
  handle.setAttribute("role", "separator");
  handle.setAttribute("aria-orientation", "vertical");
  handle.setAttribute("aria-label", "Width of the menu");
  sidebar.id ||= "app-sidebar";
  handle.setAttribute("aria-controls", sidebar.id);
  handle.tabIndex = 0;
  // In the menu, so the header that opens the page holds it: every part of
  // the page must sit in a landmark (the axe rule it calls "region"). The CSS
  // fixes the edge to the window, so the menu's own scrolling, or a page
  // whose menu is positioned (the Hives page's sticks), cannot take the edge
  // with it or make the menu scroll sideways.
  sidebar.append(handle);

  const apply = (next: number, keep: boolean) => {
    width = clampWidth(next, window.innerWidth);
    setWidth(width);
    handle.setAttribute("aria-valuemin", String(SMALLEST_WIDTH));
    handle.setAttribute("aria-valuemax", String(largestWidth(window.innerWidth)));
    handle.setAttribute("aria-valuenow", String(width));
    if (keep) {
      preferredWidth = width;
      store(width);
    }
  };
  apply(preferredWidth, false);
  window.addEventListener("resize", () => apply(preferredWidth, false));

  let dragFrom: { pointerId: number; x: number; width: number } | null = null;
  handle.addEventListener("pointerdown", (event) => {
    if (dragFrom || event.button !== 0) return;
    dragFrom = { pointerId: event.pointerId, x: event.clientX, width };
    handle.setPointerCapture(event.pointerId);
    app.classList.add("sidebar-resizing");
    event.preventDefault();
    handle.focus();
  });
  handle.addEventListener("pointermove", (event) => {
    if (dragFrom?.pointerId === event.pointerId) {
      apply(dragFrom.width + event.clientX - dragFrom.x, false);
    }
  });
  const end = (keep: boolean) => {
    if (!dragFrom) return;
    const { pointerId } = dragFrom;
    dragFrom = null;
    apply(keep ? width : preferredWidth, keep);
    if (handle.hasPointerCapture(pointerId)) handle.releasePointerCapture(pointerId);
    app.classList.remove("sidebar-resizing");
  };
  handle.addEventListener("pointerup", (event) => {
    if (dragFrom?.pointerId === event.pointerId) end(true);
  });
  for (const type of ["pointercancel", "lostpointercapture"] as const) {
    handle.addEventListener(type, (event) => {
      if (dragFrom?.pointerId === event.pointerId) end(false);
    });
  }
  handle.addEventListener("dblclick", () => apply(NORMAL_WIDTH, true));
  handle.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && dragFrom) {
      event.preventDefault();
      end(false);
      return;
    }
    const next = widthAfterKey(event.key, width, window.innerWidth);
    if (next === null) return;
    event.preventDefault();
    apply(next, true);
  });
  // A name that is still cut is shown in full on hover.
  for (const item of sidebar.querySelectorAll<HTMLElement>("#sidebar-hive")) {
    const updateTitle = () => {
      item.title = item.textContent ?? "";
    };
    updateTitle();
    new MutationObserver(updateTitle).observe(item, {
      childList: true,
      characterData: true,
      subtree: true,
    });
  }
}

if (typeof document !== "undefined") {
  const app = document.querySelector<HTMLElement>(".app");
  const sidebar = document.querySelector<HTMLElement>(".sidebar");
  if (app && sidebar) {
    startResize(app, sidebar);
    const clock = startClock("sidebar-clock");
    const status = sidebar.querySelector(".sidebar-status");
    if (status) status.before(clock);
    else sidebar.append(clock);
  }
}
