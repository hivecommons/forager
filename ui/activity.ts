// Activity: what the contributor's relays have done on the chosen hive, by
// day. The hive keeps the list; this page only asks for it and shows it.

import { fill, finishedTasks, messageCard, workList } from "./activity-list.ts";
import { byDay, kindOf, noList, totals } from "./activity-model.ts";
import type { Activity } from "./activity-model.ts";
import { onNewDay } from "./new-day.ts";
import {
  KIND_ICON,
  sidebarKind,
  sidebarLabel,
  sidebarName,
  taskRunning,
} from "./simple-view-model.ts";
import type { SimpleState } from "./simple-view-model.ts";
import { invoke, listen } from "./commands.ts";

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

const period = byId<HTMLSelectElement>("period");
const filter = byId<HTMLSelectElement>("filter");
const list = byId("work");

// What is shown, or null while it is asked for.
let activity: Activity | null = null;
// The hive the last state names; undefined before the first.
let hive: string | null | undefined;
// Whether a state may bring a new try after the service did not answer: once
// for each connection, as a state comes every few seconds.
let mayAsk = true;

const card = (title: string) => messageCard({ title }, load);

function render(): void {
  const tasks = activity?.state === "tasks" ? activity.tasks : [];
  const { finished, opened, back, failed } = totals(tasks);
  const counts = { finished, opened, back, failed };
  for (const [name, count] of Object.entries(counts))
    byId(`total-${name}`).textContent = `${count}`;
  byId("totals").hidden = tasks.length === 0;
  byId("foot").hidden = tasks.length === 0;
  byId("more").hidden = !(activity?.state === "tasks" && activity.more);
  if (activity) {
    const name = "hive" in activity ? ` on ${activity.hive}` : "";
    byId("subtitle").textContent = `Your finished work${name}, newest first.`;
  }

  const shown = tasks.filter((task) => !filter.value || kindOf(task) === filter.value);
  const none =
    activity &&
    noList(activity, Number(period.value), "work", "Nothing is lost: the hive keeps the list.");
  const heading = byId("title");
  if (activity === null) fill(list, heading, card("Loading your work…"));
  else if (none) fill(list, heading, messageCard(none, load));
  else if (shown.length === 0) fill(list, heading, card("No task in this period is of that kind."));
  else
    fill(
      list,
      heading,
      ...byDay(shown, new Date()).map((day, index) => {
        const section = document.createElement("section");
        const title = document.createElement("h2");
        title.className = "section-title";
        title.id = `day-${index}`;
        title.textContent = day.name;
        section.setAttribute("aria-labelledby", title.id);
        section.append(title, workList(day.tasks));
        return section;
      }),
    );
  byId("said").textContent =
    shown.length === 0
      ? (list.querySelector("p")?.textContent ?? "")
      : `${shown.length} ${shown.length === 1 ? "task" : "tasks"} shown.`;
}

const ask = finishedTasks(
  () => Number(period.value),
  (answer) => {
    activity = answer;
    render();
  },
);

function load(): void {
  activity = null;
  render();
  void ask();
}

// What Forager is doing, at the foot of the sidebar, in the words and the shape
// the Status page has for it.
function renderSidebar(state: SimpleState | null): void {
  const kind = state ? sidebarKind(state, taskRunning(state)) : "disconnected";
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = state ? sidebarLabel(state) : "Not connected";
  byId("sidebar-hive").textContent = state ? sidebarName(state) : "";
}

function receive(state: SimpleState | null): void {
  renderSidebar(state);
  if (!state) {
    mayAsk = true;
    return;
  }
  const next = state.hive?.hive_name ?? null;
  // Another hive has another list.
  const otherHive = hive !== undefined && hive !== next;
  if (otherHive || (activity?.state === "no_service" && mayAsk)) {
    mayAsk = false;
    load();
  }
  hive = next;
}

period.addEventListener("change", load);
filter.addEventListener("change", render);
// The words that name a day are right whenever the contributor looks, also
// in a tab that stayed open over midnight, without a new ask.
onNewDay(() => {
  if (activity !== null) render();
});
load();

let told = false;
void listen<SimpleState>("forager://state", (state) => {
  told = true;
  receive(state);
});
void listen<null>("forager://disconnected", () => {
  told = true;
  receive(null);
});
void invoke<SimpleState>("get_state")
  .catch(() => null)
  .then((state) => {
    // The answer is older than anything told in the meantime.
    if (!told) receive(state);
  });
