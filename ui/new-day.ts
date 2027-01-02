// When the words that name a day are worked out again: at midnight, and when
// a page hidden over midnight is looked at again. A list's words are chosen
// when it arrives, so a tab that stays open needs this to keep "Today" and
// "Yesterday" right without asking the hive more often.

/// How long after `from` the day changes, in milliseconds.
export function untilNewDay(from: Date): number {
  const next = new Date(from.getFullYear(), from.getMonth(), from.getDate() + 1);
  return Math.max(next.getTime() - from.getTime(), 0);
}

const dayOf = (at: Date): string => at.toDateString();

/// Call `again` once the day changes, and again at each midnight that follows,
/// and when the page becomes visible after the day changed while it was
/// hidden. Returns what stops it.
export function onNewDay(again: () => void): () => void {
  let day = dayOf(new Date());
  let timer: ReturnType<typeof setTimeout> | undefined;
  // A timer alone is throttled in a tab nobody looks at, so the day is also
  // checked when someone does.
  const check = (): void => {
    const now = dayOf(new Date());
    if (now === day) return;
    day = now;
    again();
  };
  const wait = (): void => {
    timer = setTimeout(() => {
      check();
      wait();
    }, untilNewDay(new Date()));
  };
  const onVisible = (): void => {
    if (document.visibilityState === "visible") check();
  };
  document.addEventListener("visibilitychange", onVisible);
  wait();
  return () => {
    clearTimeout(timer);
    document.removeEventListener("visibilitychange", onVisible);
  };
}
