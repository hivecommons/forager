// The list of all relays on the Status page, and their names under Status in the
// sidebar.

import type { AllRow } from "./several-relays.ts";
import { KIND_ICON } from "./simple-view-model.ts";
import type { GitHubTask, StatusKind } from "./simple-view-model.ts";

export type RowAction = "pause" | "resume" | "stop" | "start" | "start-again" | "dismiss";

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

function drawing(kind: StatusKind): HTMLElement {
  const box = document.createElement("span");
  box.className = "status-banner-icon";
  box.setAttribute("aria-hidden", "true");
  box.innerHTML = '<svg class="icon" width="18" height="18" viewBox="0 0 20 20"><path /></svg>';
  box.querySelector("path")!.setAttribute("d", KIND_ICON[kind].banner);
  return box;
}

const line = (...parts: (string | Node)[]): HTMLElement => {
  const text = document.createElement("p");
  text.className = "row-desc";
  text.append(...parts);
  return text;
};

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

/// Returns what fills `list`. It is rebuilt only when something in it changed,
/// and the keyboard focus stays on the same control of the same relay, or goes
/// to the relay's name.
export function relayList(
  list: HTMLElement,
  act: (action: RowAction, relay: string) => void,
  open: (event: Event, task: GitHubTask) => void,
): (rows: AllRow[]) => void {
  let shown = "";
  return (rows) => {
    const next = JSON.stringify(rows);
    if (next === shown) return;
    shown = next;
    const focused = list.contains(document.activeElement)
      ? (document.activeElement as HTMLElement)
      : null;
    const relay = focused?.closest("li")?.dataset.relay;
    const control = focused?.dataset.control;

    list.replaceChildren(
      ...rows.map((row) => {
        const item = document.createElement("li");
        item.className = "row";
        item.dataset.relay = row.name;
        item.dataset.kind = row.kind;

        const name = document.createElement("a");
        name.href = relayAddress(row.name);
        name.textContent = row.shown;
        name.dataset.control = "name";
        const label = document.createElement("h3");
        label.className = "row-label";
        label.append(name, ` · ${row.label}`);
        const text = document.createElement("div");
        text.className = "row-text";
        text.append(label);
        if (row.task) {
          const link = linkToGitHub(row.detail, row.task, open);
          link.dataset.control = "task";
          text.append(line(link));
        } else if (row.detail) text.append(line(row.detail));
        const beside = row.beside.map((each, index) => {
          if (!each.name) return line(each.words);
          const link = linkToGitHub(each.name, each.link, open);
          link.dataset.control = `beside ${index}`;
          return line(`${each.words} `, link);
        });
        if (!row.task) text.append(...beside);
        if (row.note) text.append(line(row.note));
        if (row.task) beside.forEach((each, i) => text.append(each, line(row.beside[i].time)));
        if (row.why) text.append(line(row.why));

        const actions = document.createElement("div");
        actions.className = "row-actions";
        const button = (words: string, action: RowAction, wait = false): void => {
          const press = document.createElement("button");
          press.type = "button";
          press.className = "btn";
          press.textContent = words;
          press.dataset.control = action === "resume" ? "pause" : action;
          // The rows have the same buttons: say which relay each one is for.
          press.setAttribute("aria-label", `${words}: ${row.shown}`);
          // Not `disabled`, which would lose the keyboard focus.
          if (wait) press.setAttribute("aria-disabled", "true");
          press.addEventListener("click", () => {
            if (!wait) act(action, row.name);
          });
          actions.append(press);
        };
        if (row.step) {
          const link = document.createElement("a");
          link.className = row.step.primary ? "btn btn-primary" : "btn";
          link.href = row.step.href;
          link.textContent = row.step.words;
          // More than one row can have it.
          if (row.step.primary) link.setAttribute("aria-label", `${row.step.words}: ${row.shown}`);
          link.dataset.control = "step";
          actions.append(link);
        }
        if (row.start) button(row.start, row.start === "Start" ? "start" : "start-again", row.wait);
        if (row.pause) button(row.pause, row.pause === "Pause" ? "pause" : "resume");
        if (row.stop) button("Stop", "stop");
        if (row.dismiss) button("Dismiss", "dismiss");
        item.append(drawing(row.kind), text, actions);
        return item;
      }),
    );
    if (!focused) return;
    const item = [...list.children].find((each) => (each as HTMLElement).dataset.relay === relay);
    const same = item?.querySelector<HTMLElement>(`[data-control="${control}"]`);
    // In the same row the page stays where it is. WebKit scrolls to what gets
    // the focus only later, and an error that was brought into view meanwhile
    // would be out of sight again.
    const inRow = same ?? item?.querySelector<HTMLElement>("a");
    if (inRow) inRow.focus({ preventScroll: true });
    else list.querySelector("a")?.focus();
  };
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
