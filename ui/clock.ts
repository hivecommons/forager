// The time and the date on every page: at the foot of the menu, and on a page
// without a menu in the element with `data-clock`.

/// The time and the date the way this computer writes them.
export function clockText(now: Date, locale?: string): { time: string; date: string } {
  return {
    time: new Intl.DateTimeFormat(locale, { timeStyle: "short" }).format(now),
    date: new Intl.DateTimeFormat(locale, {
      weekday: "short",
      year: "numeric",
      month: "short",
      day: "numeric",
    }).format(now),
  };
}

/// A clock that goes on by itself. It is no live region: a screen reader reads
/// it when asked, not at each change. `name` is the start of its class names.
export function startClock(name: string): HTMLElement {
  const clock = document.createElement("p");
  clock.className = name;
  const time = document.createElement("time");
  time.className = `${name}-time`;
  const date = document.createElement("span");
  date.className = `${name}-date`;
  clock.append(time, " ", date);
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
  return clock;
}

if (typeof document !== "undefined")
  document.querySelector("[data-clock]")?.append(startClock("page-clock"));
