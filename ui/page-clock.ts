// The time and the date on a page without the menu: the session tab, and the
// windows that have no sidebar, such as Welcome. Every page with a menu has
// them at the menu's foot instead (ui/sidebar.ts), so this file is loaded
// only where that is not.
//
// A screen reader does not read the clock out at each change: it is not a
// live region, and only the minutes change while the page is open.

import { clockText } from "./sidebar.ts";

/// Put the time and the date inside `into`, and keep them right: also after
/// the computer slept, which a short interval and a look on coming back
/// cover.
export function mountClock(into: HTMLElement): void {
  const time = document.createElement("time");
  time.className = "page-clock-time";
  const date = document.createElement("span");
  date.className = "page-clock-date";
  into.append(time, date);
  const show = () => {
    const now = new Date();
    const shown = clockText(now);
    if (time.textContent !== shown.time) time.textContent = shown.time;
    if (date.textContent !== shown.date) date.textContent = shown.date;
    time.dateTime = now.toISOString();
  };
  show();
  // Short enough to be right after the computer slept, too.
  setInterval(show, 5000);
  document.addEventListener("visibilitychange", show);
}

const place = document.getElementById("page-clock");
if (place) mountClock(place);
