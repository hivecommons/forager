// The parts every list of finished tasks shares:
// asking for the finished tasks, and building the list or the card that stands
// in its place. Everything from the hive is put in as text.

import { KIND, clockTime, kindOf, sentence, taskDetail, taskName } from "./activity-model.ts";
import type { Activity, FinishedTask, Link, Message } from "./activity-model.ts";
import { invoke } from "./commands.ts";

/// Ask for the finished tasks of the last `days()` days. Only the answer to
/// the newest question goes to `show`: an older one is for another period or
/// another hive.
export function finishedTasks(
  days: () => number,
  show: (activity: Activity) => void,
): () => Promise<void> {
  let newest = 0;
  return async () => {
    const question = ++newest;
    let activity: Activity;
    try {
      activity = await invoke<Activity>("finished_tasks", { days: days() });
    } catch {
      activity = { state: "no_service" };
    }
    if (question === newest) show(activity);
  };
}

function make<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className = "",
  ...content: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  element.className = className;
  element.append(...content);
  return element;
}

function anchor({ text, href }: Link): HTMLAnchorElement {
  const link = make("a", "", text);
  link.href = href;
  return link;
}

function mark(task: FinishedTask): SVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const { name, mark } = KIND[kindOf(task)];
  const attributes = { class: "icon", width: "18", height: "18", viewBox: "0 0 20 20" };
  for (const [key, value] of Object.entries({ ...attributes, role: "img", "aria-label": name }))
    svg.setAttribute(key, value);
  const path = document.createElementNS(svg.namespaceURI, "path");
  path.setAttribute("d", mark);
  svg.append(path);
  return svg;
}

/// One row for each task. `time` gives the words for when it ended.
export function workList(
  tasks: FinishedTask[],
  time: (task: FinishedTask) => string = clockTime,
): HTMLUListElement {
  const rows = tasks.map((task) => {
    const how = sentence(task).map((part) => (typeof part === "string" ? part : anchor(part)));
    const detail = taskDetail(task);
    const text = make("div", "row-text", make("p", "row-label", taskName(task)));
    text.append(make("p", "row-desc", ...how));
    if (detail) text.append(make("p", "row-desc", detail));
    const ended = make("time", "row-meta", time(task));
    if (ended.textContent) ended.dateTime = task.ended_at;
    const row = make("li", "row", mark(task), text, ended);
    row.dataset.kind = kindOf(task);
    return row;
  });
  const list = make("ul", "row-list work", ...rows);
  // Safari takes a list without marks for no list.
  list.setAttribute("role", "list");
  return list;
}

/// The card with `message`, and "Try again", which calls `retry`.
export function messageCard(message: Message, retry: () => void): HTMLElement {
  const card = make("div", "card work-none", make("p", "", message.title));
  if (message.hint) card.append(make("p", "hint", message.hint));
  const actions = make("p", "work-actions");
  if (message.retry) {
    const button = make("button", "btn", "Try again");
    button.type = "button";
    button.addEventListener("click", retry);
    actions.append(button);
  }
  if (message.link) actions.append(anchor(message.link));
  if (actions.childElementCount > 0) card.append(actions);
  return card;
}

/// Put `content` in `box`. When the keyboard was in what goes away, it goes on
/// from `heading`.
export function fill(box: HTMLElement, heading: HTMLElement, ...content: Node[]): void {
  const focused = box.contains(document.activeElement);
  box.replaceChildren(...content);
  if (focused) heading.focus();
}
