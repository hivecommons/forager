// Simple View: while a task runs, its hive, repository, issue or pull
// request, and running time; Forager's state in words, colour and
// shape; Pause and "No new tasks".
//
// The page is split into four files: this one shows a state, sends the
// commands and wires the page's controls; simple-view-cards.ts holds what the
// parts share, in one `page` object, and the banner and cards of one relay;
// simple-view-relays.ts the list of all relays and which one the page is
// about; simple-view-dialogs.ts the stop and quit dialogs. Only
// simple-view-cards.ts is ready when another part loads, so the others call
// each other from functions only.

import { signInCommand } from "./ai-tool.ts";
import {
  announcement,
  bannerKind,
  bannerLabel,
  firstStep,
  ownRelayStarts,
  pauseControl,
  relayRunning,
  sidebarKind,
  sidebarLabel,
  sidebarName,
  startOffer,
  whyLine,
  windowTitle,
  withToolName,
} from "./simple-view-model.ts";
import type { SimpleState } from "./simple-view-model.ts";
import { failureText, startCancelled, startFailure, works } from "./relay-status.ts";
import { viewOf, whyRelay } from "./several-relays.ts";
import { knownNames, shownName } from "./relay-copies.ts";
import { recentWork } from "./recent-work.ts";
import { notStartedCard } from "./not-started-again.ts";
import { takeSaved } from "./saved-news.ts";
import { slowStartCard } from "./slow-start.ts";
import { invoke, listen } from "./tauri.ts";
import {
  byId,
  names,
  several,
  showError,
  STARTING,
  renderDetails,
  showInBanner,
  showInSidebar,
  renderTask,
  renderBeside,
  openTask,
  renderUsage,
  renderAgySignIn,
  copyCommand,
  renderTool,
  page,
} from "./simple-view-cards.ts";
import { renderStop, renderQuit, openQuitAtHash, wireDialogs } from "./simple-view-dialogs.ts";
import {
  showRows,
  showFailed,
  allRowsNow,
  allNoNewTasks,
  askJoined,
  choose,
  ofRelay,
  openSession,
  saidOf,
  announceAll,
  renderAll,
} from "./simple-view-relays.ts";

// Where the keyboard focus goes when the control that had it goes: to what
// can be done next.
const nextControl = (): HTMLElement =>
  ["attention-action", "btn-start", "start-choose", "btn-pause"]
    .map((id) => byId<HTMLButtonElement>(id))
    .find((control) => !control.hidden && !control.disabled) ?? byId("choose-hive-link");

const showSlowStart = slowStartCard(nextControl);

const showNotStarted = notStartedCard(
  byId("not-started"),
  // It starts those relays, not the one the banner is about.
  () => void resumeLending(page.all?.not_started_again?.[0]),
  () => void send("dismiss_not_started_again", {}, "Could not dismiss that"),
  () => byId("page-title"),
);

// Start the relays again that ran until a restart, `first` before the others.
export async function resumeLending(first?: string): Promise<void> {
  if (page.starting) return;
  page.starting = true;
  // In the list it is the row of the hive's own relay that has the button.
  page.startOf = first ?? page.relay ?? (several() ? (page.all?.hive?.hive_name ?? null) : null);
  // So that the outcome is said also when it is the same as before.
  page.shown = null;
  render();
  byId("announce").textContent = STARTING;
  await send("start_contributing", { resume: true }, "Could not start");
}

export function render(): void {
  if (!page.state || !page.all) return;
  const running = works(page.state);
  // A start pressed here is on its way before the service's state says so.
  const pressed = page.starting && (page.startOf ?? page.relay) === page.relay;
  // The hive's own relay has a card in place of the banner while it starts.
  const elsewhere =
    page.relay !== null && page.all.starting?.relay === page.relay && !ownRelayStarts(page.state);
  const begins = !relayRunning(page.state) && (pressed || elsewhere);
  const kind = begins ? "working" : bannerKind(page.state, running);
  const label = begins && !ownRelayStarts(page.state) ? "Starting…" : bannerLabel(page.state);
  showInBanner(kind, label, begins);
  if (several()) {
    const foot = sidebarLabel(page.all);
    showInSidebar(sidebarKind(page.all, running), foot, sidebarName(page.all));
    document.title = windowTitle(
      page.state.mode,
      page.relay === null
        ? foot
        : `${shownName(page.relay, knownNames(page.all.hive?.hive_name))}: ${label}`,
    );
  } else {
    // An added relay that starts is not what the banner is about.
    const foot = begins ? label : sidebarLabel(page.all);
    showInSidebar(begins ? kind : sidebarKind(page.all, running), foot, sidebarName(page.all));
    document.title = windowTitle(page.state.mode, foot);
  }

  renderDetails();
  byId("details-card").hidden = false;
  renderTask();
  renderBeside();
  renderUsage();
  renderTool();
  renderAgySignIn();
  // The container has the name of the relay shown.
  if (page.relay !== null && page.state.relay)
    byId("agy-command").textContent = signInCommand(page.relay, page.state.relay.isolation);
  // While a start is on its way, why nothing ran before it is not news.
  byId("why").textContent = begins
    ? STARTING
    : page.relay === null
      ? whyLine(page.state)
      : whyRelay(page.state);

  const pause = pauseControl(page.state);
  const button = byId<HTMLButtonElement>("btn-pause");
  // Read before anything is disabled: a disabled control does not keep the
  // keyboard focus.
  const focused = document.activeElement;
  button.textContent = pause.label;
  button.disabled = pause.disabled;
  // Resume is the one thing to do while paused.
  button.classList.toggle("btn-primary", pause.label === "Resume");
  const offer = startOffer(page.state);
  button.hidden = offer !== null;
  const start = byId<HTMLButtonElement>("btn-start");
  start.hidden = offer !== "start";
  // Not `disabled`, which would lose the keyboard focus. The service starts
  // one relay at a time.
  const mustWait = String(page.starting || Boolean(page.all.starting));
  start.setAttribute("aria-disabled", mustWait);
  const chooseFirst = byId<HTMLAnchorElement>("start-choose");
  chooseFirst.hidden = offer !== "choose";

  const checkbox = byId<HTMLInputElement>("no-new-tasks");
  // Without a running relay there is nothing to finish and nothing to stop.
  // While a stop waits for its task the switch cannot change anything.
  checkbox.disabled =
    page.state.mode === "Paused" || !relayRunning(page.state) || Boolean(page.state.after_task);
  checkbox.checked = page.state.mode === "Draining";

  // The way back from a stop that waits for its task.
  const keep = byId<HTMLButtonElement>("btn-keep");
  keep.hidden = !page.state.after_task || Boolean(page.state.taken_away);

  const session = byId<HTMLButtonElement>("btn-session");
  session.disabled = !relayRunning(page.state);
  // Also what a screen reader says after the button's name.
  session.title = session.disabled
    ? "You can open it while the relay runs."
    : "See live what the AI does. Watching changes nothing.";

  const stop = byId<HTMLButtonElement>("btn-stop");
  // A quit that waits stops the relay too, and stopping it now would quit.
  stop.disabled = !relayRunning(page.state) || page.state.after_task === "Quit";
  const choose = byId<HTMLAnchorElement>("choose-hive-link");
  choose.textContent = relayRunning(page.state) ? "Choose another" : "Choose a hive";
  renderStop();
  renderQuit();

  const action = byId<HTMLAnchorElement>("attention-action");
  const reason = page.state.mode === "NeedsAttention" ? page.state.reason : null;
  action.hidden = true;
  action.removeAttribute("aria-disabled");
  // The other attention reasons navigate; the resume action runs a command,
  // so any handler a previous state left must not stay.
  action.onclick = null;
  const step = firstStep(page.state);
  if (step) {
    action.href = step.href;
    action.textContent = step.words;
    action.hidden = false;
  } else if (reason?.LendingPausedAfterRestart) {
    // The one action that resumes a lending a restart paused: a Start of
    // every relay that ran until then, with the setup checks it runs.
    action.href = "#";
    action.textContent = "Start again";
    action.setAttribute("aria-disabled", mustWait);
    action.onclick = (event) => {
      event.preventDefault();
      if (action.getAttribute("aria-disabled") !== "true") void resumeLending();
    };
    action.hidden = false;
  }

  // The card stands in for the banner when the start is the hive's own relay's.
  // It takes the keyboard focus with it, on its title: Enter pressed once more
  // must not cancel the start.
  const banner = byId("state");
  banner.hidden = ownRelayStarts(page.state);
  showSlowStart(page.all);
  // It is about no single relay, so not on the page of one.
  const nowStarting = page.starting || Boolean(page.all.starting);
  showNotStarted(page.relay === null ? page.all : null, nowStarting);
  renderAll();
  if (banner.hidden && !byId("all-relays").checkVisibility() && banner.contains(focused)) {
    const title = byId("slow-start-title");
    title.tabIndex = -1;
    title.focus();
  }
  // One of these controls had the keyboard focus and is gone, or cannot be
  // used because the relay stopped. The focus moves on instead of being lost.
  // While a relay runs, a control that is still there keeps it.
  const had = [action, button, start, chooseFirst, checkbox, keep, session, stop].find(
    (el) => el === focused,
  );
  const lost = had?.hidden || (had?.matches(":disabled") && !relayRunning(page.state));
  if (lost && !banner.hidden) nextControl().focus();

  // The outcome of a start is said once it is known.
  if (page.starting) return;
  const said =
    several() && page.relay === null ? announceAll() : announcement(page.shown, page.state);
  if (said !== null) byId("announce").textContent = said;
  page.shown = page.state;
}

const followWork = recentWork(byId("recent-work"), byId("recent-heading"), byId("recent-said"));

const failedLabel = () => allRowsNow().find((row) => row.name === page.failed?.relay)?.label;

export function receive(next: SimpleState): void {
  byId("connection-error").textContent = "";
  const restart = byId<HTMLButtonElement>("btn-restart-service");
  restart.hidden = true;
  restart.disabled = false;
  const before = failedLabel();
  page.all = withToolName(next);
  // What failed is no longer news once the relay does something else.
  if (page.failed && failedLabel() !== before) showError("");
  page.receivedAt = Date.now();
  choose();
  render();
  followWork(page.all);
}

function showDisconnected(message: string): void {
  showInBanner("disconnected", "Not connected");
  showInSidebar("disconnected", "Not connected", "");
  document.title = "Forager — Not connected";
  byId("connection-error").textContent = message;
  byId<HTMLButtonElement>("btn-restart-service").hidden = false;
  renderQuit();
}

// The service connection was lost: what was shown is no longer known, so it
// is cleared, the controls are disabled and the running time stops counting.
// The next state from the service brings the page back.
function disconnect(): void {
  const focused = document.activeElement;
  if (page.state === null && byId("state").dataset.kind === "disconnected") {
    // Still disconnected, signalled again every second. A restart ask that
    // resolved without the service coming back (it died again before
    // watch_state reconnected) must not leave the recovery action disabled.
    byId<HTMLButtonElement>("btn-restart-service").disabled = false;
    return;
  }
  page.state = null;
  page.all = null;
  page.relay = null;
  page.joined = null;
  page.shown = null;
  saidOf.clear();
  followWork(null);
  renderAll();
  renderBeside();
  byId("details").replaceChildren();
  for (const value of document.querySelectorAll("dd[data-field]")) value.textContent = "—";
  for (const id of ["details-card", "task", "usage", "tool-card", "agy-sign-in"])
    byId(id).hidden = true;
  byId("choose-hive-link").textContent = "Choose a hive";
  const start = byId("btn-start");
  start.hidden = true;
  byId("start-choose").hidden = true;
  byId("btn-pause").hidden = false;
  byId("state").hidden = false;
  showSlowStart(null);
  byId("why").textContent = "";
  byId("attention-action").hidden = true;
  const button = byId<HTMLButtonElement>("btn-pause");
  button.textContent = "Pause";
  button.disabled = true;
  button.classList.remove("btn-primary");
  const checkbox = byId<HTMLInputElement>("no-new-tasks");
  checkbox.checked = false;
  checkbox.disabled = true;
  byId<HTMLButtonElement>("btn-stop").disabled = true;
  byId<HTMLButtonElement>("btn-session").disabled = true;
  byId("btn-keep").hidden = true;
  showDisconnected(
    "Forager lost its connection to the background service and is trying to start it again. This window updates again when the service is back.",
  );
  if (focused === start) byId("btn-restart-service").focus();
}

// The disconnected state's recovery action: ask the window process to
// start the background service again. The next state it then sends hides
// the button again; a failure re-enables it for another try.
async function restartService(): Promise<void> {
  const button = byId<HTMLButtonElement>("btn-restart-service");
  button.disabled = true;
  showError("");
  try {
    await invoke<void>("restart_service");
  } catch (err) {
    button.disabled = false;
    showError(`Forager could not restart the background service: ${err}`);
  }
}

export async function send(
  command: string,
  args?: Record<string, unknown>,
  failed = "Forager could not do that",
): Promise<void> {
  showError("");
  byId("saved").textContent = "";
  try {
    const next = await invoke<SimpleState>(command, args);
    if (command === "start_contributing") page.starting = false;
    receive(next);
  } catch (err) {
    // A command that failed may have changed the state too: a failed start
    // leaves its reason there. Show that state first, so a failure the
    // reason line already tells is not told again below.
    const now = await invoke<SimpleState>("get_state").catch(() => null);
    if (command === "start_contributing") page.starting = false;
    if (now) receive(now);
    else render();
    // A relay in the list shows its own reason, not that of the hive's own.
    const name = args?.relay as string | undefined;
    const joined = page.joined ?? [];
    const about =
      page.all && name && names().includes(name) ? viewOf(page.all, name, joined) : page.state;
    const text = failureText(err, about);
    // A cancelled start is no failure: the line that announces a change says
    // it, not the alert.
    const cancelled = text !== null && startCancelled(err);
    if (cancelled) byId("announce").textContent = text;
    // What was asked without a name was for the hive's own relay, but for what
    // is asked of all of them.
    const all = command === "keep_contributing" || command === "quit" || Boolean(args?.resume);
    const relay = name ?? (all ? null : (page.all?.hive?.hive_name ?? null));
    showError(text === null || cancelled ? "" : startFailure(failed, err), relay);
    if (page.failed) showFailed();
    // The button may be far below it.
    else if (byId("error").textContent) byId("error").scrollIntoView({ block: "nearest" });
  }
}

// Start the hive's own relay with what is saved for it, as Start on the Choose
// a hive page does. One press gives one start.
export async function startContributing(name = page.relay): Promise<void> {
  if (page.starting || page.all?.starting) return;
  page.starting = true;
  page.startOf = name;
  // So that the outcome is said also when it is the same as before.
  page.shown = null;
  render();
  byId("announce").textContent = STARTING;
  // The hive's own relay is the one started without a name.
  const named = name !== null && name !== page.all?.hive?.hive_name;
  // Among several the message says which one.
  const failed =
    name !== null && page.relay === null
      ? `Could not start ${shownName(name, knownNames(page.all?.hive?.hive_name))}`
      : "Could not start";
  await send("start_contributing", named ? { relay: name } : undefined, failed);
}

document.addEventListener("DOMContentLoaded", async () => {
  byId("btn-pause").addEventListener("click", () => {
    void send(page.state?.mode === "Paused" ? "resume" : "pause", ofRelay());
  });
  byId("btn-start").addEventListener("click", () => void startContributing());
  byId("btn-copy").addEventListener("click", () => void copyCommand());
  byId("btn-session").addEventListener("click", () => void openSession());
  byId("btn-restart-service").addEventListener("click", () => {
    void restartService();
  });
  // On the page of one of several relays it is for that one, the hive's own too.
  for (const id of ["btn-keep", "btn-keep-all"])
    byId(id).addEventListener("click", () => {
      void send("keep_contributing", page.relay === null ? undefined : { relay: page.relay });
    });
  byId("task-link").addEventListener("click", (event) => void openTask(event));
  const checkbox = byId<HTMLInputElement>("no-new-tasks");
  checkbox.addEventListener("change", async () => {
    if (several() && page.relay === null) {
      await allNoNewTasks(checkbox.checked);
      return render();
    }
    await send("set_no_new_tasks", { enabled: checkbox.checked, ...ofRelay() });
    checkbox.checked = page.state?.mode === "Draining";
  });
  wireDialogs();
  window.addEventListener("hashchange", () => {
    openQuitAtHash();
    const before = page.relay;
    choose();
    render();
    if (page.relay !== before) {
      document.querySelector(".main")!.scrollTop = 0;
      byId("page-title").focus();
    }
  });
  openQuitAtHash();

  try {
    await listen<SimpleState>("forager://state", receive);
    await listen<null>("forager://disconnected", disconnect);
  } catch (err) {
    showDisconnected(`Forager could not subscribe to background service updates: ${err}`);
    return;
  }
  // First, so that the page does not change its shape at once. One that is slow
  // is shown when it comes.
  const asked = askJoined();
  await Promise.race([asked, new Promise((resolve) => setTimeout(resolve, 2000))]);
  // A relay added or removed in another tab or with hivectl.
  window.addEventListener("focus", () => void askJoined());
  try {
    const initial = await invoke<SimpleState>("get_state");
    if (!page.state) receive(initial);
  } catch (err) {
    if (!page.state) showDisconnected(`Forager's background service is not answering: ${err}`);
  }
  // Said last, so that a screen reader hears it, and no other relay's page clears it.
  byId("saved").textContent = takeSaved();
  // Keep the running time current; the service sends a state only on change.
  setInterval(() => {
    renderDetails();
    renderBeside();
    if (several() && page.relay === null) showRows();
  }, 15_000);
});
