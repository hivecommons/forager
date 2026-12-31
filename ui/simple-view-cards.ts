// The Status page's banner and cards for one relay: its state, the task, the
// details, the usage, the AI tool and the sign-in to agy. This part imports
// no other part of the page, so it also holds what they all share.

import { signInCommand } from "./ai-tool.ts";
import {
  KIND_ICON,
  besideLines,
  fields,
  modelText,
  taskOnGitHub,
  taskText,
  tasksText,
} from "./simple-view-model.ts";
import type { Field, SimpleState, StatusKind } from "./simple-view-model.ts";
import { linkToGitHub } from "./all-relays.ts";
import type { JoinedHive } from "./hive-choice.ts";
import type { CardError } from "./relay-cards.ts";
import { relayNames } from "./several-relays.ts";
import type { AllState } from "./several-relays.ts";
import { invoke } from "./tauri.ts";

export const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

// What the page shows and what its parts share. It is one object because a
// module cannot assign to another module's variable.
export const page = {
  // What the page shows: with more than one relay, the one it is about.
  state: null as SimpleState | null,
  // The state as the service sent it.
  all: null as AllState | null,
  // The relay the page is about while more than one runs: null for all of them.
  relay: null as string | null,
  // Why what was last asked of one of several relays failed: its card says it.
  failed: null as CardError | null,
  // What hivectl says about each hive and its relays, null until it is known.
  joined: null as JoinedHive[] | null,
  shown: null as SimpleState | null,
  // When the state arrived, so the running time counts on between snapshots.
  receivedAt: Date.now(),
  // Whether a start pressed on this page has no answer yet.
  starting: false,
  // The relay that press was for, while more than one runs.
  startOf: null as string | null,
};

/// The relays the page has a part for, none while the hive has only its own.
export const names = (): string[] => relayNames(page.all, page.joined ?? []);
export const several = (): boolean => names().length > 0;

/// Say why something failed. While the page is about all relays, the card of
/// `relay` shows it, and the line that says it is there for a screen reader.
export function showError(text: string, relay: string | null = null): void {
  const onCard = text !== "" && relay !== null && page.relay === null && names().includes(relay);
  page.failed = onCard ? { relay, text } : null;
  const line = byId("error");
  line.classList.toggle("visually-hidden", onCard);
  line.textContent = text;
}

export const STARTING = "Starting the relay. This can take a minute.";

// The rows shown in the Details card. Every other row of `fields` has its own
// place on the page, an element with the row's key in `data-field`.
const IN_DETAILS: Field["key"][] = ["role", "isolation", "quota"];

export function renderDetails(): void {
  if (!page.state) return;
  const since = Math.floor((Date.now() - page.receivedAt) / 1000);
  const list = byId<HTMLDListElement>("details");
  const all = fields(page.state, since);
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
export function showInBanner(kind: StatusKind, label: string, busy = false): void {
  byId("state").dataset.kind = kind;
  byId("state-icon").setAttribute("d", KIND_ICON[kind].banner);
  byId("state-icon").parentElement?.toggleAttribute("hidden", busy);
  byId("state-busy").hidden = !busy;
  byId("state-label").textContent = label;
}

// The same at the foot of the sidebar.
export function showInSidebar(kind: StatusKind, label: string, hive: string): void {
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = label;
  byId("sidebar-hive").textContent = hive;
}

// The task in the banner: a link to it on GitHub, or plain text when the hive
// sent something else. The link stays the same element, so it keeps the
// keyboard focus when a new state arrives.
export function renderTask(): void {
  const task = page.state?.task ?? null;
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
export function renderBeside(): void {
  const since = Math.floor((Date.now() - page.receivedAt) / 1000);
  const lines = page.state ? besideLines(page.state, since) : [];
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
export async function openTask(
  event: Event,
  task = page.state?.task && taskOnGitHub(page.state.task),
) {
  const found = task;
  if (!found) return;
  event.preventDefault();
  showError("");
  const { repository, number, address } = found;
  try {
    await invoke("open_on_github", { repository, number });
  } catch (err) {
    console.error("Failed to open the task:", err);
    showError(`Forager could not open your browser. The task is at this address: ${address}`);
  }
}

// The usage card. It is there only once the service has measured the quota.
export function renderUsage(): void {
  const quota = page.state?.quota ?? null;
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
export function renderAgySignIn(): void {
  const signedOut = Boolean(page.state?.reason?.AgyNotSignedIn);
  const waits =
    (signedOut || Boolean(page.state?.reason?.AgySignInNeeded)) &&
    page.state?.relay &&
    page.state.hive;
  const card = byId("agy-sign-in");
  // Not said again to someone who has the card open: only a new wait clears it.
  if (card.hidden && waits) byId("copy-status").textContent = "";
  card.hidden = !waits;
  if (!waits || !page.state?.relay || !page.state.hive) return;
  byId("agy-after-sign-in").hidden = !signedOut;
  byId("agy-maybe-signed-in").hidden = signedOut;
  byId("agy-command").textContent = signInCommand(
    page.state.hive.hive_name,
    page.state.relay.isolation,
  );
}

// Copy the command, or select it where the clipboard cannot be written.
export async function copyCommand(): Promise<void> {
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
export function renderTool(): void {
  const model = page.state ? modelText(page.state) : null;
  const tasks = page.state ? tasksText(page.state) : null;
  // A named relay can have another tool than the hive, so it is named always.
  const named =
    page.relay !== null &&
    page.relay !== page.all?.hive?.hive_name &&
    page.state?.tool !== undefined;
  byId("tool-card").hidden = !named && !page.state?.quota && model === null && tasks === null;
  byId("model-line").textContent = model ?? "";
  byId("tasks-line").hidden = tasks === null;
  byId("tasks-line").textContent = tasks ?? "";
}
