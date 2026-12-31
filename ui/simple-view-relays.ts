// The Status page while the hive has more than its own relay: which relay it is
// about, the cards of all of them, the name a command has for each, and its
// session.

import { relayInAddress, relayMenu } from "./all-relays.ts";
import { relayCards, showCardError } from "./relay-cards.ts";
import type { RowAction } from "./relay-cards.ts";
import { copyOf, knownNames, shownName } from "./relay-copies.ts";
import { limitsCard } from "./relay-settings-model.ts";
import type { JoinedHive } from "./hive-choice.ts";
import type { AllRow } from "./several-relays.ts";
import { allRows, allText, canKeep, viewOf } from "./several-relays.ts";
import { invoke } from "./tauri.ts";
import { byId, names, openTask, page, showError } from "./simple-view-cards.ts";
import { askStop } from "./simple-view-dialogs.ts";
import { render, resumeLending, send, startContributing } from "./simple-view.ts";

const showCards = relayCards(byId("relay-rows"), {
  from: "status",
  act: (action, name) => actOn(action, name),
  open: (event, task) => void openTask(event, task),
});
export const showRows = (): void => showCards(allRowsNow(), page.failed);
/// Show the error on the card it is about, in view.
export const showFailed = (): void => {
  showRows();
  showCardError(byId("relay-rows"));
};
const showMenu = relayMenu(document.querySelector<HTMLElement>('.nav-item[title="Status"]')!);

export const allRowsNow = () =>
  page.all
    ? allRows(
        page.all,
        Math.floor((Date.now() - page.receivedAt) / 1000),
        page.starting ? page.startOf : null,
        page.joined ?? [],
      )
    : [];

// While the hive has several relays the page has a part for all of them, and one
// for each: what the address names. Everything about one relay is as it is when
// that relay is the only one.
export function renderAll(): void {
  const rows = allRowsNow();
  const focused = document.activeElement;
  const overview = rows.length > 0 && page.relay === null;
  byId("page-title").textContent =
    page.relay === null
      ? "Status"
      : shownName(page.relay, knownNames(page.all?.hive?.hive_name, page.joined ?? []));
  byId("btn-session").hidden = overview;
  byId("all-relays").hidden = !overview;
  if (overview) byId("state").hidden = true;
  byId("all-state").hidden = !overview;
  byId("stat-row").hidden = overview;
  byId("stop-row").hidden = overview;
  byId("recent-section").hidden = page.relay !== null;
  renderSettings(overview);
  if (overview) byId("details-card").hidden = true;
  if (overview) byId("agy-sign-in").hidden = true;
  if (page.relay !== null) byId("usage").hidden = true;

  const one = page.relay !== null;
  byId("stop-label").textContent = one ? "Stop this relay" : "Stop contributing";
  byId("btn-stop").textContent = one ? "Stop" : "Stop contributing";
  byId("stop-hint").textContent = one
    ? "The other relays keep going."
    : "Stop the relay and take no more tasks. Forager stays open.";
  byId("no-new-tasks-hint").textContent = overview
    ? "Every relay finishes its task, then takes no more."
    : "Finish the current task, then take no more.";
  if (overview) renderAllState(rows);

  showCards(overview ? rows : [], page.failed);
  showMenu(rows, page.relay);
  // What had the keyboard focus belongs to the part that is gone.
  const now = document.activeElement;
  if (focused !== document.body && (now === document.body || !now?.checkVisibility()))
    byId("page-title").focus();
}

// The card above the cards: what all relays do, and what is for all of them.
function renderAllState(rows: AllRow[]): void {
  const { title, detail } = allText(page.all!, rows);
  byId("all-title").textContent = title;
  byId("all-detail").textContent = detail;
  byId("btn-keep-all").hidden = !canKeep(page.all!);
  const stop = byId<HTMLButtonElement>("btn-stop-all");
  stop.hidden = !rows.some((row) => row.session);
  stop.disabled = !rows.some((row) => row.stop);
  const can = rows.filter((row) => row.noNewTasks !== null);
  const checkbox = byId<HTMLInputElement>("no-new-tasks");
  checkbox.disabled = can.length === 0;
  checkbox.checked = can.length > 0 && can.every((row) => row.noNewTasks);
}

// "No new tasks" for every relay that can take the change now.
export async function allNoNewTasks(enabled: boolean): Promise<void> {
  const change = allRowsNow().filter((row) => row.noNewTasks === !enabled);
  for (const { name } of change) {
    await send("set_no_new_tasks", { enabled, ...forRelay(name) });
    if (byId("error").textContent) break;
  }
}

// The way to the settings of the relay shown, and its limits.
function renderSettings(overview: boolean): void {
  const name = page.relay ?? page.all?.hive?.hive_name ?? null;
  const link = byId<HTMLAnchorElement>("settings-link");
  link.hidden = overview || name === null;
  // A copy has the settings of its relay.
  const known = knownNames(page.all?.hive?.hive_name, page.joined ?? []);
  if (name !== null)
    link.href = `relay-settings.html#${encodeURIComponent(copyOf(name, known).relay)}`;
  const short =
    overview || name === null ? "" : (page.all?.copies_short?.[name.toLowerCase()] ?? "");
  byId("copies-short").hidden = short === "";
  byId("copies-short").textContent = short;
  const limits = page.all && name !== null && !overview ? limitsCard(page.all, name) : null;
  byId("limits-card").hidden = limits === null;
  byId("limits-memory").textContent = limits?.memory ?? "";
  byId("limits-cpus").textContent = limits?.cpus ?? "";
  byId("limits-next").textContent = limits?.next ?? "";
}

// Show the relay the address names, or all of them when it names none that
// runs. A new part of the page begins at its title.
export function choose(): void {
  if (!page.all) return;
  const all = names();
  const asked = relayInAddress();
  const before = page.relay;
  page.relay = asked !== null && all.includes(asked) ? asked : null;
  if (before !== page.relay) page.shown = null;
  // An error, and what was saved, is about the relay that was shown.
  if (before !== page.relay) byId("saved").textContent = "";
  if (before !== page.relay) showError("");
  const own = page.all.hive?.hive_name;
  page.state =
    all.length === 0 || !own ? page.all : viewOf(page.all, page.relay ?? own, page.joined ?? []);
  if (page.joined === null) void askJoined();
}

// Which relays are saved beside the hive's own, and with which AI tools, is
// hivectl's to say.
export async function askJoined(): Promise<void> {
  page.joined ??= [];
  const before = page.joined;
  // Never null again, which would ask once more.
  page.joined = (await invoke<JoinedHive[]>("joined_hives").catch(() => before)) ?? before;
  if (!page.all) return;
  choose();
  render();
}

// A button on the card of one of all relays.
function actOn(action: RowAction, name: string): void {
  if (action === "stop") askStop(name);
  else if (action === "start") void startContributing(name);
  else if (action === "start-again") void resumeLending();
  else if (action === "session") void openSession(name);
  else if (action === "dismiss") void send("dismiss_relay", { relay: name });
  else {
    const shown = shownName(name, knownNames(page.all?.hive?.hive_name));
    void send(action, forRelay(name), `Could not ${action} ${shown}`);
  }
}

// The relay a command of this page is for. The hive's own relay has no name to
// a command when it is the only one.
export const ofRelay = () => forRelay(page.relay);

// The service knows the hive's own relay as the one without a name.
function forRelay(name: string | null): { relay?: string } {
  return name === null || name === page.all?.hive?.hive_name ? {} : { relay: name };
}

// Open the window with the session of `name`, or of the relay shown.
export async function openSession(name = page.relay): Promise<void> {
  showError("");
  try {
    await invoke("open_session", name === null ? {} : { relay: name });
  } catch (err) {
    showError(`Forager could not open the session: ${err}`, name);
    if (page.failed) showFailed();
  }
}

// What each relay did when the list of all was last said.
export const saidOf = new Map<string, string>();

// What changed in the list of all relays, for a screen reader: only what a
// relay does, not how long it has done it.
export function announceAll(): string | null {
  const news = allRowsNow().flatMap((row) => {
    const now = [row.label, row.detail].filter(Boolean).join(". ");
    const before = saidOf.get(row.name);
    saidOf.set(row.name, now);
    return before === now ? [] : [`${row.shown}: ${now}.`.replace("..", ".")];
  });
  return news.length === 0 ? null : news.join(" ");
}
