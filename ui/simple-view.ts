// Simple View: while a task runs, its hive, repository, issue or pull
// request, and running time; Forager's state in words, colour and
// shape; Pause and "No new tasks".

import { signInCommand } from "./ai-tool.ts";
import {
  KIND_ICON,
  announcement,
  besideLines,
  fields,
  firstStep,
  modelText,
  ownRelayStarts,
  pauseControl,
  quitProblem,
  relayRunning,
  sidebarKind,
  sidebarLabel,
  startOffer,
  taskRunning,
  whyLine,
  windowTitle,
  withToolName,
  taskOnGitHub,
  taskText,
  tasksText,
} from "./simple-view-model.ts";
import type { Field, SimpleState, StatusKind } from "./simple-view-model.ts";
import { failureText, quitBlocked, startCancelled, startFailure, works } from "./relay-status.ts";
import { linkToGitHub, relayAddress, relayInAddress, relayList, relayMenu } from "./all-relays.ts";
import type { RowAction } from "./all-relays.ts";
import { copyOf, shownName } from "./relay-copies.ts";
import { limitsCard } from "./relay-settings-model.ts";
import type { JoinedHive } from "./hive-choice.ts";
import {
  allRows,
  relayNames,
  stopAllText,
  stopQuestion,
  viewOf,
  whyRelay,
} from "./several-relays.ts";
import type { AllState } from "./several-relays.ts";
import { recentWork } from "./recent-work.ts";
import { slowStartCard } from "./slow-start.ts";
import { invoke, listen } from "./tauri.ts";

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

// Where the keyboard focus goes when the control that had it goes: to what
// can be done next.
const nextControl = (): HTMLElement =>
  ["attention-action", "btn-start", "start-choose", "btn-pause"]
    .map((id) => byId<HTMLButtonElement>(id))
    .find((control) => !control.hidden && !control.disabled) ?? byId("choose-hive-link");

const showSlowStart = slowStartCard(nextControl);

// What the page shows: with more than one relay, the one it is about.
let state: SimpleState | null = null;
// The state as the service sent it.
let all: AllState | null = null;
// The relay the page is about while more than one runs: null for all of them.
let relay: string | null = null;
// What hivectl says about each relay, asked for once a named one is shown.
let joined: JoinedHive[] | null = null;
let shown: SimpleState | null = null;
// When the state arrived, so the running time counts on between snapshots.
let receivedAt = Date.now();
// Whether a start pressed on this page has no answer yet.
let starting = false;
// The relay that press was for, while more than one runs.
let startOf: string | null = null;

const STARTING = "Starting the relay. This can take a minute.";

// The rows shown in the Details card. Every other row of `fields` has its own
// place on the page, an element with the row's key in `data-field`.
const IN_DETAILS: Field["key"][] = ["role", "isolation", "quota"];

function renderDetails(): void {
  if (!state) return;
  const since = Math.floor((Date.now() - receivedAt) / 1000);
  const list = byId<HTMLDListElement>("details");
  const all = fields(state, since);
  const rows = all.filter((row) => IN_DETAILS.includes(row.key));
  if (list.childElementCount !== rows.length * 2) {
    list.replaceChildren(
      ...rows.flatMap((row) => {
        const term = document.createElement("dt");
        term.textContent = row.label;
        const value = document.createElement("dd");
        value.dataset.field = row.key;
        return [term, value];
      }),
    );
  }
  for (const row of all) {
    const value = document.querySelector<HTMLElement>(`dd[data-field="${row.key}"]`);
    if (value && value.textContent !== row.value) value.textContent = row.value;
  }
}

// The state in words, colour and shape: in the banner. `busy` puts the turning
// ring in the place of the kind's drawing.
function showInBanner(kind: StatusKind, label: string, busy = false): void {
  byId("state").dataset.kind = kind;
  byId("state-icon").setAttribute("d", KIND_ICON[kind].banner);
  byId("state-icon").parentElement?.toggleAttribute("hidden", busy);
  byId("state-busy").hidden = !busy;
  byId("state-label").textContent = label;
}

// The same at the foot of the sidebar.
function showInSidebar(kind: StatusKind, label: string, hive: string): void {
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = label;
  byId("sidebar-hive").textContent = hive;
}

// The task in the banner: a link to it on GitHub, or plain text when the hive
// sent something else. The link stays the same element, so it keeps the
// keyboard focus when a new state arrives.
function renderTask(): void {
  const task = state?.task ?? null;
  byId("task").hidden = task === null;
  const link = byId<HTMLAnchorElement>("task-link");
  const found = task && taskOnGitHub(task);
  if (!task || !found) {
    link.removeAttribute("href");
    link.removeAttribute("aria-label");
    return;
  }
  link.href = found.address;
  link.setAttribute(
    "aria-label",
    `${found.repository} ${taskText(task)} on GitHub, opens in your browser`,
  );
}

// What runs beside the task, or without one, below it in the banner. Only the
// time changes while the same runs, so that a link keeps the keyboard focus.
let besideShown = "";
function renderBeside(): void {
  const lines = state ? besideLines(state, Math.floor((Date.now() - receivedAt) / 1000)) : [];
  const next = JSON.stringify(lines.map(({ words, name }) => [words, name]));
  if (next !== besideShown) {
    besideShown = next;
    byId("beside").replaceChildren(
      ...lines.map(({ words, name, link }) => {
        const box = document.createElement("div");
        const what = document.createElement("p");
        what.className = "status-banner-detail";
        what.append(words);
        if (name) what.append(" ", linkToGitHub(name, link, openTask));
        const time = document.createElement("p");
        time.className = "status-banner-note";
        box.append(what, time);
        return box;
      }),
    );
  }
  const times = document.querySelectorAll("#beside .status-banner-note");
  lines.forEach(({ time }, index) => {
    if (times[index].textContent !== time) times[index].textContent = time;
  });
}

// Open the task in the browser. The app checks and builds the address itself.
async function openTask(event: Event, task = state?.task && taskOnGitHub(state.task)) {
  const found = task;
  if (!found) return;
  event.preventDefault();
  byId("error").textContent = "";
  const { repository, number, address } = found;
  try {
    await invoke("open_on_github", { repository, number });
  } catch (err) {
    console.error("Failed to open the task:", err);
    byId("error").textContent =
      `Forager could not open your browser. The task is at this address: ${address}`;
  }
}

// The usage card. It is there only once the service has measured the quota.
function renderUsage(): void {
  const quota = state?.quota ?? null;
  byId("usage").hidden = quota === null;
  if (!quota) return;
  byId("usage-title").textContent = `${quota.tool} usage`;
  byId("usage-value").textContent = `${quota.percent_remaining}% left`;
  const bar = byId<HTMLMeterElement>("usage-bar");
  // The bar fills with what is used, and changes colour past the reserve.
  bar.high = 100 - quota.reserve_percent;
  bar.value = 100 - quota.percent_remaining;
  byId("usage-meter").style.setProperty("--reserve", `${quota.reserve_percent}%`);
  byId("usage-note").textContent = several()
    ? `The relays with this AI tool share it. Each stops taking tasks when ${quota.reserve_percent}% is left.`
    : `Forager stops taking tasks when ${quota.reserve_percent}% is left, so the rest stays yours.`;
}

// How to sign in to agy, while the relay waits for that.
function renderAgySignIn(): void {
  const signedOut = Boolean(state?.reason?.AgyNotSignedIn);
  const waits =
    (signedOut || Boolean(state?.reason?.AgySignInNeeded)) && state?.relay && state.hive;
  const card = byId("agy-sign-in");
  // Not said again to someone who has the card open: only a new wait clears it.
  if (card.hidden && waits) byId("copy-status").textContent = "";
  card.hidden = !waits;
  if (!waits || !state?.relay || !state.hive) return;
  byId("agy-after-sign-in").hidden = !signedOut;
  byId("agy-maybe-signed-in").hidden = signedOut;
  byId("agy-command").textContent = signInCommand(state.hive.hive_name, state.relay.isolation);
}

// Start the relays again that ran until a restart.
async function resumeLending(): Promise<void> {
  if (starting) return;
  starting = true;
  // Not for the relay that was started from the list before.
  startOf = relay;
  // So that the outcome is said also when it is the same as before.
  shown = null;
  render();
  byId("announce").textContent = STARTING;
  await send("start_contributing", { resume: true }, "Could not start");
}

// Copy the command, or select it where the clipboard cannot be written.
async function copyCommand(): Promise<void> {
  const command = byId("agy-command");
  try {
    await navigator.clipboard.writeText(command.textContent ?? "");
    byId("copy-status").textContent = "Copied.";
  } catch {
    window.getSelection()?.selectAllChildren(command);
    byId("copy-status").textContent = "The command is selected: press Ctrl+C to copy it.";
  }
}

// The AI tool card: the tool the quota was measured for, and the model and
// effort the running relay was started with or, without one, the saved ones.
function renderTool(): void {
  const model = state ? modelText(state) : null;
  const tasks = state ? tasksText(state) : null;
  // A named relay can have another tool than the hive, so it is named always.
  const named = relay !== null && relay !== all?.hive?.hive_name && state?.tool !== undefined;
  byId("tool-card").hidden = !named && !state?.quota && model === null && tasks === null;
  byId("model-line").textContent = model ?? "";
  byId("tasks-line").hidden = tasks === null;
  byId("tasks-line").textContent = tasks ?? "";
}

// Which relay the stop dialog asks about: null for all of them.
let stopping: string | null = null;

// The stop dialog's choices: with a task running, finish it first or hand
// it back now; with none there is nothing to choose, so one Stop. They
// follow the state, so a dialog left open stays true.
function renderStop(): void {
  if (stopping !== null && !relayNames(all).includes(stopping)) {
    // The relay it asks about ended, or the hive's own is the only one left.
    if (stopping !== all?.hive?.hive_name) byId<HTMLDialogElement>("stop-dialog").close();
    stopping = null;
  }
  const tasks = several()
    ? allRowsNow().filter((row) => row.busy && (stopping === null || row.name === stopping)).length
    : Number(state !== null && works(state));
  const running = tasks > 0;
  const words = stopQuestion(stopping, tasks, !several());
  byId("stop-heading").textContent = words.heading;
  byId("stop-what").textContent = words.what;
  byId("stop-task-note").textContent = words.note;
  byId("stop-finish").textContent = words.finish;
  byId("stop-hand-back").textContent = words.handBack;
  byId("stop-task-note").hidden = !running;
  byId("stop-finish").hidden = !running;
  byId("stop-hand-back").hidden = !running;
  byId("stop-now").hidden = running;
}

// Why the last try to quit Forager failed, until the dialog is opened again.
let quitFailure: string | null = null;
let quitting = false;

// The quit dialog follows the state too, a lost connection included. Quitting
// anyway is offered once Forager cannot quit as asked.
function renderQuit(): void {
  const running = all !== null && taskRunning(all);
  const waiting = all?.after_task === "Quit";
  const lost = byId("state").dataset.kind === "disconnected";
  const problem =
    quitFailure ??
    (all === null
      ? lost
        ? "it cannot reach its background service, which stops the relay"
        : null
      : quitBlocked(all)
        ? "a relay did not stop"
        : null);
  byId("quit-task-note").hidden = !running;
  byId("quit-finish").hidden = !running || waiting;
  byId("quit-hand-back").hidden = !running;
  byId("quit-now").hidden = running || all === null;
  byId("quit-anyway").hidden = problem === null;
  byId("quit-problem").textContent = problem === null ? "" : quitProblem(problem, all);
  byId("quit-busy").textContent = quitting ? "Stopping the relay. This can take a minute." : "";
  for (const button of byId("quit").querySelectorAll("button")) button.disabled = quitting;
}

function openQuit(): void {
  if (!quitting) quitFailure = null;
  renderQuit();
  const dialog = byId<HTMLDialogElement>("quit");
  if (!dialog.open) dialog.showModal();
}

// "Quit Forager" on the other pages and in the tray menu opens this page at
// #quit. The hash goes at once, so that the next time is a change again.
function openQuitAtHash(): void {
  if (window.location.hash !== "#quit") return;
  // Back to the relay it was about.
  const before = relay === null ? "" : relayAddress(relay);
  history.replaceState(null, "", window.location.pathname + before);
  byId<HTMLDialogElement>("stop-dialog").close();
  openQuit();
}

// Quit Forager. When it works at once, the app closes this window. When a task
// is finished first, the page says so. When it fails, the dialog says why.
async function quitForager(finishFirst: boolean, anyway: boolean): Promise<void> {
  quitting = true;
  quitFailure = null;
  renderQuit();
  try {
    const next = await invoke<SimpleState>("quit_forager", { finishFirst, anyway });
    if (next.after_task !== "Quit") return;
    quitting = false;
    byId<HTMLDialogElement>("quit").close();
    receive(next);
  } catch (err) {
    quitting = false;
    quitFailure = String(err);
    const now = await invoke<SimpleState>("get_state").catch(() => null);
    if (now) receive(now);
    renderQuit();
    byId("quit-cancel").focus();
  }
}

const several = (): boolean => relayNames(all).length > 0;

const showRows = relayList(
  byId("relay-rows"),
  (action, name) => actOn(action, name),
  (event, task) => void openTask(event, task),
);
const showMenu = relayMenu(document.querySelector<HTMLElement>('.nav-item[title="Status"]')!);

const allRowsNow = () =>
  all ? allRows(all, Math.floor((Date.now() - receivedAt) / 1000), starting ? startOf : null) : [];

// While more than one relay runs the page has a part for all of them, and one
// for each: what the address names. Everything about one relay is as it is when
// that relay is the only one.
function renderAll(): void {
  const names = relayNames(all);
  const rows = allRowsNow();
  const focused = document.activeElement;
  const overview = names.length > 0 && relay === null;
  byId("page-title").textContent =
    names.length === 0 ? "Status" : relay === null ? "All relays" : shownName(relay);
  const add = byId("add-relay");
  add.hidden = !overview;
  // To take a stop back is the one thing to do while it waits.
  add.classList.toggle("btn-primary", !all?.after_task);
  byId("btn-session").hidden = overview;
  byId("all-relays").hidden = !overview;
  if (overview) byId("state").hidden = true;
  byId("stat-row").hidden = overview;
  byId("no-new-tasks-row").hidden = overview;
  byId("recent-section").hidden = relay !== null;
  renderSettings(overview);
  if (overview) byId("details-card").hidden = true;
  if (overview) byId("agy-sign-in").hidden = true;
  if (relay !== null) byId("usage").hidden = true;

  const keep = byId("btn-keep-all");
  keep.hidden = !overview || !all?.after_task;
  keep.classList.add("btn-primary");
  const stop = byId<HTMLButtonElement>("btn-stop");
  byId("stop-label").textContent = relay === null ? "Stop contributing" : "Stop this relay";
  stop.textContent = overview ? "Stop all" : relay === null ? "Stop contributing" : "Stop";
  byId("stop-hint").textContent = overview
    ? stopAllText(all!)
    : relay === null
      ? "Stop the relay and take no more tasks. Forager stays open."
      : "The other relays keep going.";
  if (overview) stop.disabled = all?.after_task === "Quit" || rows.every((row) => !row.stop);

  showRows(overview ? rows : []);
  showMenu(rows, relay);
  // What had the keyboard focus belongs to the part that is gone.
  const now = document.activeElement;
  if (focused !== document.body && (now === document.body || !now?.checkVisibility()))
    byId("page-title").focus();
}

// The way to the settings of the relay shown, and its limits.
function renderSettings(overview: boolean): void {
  const name = relay ?? all?.hive?.hive_name ?? null;
  const link = byId<HTMLAnchorElement>("settings-link");
  link.hidden = overview || name === null;
  // A copy has the settings of its relay.
  if (name !== null) link.href = `relay-settings.html#${encodeURIComponent(copyOf(name).relay)}`;
  const short = overview || name === null ? "" : (all?.copies_short?.[name.toLowerCase()] ?? "");
  byId("copies-short").hidden = short === "";
  byId("copies-short").textContent = short;
  const limits = all && name !== null && !overview ? limitsCard(all, name) : null;
  byId("limits-card").hidden = limits === null;
  byId("limits-memory").textContent = limits?.memory ?? "";
  byId("limits-cpus").textContent = limits?.cpus ?? "";
  byId("limits-next").textContent = limits?.next ?? "";
}

// Show the relay the address names, or all of them when it names none that
// runs. A new part of the page begins at its title.
function choose(): void {
  if (!all) return;
  const names = relayNames(all);
  const asked = relayInAddress();
  const before = relay;
  relay = asked !== null && names.includes(asked) ? asked : null;
  if (before !== relay) shown = null;
  // An error is about the relay that was shown.
  if (before !== relay) byId("error").textContent = "";
  const own = all.hive?.hive_name;
  state = names.length === 0 || !own ? all : viewOf(all, relay ?? own, joined ?? []);
  if (relay !== null && relay !== own && joined === null) void askJoined();
}

// Which AI tool a named relay has is hivectl's to say.
async function askJoined(): Promise<void> {
  joined = [];
  joined = await invoke<JoinedHive[]>("joined_hives").catch(() => []);
  choose();
  render();
}

// A button of the list of all relays.
function actOn(action: RowAction, name: string): void {
  if (action === "stop") askStop(name);
  else if (action === "start") void startContributing(name);
  else if (action === "dismiss") void send("dismiss_relay", { relay: name });
  else void send(action, forRelay(name));
}

function askStop(name: string | null): void {
  stopping = name;
  renderStop();
  byId<HTMLDialogElement>("stop-dialog").showModal();
}

// The relay a command of this page is for. The hive's own relay has no name to
// a command when it is the only one.
const ofRelay = () => forRelay(relay);

// The service knows the hive's own relay as the one without a name.
function forRelay(name: string | null): { relay?: string } {
  return name === null || name === all?.hive?.hive_name ? {} : { relay: name };
}

function render(): void {
  if (!state || !all) return;
  const running = works(state);
  // A start pressed here is on its way before the service's state says so.
  const begins = starting && !relayRunning(state) && (startOf ?? relay) === relay;
  const kind = begins ? "working" : sidebarKind(state, running);
  const label = begins && !ownRelayStarts(state) ? "Starting…" : sidebarLabel(state);
  showInBanner(kind, label, begins);
  if (several()) {
    const foot = sidebarLabel(all);
    showInSidebar(sidebarKind(all, running), foot, all.hive?.hive_name ?? "");
    document.title = windowTitle(
      state.mode,
      relay === null ? foot : `${shownName(relay)}: ${label}`,
    );
  } else {
    showInSidebar(kind, label, state.hive?.hive_name ?? "");
    document.title = windowTitle(state.mode, label);
  }

  renderDetails();
  byId("details-card").hidden = false;
  renderTask();
  renderBeside();
  renderUsage();
  renderTool();
  renderAgySignIn();
  // The container has the name of the relay shown.
  if (relay !== null && state.relay)
    byId("agy-command").textContent = signInCommand(relay, state.relay.isolation);
  // While a start is on its way, why nothing ran before it is not news.
  byId("why").textContent = begins ? STARTING : relay === null ? whyLine(state) : whyRelay(state);

  const pause = pauseControl(state);
  const button = byId<HTMLButtonElement>("btn-pause");
  // Read before anything is disabled: a disabled control does not keep the
  // keyboard focus.
  const focused = document.activeElement;
  button.textContent = pause.label;
  button.disabled = pause.disabled;
  // Resume is the one thing to do while paused.
  button.classList.toggle("btn-primary", pause.label === "Resume");
  const offer = startOffer(state);
  button.hidden = offer !== null;
  const start = byId<HTMLButtonElement>("btn-start");
  start.hidden = offer !== "start";
  // Not `disabled`, which would lose the keyboard focus. The service starts
  // one relay at a time.
  const mustWait = String(starting || Boolean(state.starting));
  start.setAttribute("aria-disabled", mustWait);
  const chooseFirst = byId<HTMLAnchorElement>("start-choose");
  chooseFirst.hidden = offer !== "choose";

  const checkbox = byId<HTMLInputElement>("no-new-tasks");
  // Without a running relay there is nothing to finish and nothing to stop.
  // While a stop waits for its task the switch cannot change anything.
  checkbox.disabled = state.mode === "Paused" || !relayRunning(state) || Boolean(state.after_task);
  checkbox.checked = state.mode === "Draining";

  // The way back from a stop that waits for its task.
  const keep = byId<HTMLButtonElement>("btn-keep");
  keep.hidden = !state.after_task;

  const session = byId<HTMLButtonElement>("btn-session");
  session.disabled = !relayRunning(state);
  // Also what a screen reader says after the button's name.
  session.title = session.disabled
    ? "You can open it while the relay runs."
    : "See live what the AI does. Watching changes nothing.";

  const stop = byId<HTMLButtonElement>("btn-stop");
  // A quit that waits stops the relay too, and stopping it now would quit.
  stop.disabled = !relayRunning(state) || state.after_task === "Quit";
  const choose = byId<HTMLAnchorElement>("choose-hive-link");
  choose.textContent = relayRunning(state) ? "Choose another" : "Choose a hive";
  renderStop();
  renderQuit();

  const action = byId<HTMLAnchorElement>("attention-action");
  const reason = state.mode === "NeedsAttention" ? state.reason : null;
  action.hidden = true;
  action.removeAttribute("aria-disabled");
  // The other attention reasons navigate; the resume action runs a command,
  // so any handler a previous state left must not stay.
  action.onclick = null;
  const step = firstStep(state);
  if (step) {
    action.href = step.href;
    action.textContent = step.words;
    action.hidden = false;
  } else if (reason?.LendingPausedAfterRestart) {
    // The one action that resumes a lending a restart paused: a Start of
    // every relay that ran until then, with the setup checks it runs.
    action.href = "#";
    action.textContent = "Resume lending";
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
  banner.hidden = ownRelayStarts(state);
  showSlowStart(all);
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
  const lost = had?.hidden || (had?.matches(":disabled") && !relayRunning(state));
  if (lost && !banner.hidden) nextControl().focus();

  // The outcome of a start is said once it is known.
  if (starting) return;
  const said = several() && relay === null ? announceAll() : announcement(shown, state);
  if (said !== null) byId("announce").textContent = said;
  shown = state;
}

// What each relay did when the list of all was last said.
const saidOf = new Map<string, string>();

// What changed in the list of all relays, for a screen reader: only what a
// relay does, not how long it has done it.
function announceAll(): string | null {
  const news = allRowsNow().flatMap((row) => {
    const now = [row.label, row.detail].filter(Boolean).join(". ");
    const before = saidOf.get(row.name);
    saidOf.set(row.name, now);
    return before === now ? [] : [`${row.shown}: ${now}.`.replace("..", ".")];
  });
  return news.length === 0 ? null : news.join(" ");
}

const followWork = recentWork(byId("recent-work"), byId("recent-heading"), byId("recent-said"));

function receive(next: SimpleState): void {
  byId("connection-error").textContent = "";
  const restart = byId<HTMLButtonElement>("btn-restart-service");
  restart.hidden = true;
  restart.disabled = false;
  all = withToolName(next);
  receivedAt = Date.now();
  choose();
  render();
  followWork(all);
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
  if (state === null && byId("state").dataset.kind === "disconnected") {
    // Still disconnected, signalled again every second. A restart ask that
    // resolved without the service coming back (it died again before
    // watch_state reconnected) must not leave the recovery action disabled.
    byId<HTMLButtonElement>("btn-restart-service").disabled = false;
    return;
  }
  state = null;
  all = null;
  relay = null;
  joined = null;
  shown = null;
  saidOf.clear();
  followWork(null);
  renderAll();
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
  byId("error").textContent = "";
  try {
    await invoke<void>("restart_service");
  } catch (err) {
    button.disabled = false;
    byId("error").textContent = `Forager could not restart the background service: ${err}`;
  }
}

// Open the window with the session of the relay shown.
async function openSession(): Promise<void> {
  byId("error").textContent = "";
  try {
    await invoke("open_session", relay === null ? {} : { relay });
  } catch (err) {
    byId("error").textContent = `Forager could not open the session: ${err}`;
  }
}

async function send(
  command: string,
  args?: Record<string, unknown>,
  failed = "Forager could not do that",
): Promise<void> {
  byId("error").textContent = "";
  try {
    const next = await invoke<SimpleState>(command, args);
    if (command === "start_contributing") starting = false;
    receive(next);
  } catch (err) {
    // A command that failed may have changed the state too: a failed start
    // leaves its reason there. Show that state first, so a failure the
    // reason line already tells is not told again below.
    const now = await invoke<SimpleState>("get_state").catch(() => null);
    if (command === "start_contributing") starting = false;
    if (now) receive(now);
    else render();
    const text = failureText(err, state);
    // A cancelled start is no failure: the line that announces a change says
    // it, not the alert.
    const cancelled = text !== null && startCancelled(text);
    if (cancelled) byId("announce").textContent = text;
    byId("error").textContent = text === null || cancelled ? "" : startFailure(failed, text);
  }
}

// Start the hive's own relay with what is saved for it, as Start on the Choose
// a hive page does. One press gives one start.
async function startContributing(name = relay): Promise<void> {
  if (starting || all?.starting) return;
  starting = true;
  startOf = name;
  // So that the outcome is said also when it is the same as before.
  shown = null;
  render();
  byId("announce").textContent = STARTING;
  // The hive's own relay is the one started without a name.
  const named = name !== null && name !== all?.hive?.hive_name;
  await send("start_contributing", named ? { relay: name } : undefined, "Could not start");
}

document.addEventListener("DOMContentLoaded", async () => {
  byId("btn-pause").addEventListener("click", () => {
    void send(state?.mode === "Paused" ? "resume" : "pause", ofRelay());
  });
  byId("btn-start").addEventListener("click", () => void startContributing());
  byId("btn-copy").addEventListener("click", () => void copyCommand());
  byId("btn-session").addEventListener("click", () => void openSession());
  byId("btn-restart-service").addEventListener("click", () => {
    void restartService();
  });
  for (const id of ["btn-keep", "btn-keep-all"])
    byId(id).addEventListener("click", () => void send("keep_contributing"));
  byId("task-link").addEventListener("click", (event) => void openTask(event));
  const checkbox = byId<HTMLInputElement>("no-new-tasks");
  checkbox.addEventListener("change", async () => {
    await send("set_no_new_tasks", { enabled: checkbox.checked, ...ofRelay() });
    checkbox.checked = state?.mode === "Draining";
  });
  // Stop asks first. The dialog is modal: the browser keeps the keyboard
  // inside it, Escape cancels it, and closing it returns to the button.
  const stopDialog = byId<HTMLDialogElement>("stop-dialog");
  byId("btn-stop").addEventListener("click", () => askStop(relay));
  byId("stop-cancel").addEventListener("click", () => stopDialog.close());
  // The list may have been made again behind it, with the button that opened it.
  stopDialog.addEventListener("close", () => {
    if (document.activeElement?.checkVisibility() && document.activeElement !== document.body)
      return;
    const stop = [...document.querySelectorAll<HTMLElement>("#relay-rows li")]
      .find((item) => item.dataset.relay === stopping)
      ?.querySelector<HTMLElement>('[data-control="stop"]');
    (stop ?? byId("page-title")).focus();
  });
  const stop = (finishFirst: boolean) => () => {
    stopDialog.close();
    void send("quit", { finishFirst, ...(stopping === null ? {} : { relay: stopping }) });
  };
  byId("stop-finish").addEventListener("click", stop(true));
  byId("stop-hand-back").addEventListener("click", stop(false));
  // Nothing to finish or hand back: the service stops the relay at once.
  byId("stop-now").addEventListener("click", stop(false));

  const quitDialog = byId<HTMLDialogElement>("quit");
  // On this page the question needs no page load, which would lose the state.
  byId("link-quit").addEventListener("click", (event) => {
    event.preventDefault();
    openQuit();
  });
  byId("quit-cancel").addEventListener("click", () => quitDialog.close());
  // Escape must not hide a quit under way.
  quitDialog.addEventListener("cancel", (event) => {
    if (quitting) event.preventDefault();
  });
  byId("quit-finish").addEventListener("click", () => void quitForager(true, false));
  byId("quit-hand-back").addEventListener("click", () => void quitForager(false, false));
  byId("quit-now").addEventListener("click", () => void quitForager(false, false));
  byId("quit-anyway").addEventListener("click", () => void quitForager(false, true));
  window.addEventListener("hashchange", () => {
    openQuitAtHash();
    const before = relay;
    choose();
    render();
    if (relay !== before) {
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
  try {
    const initial = await invoke<SimpleState>("get_state");
    if (!state) receive(initial);
  } catch (err) {
    if (!state) showDisconnected(`Forager's background service is not answering: ${err}`);
  }
  // Keep the running time current; the service sends a state only on change.
  setInterval(() => {
    renderDetails();
    renderBeside();
    if (several() && relay === null) showRows(allRowsNow());
  }, 15_000);
});
