// The Status page's two questions: stop contributing, and quit Forager.

import { quitProblem, quitWhat, taskRunning } from "./simple-view-model.ts";
import type { SimpleState } from "./simple-view-model.ts";
import { quitBlocked, works } from "./relay-status.ts";
import { relayAddress } from "./all-relays.ts";
import { knownNames } from "./relay-copies.ts";
import { relayNames, stopQuestion } from "./several-relays.ts";
import { inBrowser, invoke } from "./tauri.ts";
import { byId, several, page } from "./simple-view-cards.ts";
import { allRowsNow } from "./simple-view-relays.ts";
import { receive, send } from "./simple-view.ts";

// Which relay the stop dialog asks about: null for all of them.
let stopping: string | null = null;

// The stop dialog's choices: with a task running, finish it first or hand
// it back now; with none there is nothing to choose, so one Stop. They
// follow the state, so a dialog left open stays true.
export function renderStop(): void {
  if (stopping !== null && !relayNames(page.all).includes(stopping)) {
    // The relay it asks about ended, or the hive's own is the only one left.
    if (stopping !== page.all?.hive?.hive_name) byId<HTMLDialogElement>("stop-dialog").close();
    stopping = null;
  }
  const tasks = several()
    ? allRowsNow().filter((row) => row.busy && (stopping === null || row.name === stopping)).length
    : Number(page.state !== null && works(page.state));
  const running = tasks > 0;
  const words = stopQuestion(stopping, tasks, !several(), knownNames(page.all?.hive?.hive_name));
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

export function askStop(name: string | null): void {
  stopping = name;
  renderStop();
  byId<HTMLDialogElement>("stop-dialog").showModal();
}

// Why the last try to quit Forager failed, until the dialog is opened again.
let quitFailure: string | null = null;
let quitting = false;

// The quit dialog follows the state too, a lost connection included. Quitting
// anyway is offered once Forager cannot quit as asked.
export function renderQuit(): void {
  const running = page.all !== null && taskRunning(page.all);
  const waiting = page.all?.after_task === "Quit";
  const lost = byId("state").dataset.kind === "disconnected";
  const problem =
    quitFailure ??
    (page.all === null
      ? lost
        ? "it cannot reach its background service, which stops the relay"
        : null
      : quitBlocked(page.all)
        ? "a relay did not stop"
        : null);
  byId("quit-task-note").hidden = !running;
  byId("quit-finish").hidden = !running || waiting;
  byId("quit-hand-back").hidden = !running;
  byId("quit-now").hidden = running || page.all === null;
  byId("quit-anyway").hidden = problem === null;
  byId("quit-problem").textContent = problem === null ? "" : quitProblem(problem, page.all);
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
export function openQuitAtHash(): void {
  if (window.location.hash !== "#quit") return;
  // Back to the relay it was about.
  const before = page.relay === null ? "" : relayAddress(page.relay);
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

// The controls of both dialogs, and what opens them.
export function wireDialogs(): void {
  // In a browser tab the dialog speaks of the tab: there is no window or
  // status icon there.
  byId("quit-what").textContent = quitWhat(inBrowser());
  // Stop asks first. The dialog is modal: the browser keeps the keyboard
  // inside it, Escape cancels it, and closing it returns to the button.
  const stopDialog = byId<HTMLDialogElement>("stop-dialog");
  byId("btn-stop").addEventListener("click", () => askStop(page.relay));
  // The summary card's stop, about every relay at once.
  byId("btn-stop-all").addEventListener("click", () => askStop(null));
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
}
