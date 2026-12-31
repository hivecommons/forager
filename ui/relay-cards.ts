// The card of one relay, as Your relays and Status show it: the AI tool's
// logo, the relay's name and whose it is, its state, its task, what it runs
// with, and its buttons. Both pages fill the same list, so a relay's card is
// the same on both.

import { TOOL_ICONS } from "./tool-icons.ts";
import { toolInfo } from "./ai-tool.ts";
import type { CardAction, RelayCard } from "./relay-cards-model.ts";

export type { CardAction } from "./relay-cards-model.ts";

/// A task or a repair of the contributor's, and where it is on GitHub.
export interface CardWork {
  address: string;
  repository: string;
  number: string;
}

/// What a page does with a card's controls. `open` opens a task or a repair
/// on GitHub. `linkName` makes a relay's name a link to its own page
/// (Status); on Your relays the name is plain text. `signInPage` is the page
/// the steps of a sign-in to agy are on.
export interface CardHandlers {
  act: (action: CardAction, relay: string) => void;
  open: (event: Event, work: CardWork) => void;
  session: (relay: string) => void;
  dismiss?: (relay: string) => void;
  linkName: boolean;
  signInPage: string;
  /// Stop asks whether to finish the task first, in a question of the page's
  /// own (Status), so the card has one Stop and no Finish beside it. On Your
  /// relays the two buttons are the question.
  stopAsks?: boolean;
}

/// The words on an action's button. "Stop" and "Finish" say what happens to
/// the task when there is one to choose about.
export function cardLabel(action: CardAction, taskRunning: boolean): string {
  switch (action) {
    case "start":
      return "Start";
    case "pause":
      return "Pause";
    case "resume":
      return "Resume";
    case "finish":
      return "Finish the task, then stop";
    case "stop":
      return taskRunning ? "Hand the task back and stop" : "Stop";
    case "remove":
      return "Remove";
  }
}

/// Returns what fills `list`: one card per relay. The list is rebuilt only
/// when something in it changed, and the keyboard focus stays on the same
/// control of the same relay, or goes to the relay's name. `quiet` is true
/// while the page has a primary action of its own, so that a card's Start is
/// not a second one.
export function relayCardList(
  list: HTMLElement,
  handlers: CardHandlers,
): (cards: RelayCard[], errors?: Record<string, string>, quiet?: boolean) => void {
  let shown = "";
  return (cards, errors = {}, quiet = false) => {
    const next = JSON.stringify([cards, errors, quiet]);
    if (next === shown) return;
    shown = next;
    const focused = list.contains(document.activeElement)
      ? (document.activeElement as HTMLElement)
      : null;
    const relay = focused?.closest("li")?.dataset.relay;
    const control = focused?.dataset.control;

    list.replaceChildren(
      ...cards.map((card) => {
        const item = document.createElement("li");
        item.className = "relay-card";
        item.dataset.relay = card.name;
        item.dataset.kind = card.kind;

        // The tool's logo, the relay's name and whose it is, and its state.
        const head = document.createElement("div");
        head.className = "relay-card-head";
        const logo = document.createElement("span");
        logo.className = "relay-card-logo";
        logo.setAttribute("aria-hidden", "true");
        logo.innerHTML = TOOL_ICONS[card.tool] ?? TOOL_ICONS.claude;
        const title = document.createElement("div");
        title.className = "relay-card-title";
        const name = document.createElement("h3");
        name.className = "relay-card-name";
        if (handlers.linkName) {
          const link = document.createElement("a");
          link.href = `#relay=${encodeURIComponent(card.name)}`;
          link.textContent = card.shown;
          link.dataset.control = "name";
          name.append(link);
        } else {
          name.textContent = card.shown;
          name.dataset.control = "name";
          // The place the keyboard focus goes to when the control that had
          // it is gone.
          name.tabIndex = -1;
        }
        const sub = document.createElement("p");
        sub.className = "relay-card-sub";
        sub.textContent = card.own ? "The hive's own relay" : "A relay you added";
        title.append(name, sub);
        const chip = document.createElement("span");
        chip.className = "relay-card-state";
        chip.dataset.kind = card.kind;
        chip.textContent = card.state;
        head.append(logo, title, chip);
        item.append(head);

        // The task with its running time, while the relay works on one.
        if (card.task) {
          const box = document.createElement("div");
          box.className = "relay-card-task";
          const what = document.createElement("p");
          if (card.task.address) {
            const work: CardWork = card.task as CardWork;
            const link = document.createElement("a");
            link.href = card.task.address;
            link.textContent = card.task.words;
            link.dataset.control = "task";
            link.setAttribute("aria-label", `${card.task.words} on GitHub, opens in your browser`);
            link.addEventListener("click", (event) => handlers.open(event, work));
            what.append(link);
          } else {
            what.textContent = card.task.words;
          }
          const time = document.createElement("p");
          time.className = "relay-card-task-time";
          time.textContent = card.task.time;
          box.append(what, time);
          item.append(box);
        }

        // Without a task, why the relay does nothing is where the task would
        // be, and only there.
        const whyFirst = card.task === null && card.why !== null;
        if (whyFirst) {
          const line = document.createElement("p");
          line.className = "relay-card-why";
          line.textContent = card.why;
          item.append(line);
        }

        // What the relay does beside its task: a repair of one of the
        // contributor's pull requests, or a look at all of them.
        card.beside.forEach((work, index) => {
          const line = document.createElement("p");
          line.className = "relay-card-beside";
          if (work.address) {
            const onGitHub = work as CardWork;
            const link = document.createElement("a");
            link.href = work.address;
            link.textContent = `${work.words} ${work.name}`;
            link.dataset.control = `beside ${index}`;
            link.setAttribute("aria-label", `${work.name} on GitHub, opens in your browser`);
            link.addEventListener("click", (event) => handlers.open(event, onGitHub));
            line.append(link);
          } else {
            line.textContent = work.words;
          }
          const time = document.createElement("p");
          time.className = "relay-card-task-time";
          time.textContent = work.time;
          item.append(line, time);
        });

        // What the relay runs with.
        const facts = document.createElement("dl");
        facts.className = "relay-card-facts";
        const fact = (label: string, value: string) => {
          const term = document.createElement("dt");
          term.textContent = label;
          const desc = document.createElement("dd");
          desc.textContent = value;
          facts.append(term, desc);
        };
        fact(
          "AI tool",
          toolInfo(card.tool).label + (card.savedForHive ? " (saved for this hive)" : ""),
        );
        if (card.model !== null) fact("Model", card.model);
        fact("Role", card.role ?? "None: general work");
        item.append(facts);

        // Why the relay does nothing, and an error of its own.
        for (const [className, text] of [
          ["relay-card-why", whyFirst ? null : card.why],
          ["relay-card-why", card.note],
          ["relay-card-error", errors[card.name] ?? card.error],
        ] as const)
          if (text) {
            const line = document.createElement("p");
            line.className = className;
            // An error of one relay is on that relay's card only, and a
            // screen reader hears it as it heard the page's line before.
            if (className === "relay-card-error") line.setAttribute("role", "alert");
            line.textContent = text;
            item.append(line);
          }

        // The buttons, lined up across the cards.
        const actions = document.createElement("div");
        actions.className = "relay-card-actions";
        const button = (words: string, action: CardAction | "session", wait = false) => {
          const press = document.createElement("button");
          press.type = "button";
          press.className = action === "start" && !quiet ? "btn btn-primary" : "btn";
          press.textContent = words;
          press.dataset.control = action === "resume" ? "pause" : action;
          // The cards have the same buttons: say which relay each one is for.
          press.setAttribute("aria-label", `${words}: ${card.shown}`);
          // Not `disabled`, which would lose the keyboard focus.
          if (wait) press.setAttribute("aria-disabled", "true");
          press.addEventListener("click", () => {
            if (wait) return;
            if (action === "session") handlers.session(card.name);
            else handlers.act(action, card.name);
          });
          actions.append(press);
        };
        if (card.signIn) {
          const link = document.createElement("a");
          link.className = "btn btn-primary";
          link.dataset.control = "sign-in";
          link.textContent = "Sign in";
          link.href = `${handlers.signInPage}#relay=${encodeURIComponent(card.name)}`;
          link.setAttribute("aria-label", `Sign in: ${card.shown}`);
          actions.append(link);
        }
        if (card.step) {
          const link = document.createElement("a");
          link.className = "btn";
          link.dataset.control = "step";
          link.textContent = card.step.words;
          link.href = card.step.href;
          link.setAttribute("aria-label", `${card.step.words}: ${card.shown}`);
          actions.append(link);
        }
        for (const action of card.actions) {
          if (handlers.stopAsks && action === "finish") continue;
          const words =
            handlers.stopAsks && action === "stop" ? "Stop" : cardLabel(action, card.task !== null);
          button(words, action, action === "start" && card.wait);
        }
        // A relay that runs has a session to look at, also while it is paused
        // or finishes its last task.
        if (card.actions.includes("stop")) button("Open session", "session");
        const settings = document.createElement("a");
        settings.className = "btn";
        settings.dataset.control = "settings";
        settings.textContent = "Settings";
        // A copy has the settings of its relay; the hive's own relay has a
        // page of the same kind, which the Status page already leads to.
        settings.href = `relay-settings.html#${encodeURIComponent(card.settings)}`;
        settings.setAttribute("aria-label", `Settings: ${card.shown}`);
        actions.append(settings);
        if (card.dismiss && handlers.dismiss) {
          const press = document.createElement("button");
          press.type = "button";
          press.className = "btn";
          press.dataset.control = "dismiss";
          press.textContent = "Dismiss";
          press.setAttribute("aria-label", `Dismiss: ${card.shown}`);
          press.addEventListener("click", () => handlers.dismiss!(card.name));
          actions.append(press);
        }
        item.append(actions);
        return item;
      }),
    );
    if (!focused) return;
    const item = [...list.children].find((each) => (each as HTMLElement).dataset.relay === relay);
    const same = item?.querySelector<HTMLElement>(`[data-control="${control}"]`);
    // In the same card the page stays where it is. WebKit scrolls to what
    // gets the focus only later, and an error that was brought into view
    // meanwhile would be out of sight again.
    const inRow = same ?? item?.querySelector<HTMLElement>("a, [tabindex='-1']");
    if (inRow) inRow.focus({ preventScroll: true });
    else list.querySelector<HTMLElement>("a, [tabindex='-1']")?.focus();
  };
}
