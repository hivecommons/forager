// The Status page while more than one relay runs: which relay it is about, the
// cards of all of them, the name a command has for each, and its session.

import { relayInAddress, relayMenu } from "./all-relays.ts";
import { copyOf, knownNames, sameName, shownName } from "./relay-copies.ts";
import { relayCards, summaryText } from "./relay-cards-model.ts";
import type { CardAction } from "./relay-cards-model.ts";
import { openCardWork, relayCardList } from "./relay-cards.ts";
import { limitsCard } from "./relay-settings-model.ts";
import type { JoinedHive } from "./hive-choice.ts";
import { allRows, canKeep, relayNames, viewOf } from "./several-relays.ts";
import { invoke } from "./commands.ts";
import { byId, page } from "./simple-view-cards.ts";
import { consentMissing, firstStep } from "./simple-view-model.ts";
import { afterTaskText, relayStarting, relayStopped } from "./relay-status.ts";
import { askStop } from "./simple-view-dialogs.ts";
import { render, resumeLending, send, startContributing } from "./simple-view.ts";

export const showCards = relayCardList(byId("relay-rows"), {
  act: (action, name) => actOn(action, name),
  open: (event, work) => void openCardWork(event, work, byId("error")),
  session: (name) => void openSessionNamed(name),
  dismiss: (name) => void send("dismiss_relay", { relay: name }),
  // A relay has a page of its own only while it runs or has ended: the name
  // of one that is only saved would lead nowhere.
  linkName: (card) => relayNames(page.all).includes(card.name),
  signInPage: "",
});
const showMenu = relayMenu(document.querySelector<HTMLElement>('.nav-item[title="Status"]')!);

// The cards of every relay of the hive, the same as on Your relays. Where the
// banner already leads where the hive's own card would, the card leaves the
// step off: a page says a way on once.
const cardsNow = () => {
  if (!page.all) return [];
  const cards = relayCards(
    pressedStart(page.all),
    page.joined ?? [],
    Math.floor((Date.now() - page.receivedAt) / 1000),
    false,
  );
  const step = page.state ? firstStep(page.state) : null;
  return step === null
    ? cards
    : cards.map((card) =>
        card.own && card.step !== null && card.step.href === step.href
          ? { ...card, step: null }
          : card,
      );
};

// A start pressed on this page is on its way before the service says so: its
// card says "Starting…" meanwhile, as its row did.
function pressedStart<T extends { starting?: unknown }>(all: T): T {
  if (!page.starting || all.starting || page.startOf === null) return all;
  return { ...all, starting: { relay: page.startOf, downloading: false, since: 0 } };
}

export const allRowsNow = () =>
  page.all
    ? allRows(
        page.all,
        Math.floor((Date.now() - page.receivedAt) / 1000),
        page.starting ? page.startOf : null,
        page.joined ?? [],
      )
    : [];

// The page's own primary action, when it has one: a card's Start is then no
// second one.
let quiet = false;

// The cards again, for their running times, as the page last had them.
export const refreshCards = () => showCards(cardsNow(), {}, quiet);

// Whether the page is about all the relays, with a card for each: while no
// relay is chosen and more than one runs, has ended or is saved. A start alone
// can add a temporary card. Keep the running relay's banner until another
// relay is saved, runs or ends.
export function showsCards(): boolean {
  const hive = page.all?.hive?.hive_name ?? "";
  const saved = page.joined?.find((profile) => sameName(profile.name, hive))?.relays;
  return page.relay === null && (relayNames(page.all).length > 0 || Boolean(saved?.length));
}

// While more than one relay runs the page has a part for all of them, and one
// for each: what the address names. Everything about one relay is as it is when
// that relay is the only one.
export function renderAll(): void {
  const names = relayNames(page.all);
  const rows = allRowsNow();
  const focused = document.activeElement;
  const hive = page.all?.hive?.hive_name;
  const overview = showsCards();
  const cards = overview ? cardsNow() : [];
  renderNoNewTasks(overview);
  byId("page-title").textContent =
    names.length === 0 || page.relay === null
      ? "Status"
      : shownName(page.relay, knownNames(page.all?.hive?.hive_name));
  byId("btn-session").hidden = overview;
  byId("all-relays").hidden = !overview;
  byId("stat-row").hidden = overview;
  byId("no-new-tasks-row").hidden = false;
  byId("recent-section").hidden = page.relay !== null;
  renderSettings(overview);
  if (overview) byId("details-card").hidden = true;
  if (overview) byId("agy-sign-in").hidden = true;
  if (page.relay !== null) byId("usage").hidden = true;

  // The stop of one relay is on its card; the row is for the page of one.
  byId("stop-row").hidden = overview;
  const stop = byId<HTMLButtonElement>("btn-stop");
  byId("stop-label").textContent = page.relay === null ? "Stop contributing" : "Stop this relay";
  stop.textContent = page.relay === null ? "Stop contributing" : "Stop";
  byId("stop-hint").textContent =
    page.relay === null
      ? "Stop the relay and take no more tasks. Forager stays open."
      : "The other relays keep going.";

  quiet = false;
  if (overview && page.all) {
    // The card at the top: how many work, which relay that is, and the one
    // stop of them all. While a stop waits for tasks to be done, the line
    // under the count says that instead.
    const said = summaryText(cards, hive ?? "");
    const waiting = afterTaskText(page.all);
    const title = byId("all-summary-title");
    title.textContent = said.count;
    title.classList.toggle("relays-working", said.active);
    byId("all-summary-working").textContent = waiting ?? said.working;
    const kept = canKeep(page.all);
    const keep = byId<HTMLButtonElement>("btn-keep-all");
    keep.hidden = !kept;
    // To take a stop back is the one thing to do while it waits.
    keep.classList.add("btn-primary");
    // While no relay runs nor starts there is nothing to stop.
    const stopAll = byId<HTMLButtonElement>("btn-stop-all");
    stopAll.hidden = !said.running;
    stopAll.disabled = page.all.after_task === "Quit" || rows.every((row) => !row.stop);
    // The banner keeps its place only while it has an action of its own that
    // the cards do not offer: consent, the setup checklist, a key or a
    // sign-in, or Start again, which starts every relay that ran until a
    // restart. Its own start and pause are the cards' now.
    const step = page.state ? firstStep(page.state) : null;
    const restart =
      page.all.mode === "NeedsAttention" && Boolean(page.all.reason?.LendingPausedAfterRestart);
    byId("state").hidden = step === null && !restart;
    byId("btn-start").hidden = true;
    byId("start-choose").hidden = true;
    byId("btn-pause").hidden = step === null;
    quiet = kept || step !== null || restart;
  }

  showCards(cards, {}, quiet);
  showMenu(rows, page.relay);
  // What had the keyboard focus belongs to the part that is gone.
  const now = document.activeElement;
  if (focused !== document.body && (now === document.body || !now?.checkVisibility()))
    byId("page-title").focus();
}

// The overview switch applies to each running relay that can change its intake.
let changingIntake = false;

function intakeRelays() {
  const state = page.all;
  const own = state?.hive?.hive_name;
  if (!state || !own) return [];
  const rows = state.relays ?? [];
  const relays = rows.some((row) => row.name === own) ? rows : [{ ...state, name: own }, ...rows];
  return relays.filter(
    (row) =>
      row.relay &&
      !relayStopped(row) &&
      row.mode !== "Paused" &&
      !row.after_task &&
      // A relay hivectl is bringing back has no container to hold.
      !relayStarting(row),
  );
}

function renderNoNewTasks(overview: boolean): void {
  byId("no-new-tasks-hint").textContent = overview
    ? "Every relay finishes its task, then takes no more."
    : "Finish the current task, then take no more.";
  if (!overview) return;
  const relays = intakeRelays();
  const checkbox = byId<HTMLInputElement>("no-new-tasks");
  checkbox.disabled = changingIntake || relays.length === 0;
  checkbox.checked = relays.length > 0 && relays.every((row) => row.mode === "Draining");
}

export async function allNoNewTasks(enabled: boolean): Promise<void> {
  if (changingIntake) return;
  changingIntake = true;
  renderNoNewTasks(true);
  try {
    const errors: string[] = [];
    for (const row of intakeRelays()) {
      if ((row.mode === "Draining") === enabled) continue;
      await send(
        "set_no_new_tasks",
        { enabled, ...forRelay(row.name) },
        `Forager could not change No new tasks for ${row.name}`,
      );
      const error = byId("error").textContent;
      if (error) errors.push(error);
    }
    byId("error").textContent = errors.join(" ");
  } finally {
    changingIntake = false;
    render();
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
  // The cards of all relays need what hivectl says about each: its tool and
  // model. A relay's own page needs it for the button of a refused key.
  const rows = [...(page.all.relays ?? []), ...(page.all.ended ?? [])];
  const needed =
    page.relay === null || rows.some((row) => row.reason?.ToolKeyRefused) || page.relay !== own;
  if (needed && page.joined === null) void askJoined();
}

// hivectl knows which relays and tools are saved, including changes made
// from another tab or a terminal while this page was in the background.
let askingJoined = false;
export async function askJoined(): Promise<void> {
  if (askingJoined) return;
  askingJoined = true;
  page.joined ??= [];
  const answer = await invoke<JoinedHive[] | null>("joined_hives").catch(() => null);
  askingJoined = false;
  if (Array.isArray(answer)) page.joined = answer;
  choose();
  render();
}

// A button of a relay's card.
function actOn(action: CardAction, name: string): void {
  const shown = shownName(name, knownNames(page.all?.hive?.hive_name));
  if (action === "stop") askStop(name);
  else if (action === "start") {
    // Nothing starts before the consent: Start leads to it instead, as the
    // banner's Review consent does, rather than to the service's refusal.
    if (page.all && consentMissing(page.all)) {
      window.location.href = "consent.html";
      return;
    }
    // A relay that has not started again since a restart is started with the
    // others that waited, as the card above the cards does.
    // The hive's own relay waits for the same press while the service says
    // lending paused after a restart.
    const own = name === page.all?.hive?.hive_name;
    const afterRestart = Boolean(page.all?.reason?.LendingPausedAfterRestart);
    if (page.all?.not_started_again?.includes(name) || (own && afterRestart))
      void resumeLending(name);
    else void startContributing(name);
  } else void send(action, forRelay(name), `Could not ${action} ${shown}`);
}

// The relay a command of this page is for. The hive's own relay has no name to
// a command when it is the only one.
export const ofRelay = () => forRelay(page.relay);

// The service knows the hive's own relay as the one without a name.
function forRelay(name: string | null): { relay?: string } {
  return name === null || name === page.all?.hive?.hive_name ? {} : { relay: name };
}

// Open the window with the session of the relay a card names. The hive's own
// relay has no name to the service.
async function openSessionNamed(name: string): Promise<void> {
  byId("error").textContent = "";
  try {
    await invoke("open_session", name === page.all?.hive?.hive_name ? {} : { relay: name });
  } catch (err) {
    byId("error").textContent = `Forager could not open the session: ${err}`;
  }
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
