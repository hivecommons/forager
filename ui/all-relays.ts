// Where a relay has its own page, the relays under Status in the sidebar, and
// a link to a task on GitHub.

import type { GitHubTask, StatusKind } from "./simple-view-model.ts";

/// Where a relay has its own page.
export const relayAddress = (name: string): string => `#relay=${encodeURIComponent(name)}`;

/// The relay the address of the page names, if it names one.
export function relayInAddress(): string | null {
  const name = /^#relay=(.+)$/.exec(window.location.hash)?.[1];
  try {
    return name === undefined ? null : decodeURIComponent(name);
  } catch {
    return null;
  }
}

/// `words` as a link to `task`, which `open` opens in the browser, or as plain
/// text when the hive sent something that has no address.
export function linkToGitHub(
  words: string,
  task: GitHubTask | null,
  open: (event: Event, task: GitHubTask) => void,
): HTMLElement {
  const link = document.createElement(task ? "a" : "span");
  link.textContent = words;
  if (!task) return link;
  link.setAttribute("href", task.address);
  link.setAttribute("aria-label", `${words} on GitHub, opens in your browser`);
  link.addEventListener("click", (event) => open(event, task));
  return link;
}

/// Returns what puts "All relays" and the relays under `status`, the link to
/// this page in the sidebar, and marks `current`, null for all of them. Without
/// rows there is only the link. `page` is the file of the Status page, on
/// another page than that one.
export function relayMenu(
  status: HTMLElement,
  page = "",
): (rows: { name: string; shown: string; kind: StatusKind }[], current: string | null) => void {
  const menu = document.createElement("ul");
  menu.className = "nav-relays";
  menu.setAttribute("role", "list");
  let shown = "";
  return (rows, current) => {
    const next = JSON.stringify([rows, current]);
    if (next === shown) return;
    shown = next;
    const focused = menu.contains(document.activeElement)
      ? document.activeElement?.getAttribute("href")
      : null;
    // The page is one of those below it, not this link itself.
    status.setAttribute("aria-current", rows.length > 0 || page !== "" ? "true" : "page");
    if (rows.length === 0) menu.remove();
    else if (!menu.isConnected) status.after(menu);
    const entry = (href: string, words: string, marked: boolean, kind?: StatusKind) => {
      const item = document.createElement("li");
      const link = document.createElement("a");
      link.className = "nav-item";
      link.href = page + href;
      link.title = words;
      if (marked) link.setAttribute("aria-current", "page");
      if (kind) {
        const dot = document.createElement("span");
        dot.className = "nav-dot";
        dot.dataset.kind = kind;
        link.append(dot);
      }
      const text = document.createElement("span");
      text.className = "nav-relay-name";
      text.textContent = words;
      link.append(text);
      item.append(link);
      return item;
    };
    menu.replaceChildren(
      entry("#all", "All relays", current === null),
      ...rows.map((row) =>
        entry(relayAddress(row.name), row.shown, row.name === current, row.kind),
      ),
    );
    if (focused === null) return;
    const same = [...menu.querySelectorAll("a")].find((a) => a.getAttribute("href") === focused);
    (same ?? status).focus();
  };
}
