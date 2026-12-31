// The cards of the relays, the same on the Status page and on Your relays: one
// for each relay of the hive, whether it runs or not.

import { linkToGitHub, relayAddress } from "./all-relays.ts";
import type { AllRow } from "./several-relays.ts";
import type { GitHubTask } from "./simple-view-model.ts";
import { TOOL_ICONS } from "./tool-icons.ts";

export type RowAction =
  "pause" | "resume" | "stop" | "start" | "start-again" | "session" | "dismiss" | "remove";

export interface CardsPage {
  /// The page the cards are on, for the way back from the settings.
  from: "status" | "relays";
  act: (action: RowAction, relay: string) => void;
  open: (event: Event, task: GitHubTask) => void;
  /// What gets the keyboard focus when the relay that had it is gone.
  gone?: HTMLElement;
}

/// Why something that was asked of a relay failed, for its card.
export interface CardError {
  relay: string;
  text: string;
}

const make = (tag: string, className: string, ...parts: (string | Node)[]): HTMLElement => {
  const made = document.createElement(tag);
  made.className = className;
  made.append(...parts);
  return made;
};

const line = (...parts: (string | Node)[]) => make("p", "relay-line", ...parts);

function heading(row: AllRow, status: string): HTMLElement {
  const logo = make("span", "relay-logo");
  logo.setAttribute("aria-hidden", "true");
  logo.innerHTML = TOOL_ICONS[row.tool] ?? "";
  const name = document.createElement("a");
  name.href = status + relayAddress(row.name);
  name.textContent = row.shown;
  name.dataset.control = "name";
  const title = make("h3", "relay-name", name);
  const chip = make("span", "chip relay-state", row.label);
  return make(
    "div",
    "relay-head",
    logo,
    make("div", "relay-title", title, make("p", "relay-about", row.about)),
    chip,
  );
}

// The task and what runs beside it, in a box of their own.
function work(row: AllRow, open: CardsPage["open"]): HTMLElement | null {
  const lines: HTMLElement[] = [];
  if (row.time) {
    const link = linkToGitHub(row.detail, row.task, open);
    link.dataset.control = "task";
    lines.push(line(link, ` · ${row.time}`));
  }
  row.beside.forEach((each, index) => {
    if (!each.name) return void lines.push(line(`${each.words} · ${each.time}`));
    const link = linkToGitHub(each.name, each.link, open);
    link.dataset.control = `beside ${index}`;
    lines.push(line(`${each.words} `, link, ` · ${each.time}`));
  });
  return lines.length === 0 ? null : make("div", "relay-work", ...lines);
}

function facts(row: AllRow): HTMLElement {
  return make(
    "dl",
    "relay-facts",
    ...row.facts.flatMap(({ label, value }) => [make("dt", "", label), make("dd", "", value)]),
  );
}

function buttons(row: AllRow, page: CardsPage): HTMLElement {
  const foot = make("div", "relay-actions");
  const button = (words: string, action: RowAction, className = "btn", wait = false): void => {
    const press = make("button", className, words) as HTMLButtonElement;
    press.type = "button";
    press.dataset.control = action === "resume" ? "pause" : action;
    // The cards have the same buttons: say which relay each one is for.
    press.setAttribute("aria-label", `${words}: ${row.shown}`);
    // Not `disabled`, which would lose the keyboard focus.
    if (wait) press.setAttribute("aria-disabled", "true");
    press.addEventListener("click", () => {
      if (!wait) page.act(action, row.name);
    });
    foot.append(press);
  };
  const link = (words: string, control: string, href: string, className: string): void => {
    const made = make("a", className, words) as HTMLAnchorElement;
    made.href = href;
    made.dataset.control = control;
    made.setAttribute("aria-label", `${words}: ${row.shown}`);
    foot.append(made);
  };
  if (row.step) {
    // The steps of a sign-in are on the relay's own page.
    const here = row.step.href.startsWith("#") && page.from !== "status" ? "simple-view.html" : "";
    link(row.step.words, "step", here + row.step.href, "btn btn-primary");
  }
  if (row.start)
    button(
      row.start,
      row.start === "Start" ? "start" : "start-again",
      row.step ? "btn" : "btn btn-primary",
      row.wait,
    );
  // Resume is the one thing to do while paused.
  if (row.pause === "Resume") button("Resume", "resume", "btn btn-primary");
  if (row.pause === "Pause") button("Pause", "pause");
  if (row.stop) button("Stop", "stop");
  if (row.session) button("Open session", "session");
  link(
    "Settings",
    "settings",
    `relay-settings.html?from=${page.from}#${encodeURIComponent(row.settings)}`,
    "btn",
  );
  if (row.dismiss) button("Dismiss", "dismiss");
  if (page.from === "relays" && row.remove) button("Remove", "remove");
  return foot;
}

/// Returns what fills `list`. It is made again only when something in it
/// changed, and the keyboard focus stays on the same control of the same relay,
/// or goes to the relay's name.
export function relayCards(
  list: HTMLElement,
  page: CardsPage,
): (rows: AllRow[], error?: CardError | null) => void {
  let shown = "";
  return (rows, error = null) => {
    const next = JSON.stringify([rows, error]);
    if (next === shown) return;
    shown = next;
    const focused = list.contains(document.activeElement)
      ? (document.activeElement as HTMLElement)
      : null;
    const relay = focused?.closest("li")?.dataset.relay;
    const control = focused?.dataset.control;

    list.replaceChildren(
      ...rows.map((row) => {
        const card = make("li", "card relay-card");
        card.dataset.relay = row.name;
        card.dataset.kind = row.kind;
        card.dataset.runs = String(row.session || row.kind === "working");
        const body = make("div", "relay-body");
        const box = work(row, page.open);
        if (box) body.append(box);
        // Why it does nothing, or needs attention, or why fewer copies run.
        for (const text of [row.time ? "" : row.detail, row.why, row.note])
          if (text) body.append(make("p", "relay-why", text));
        if (error?.relay === row.name) body.append(make("p", "relay-why text-danger", error.text));
        body.append(facts(row));
        card.append(
          heading(row, page.from === "status" ? "" : "simple-view.html"),
          body,
          buttons(row, page),
        );
        return card;
      }),
    );
    if (!focused) return;
    const card = [...list.children].find((each) => (each as HTMLElement).dataset.relay === relay);
    const same = card?.querySelector<HTMLElement>(`[data-control="${control}"]`);
    // On the same card the page stays where it is. WebKit scrolls to what gets
    // the focus only later, and an error that was brought into view meanwhile
    // would be out of sight again.
    const onCard = same ?? card?.querySelector<HTMLElement>("a");
    if (onCard) onCard.focus({ preventScroll: true });
    else (page.gone ?? list.querySelector("a"))?.focus();
  };
}

/// Bring the error on a card into view: its button may be at the window's edge.
export const showCardError = (list: HTMLElement): void =>
  list.querySelector(".relay-why.text-danger")?.scrollIntoView({ block: "nearest" });
