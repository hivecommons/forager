// The Status page while more than one relay runs: which relay it is about, the
// list of all of them, the name a command has for each, and its session.

import { relayInAddress, relayList, relayMenu } from "./all-relays.ts";
import type { RowAction } from "./all-relays.ts";
import { copyOf, knownNames, shownName } from "./relay-copies.ts";
import { limitsCard } from "./relay-settings-model.ts";
import type { JoinedHive } from "./hive-choice.ts";
import { allRows, canKeep, relayNames, stopAllText, viewOf } from "./several-relays.ts";
import { invoke } from "./tauri.ts";
import { byId, openTask, page } from "./simple-view-cards.ts";
import { askStop } from "./simple-view-dialogs.ts";
import { render, resumeLending, send, startContributing } from "./simple-view.ts";

export const showRows = relayList(
  byId("relay-rows"),
  (action, name) => actOn(action, name),
  (event, task) => void openTask(event, task),
);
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

// While more than one relay runs the page has a part for all of them, and one
// for each: what the address names. Everything about one relay is as it is when
// that relay is the only one.
export function renderAll(): void {
  const names = relayNames(page.all);
  const rows = allRowsNow();
  const focused = document.activeElement;
  const overview = names.length > 0 && page.relay === null;
  byId("page-title").textContent =
    names.length === 0
      ? "Status"
      : page.relay === null
        ? "All relays"
        : shownName(page.relay, knownNames(page.all?.hive?.hive_name));
  const kept = overview && canKeep(page.all!);
  const add = byId("add-relay");
  add.hidden = !overview;
  // To take a stop back is the one thing to do while it waits.
  add.classList.toggle("btn-primary", !kept);
  byId("btn-session").hidden = overview;
  byId("all-relays").hidden = !overview;
  if (overview) byId("state").hidden = true;
  byId("stat-row").hidden = overview;
  byId("no-new-tasks-row").hidden = overview;
  byId("recent-section").hidden = page.relay !== null;
  renderSettings(overview);
  if (overview) byId("details-card").hidden = true;
  if (overview) byId("agy-sign-in").hidden = true;
  if (page.relay !== null) byId("usage").hidden = true;

  const keep = byId("btn-keep-all");
  keep.hidden = !kept;
  keep.classList.add("btn-primary");
  const stop = byId<HTMLButtonElement>("btn-stop");
  byId("stop-label").textContent = page.relay === null ? "Stop contributing" : "Stop this relay";
  stop.textContent = overview ? "Stop all" : page.relay === null ? "Stop contributing" : "Stop";
  byId("stop-hint").textContent = overview
    ? stopAllText(page.all!)
    : page.relay === null
      ? "Stop the relay and take no more tasks. Forager stays open."
      : "The other relays keep going.";
  if (overview) stop.disabled = page.all?.after_task === "Quit" || rows.every((row) => !row.stop);

  showRows(overview ? rows : []);
  showMenu(rows, page.relay);
  // What had the keyboard focus belongs to the part that is gone.
  const now = document.activeElement;
  if (focused !== document.body && (now === document.body || !now?.checkVisibility()))
    byId("page-title").focus();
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
  const names = relayNames(page.all);
  const asked = relayInAddress();
  const before = page.relay;
  page.relay = asked !== null && names.includes(asked) ? asked : null;
  if (before !== page.relay) page.shown = null;
  // An error, and what was saved, is about the relay that was shown.
  if (before !== page.relay) byId("saved").textContent = "";
  if (before !== page.relay) byId("error").textContent = "";
  const own = page.all.hive?.hive_name;
  page.state =
    names.length === 0 || !own ? page.all : viewOf(page.all, page.relay ?? own, page.joined ?? []);
  // The list of all relays needs the tools only for the button of a refused key.
  const rows = [...(page.all.relays ?? []), ...(page.all.ended ?? [])];
  const needed =
    page.relay === null ? rows.some((row) => row.reason?.ToolKeyRefused) : page.relay !== own;
  if (needed && page.joined === null) void askJoined();
}

// Which AI tool a named relay has is hivectl's to say.
async function askJoined(): Promise<void> {
  page.joined = [];
  page.joined = await invoke<JoinedHive[]>("joined_hives").catch(() => []);
  choose();
  render();
}

// A button of the list of all relays.
function actOn(action: RowAction, name: string): void {
  if (action === "stop") askStop(name);
  else if (action === "start") void startContributing(name);
  else if (action === "start-again") void resumeLending();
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

// Open the window with the session of the relay shown.
export async function openSession(): Promise<void> {
  byId("error").textContent = "";
  try {
    await invoke("open_session", page.relay === null ? {} : { relay: page.relay });
  } catch (err) {
    byId("error").textContent = `Forager could not open the session: ${err}`;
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
