// The choose-hive screen's controls around Start: the sidebar and the relay
// line, the AI tool, the role, and starting to work for the chosen hive.

import { cleanRole, modelKeptText, roleSavedText } from "./hive-choice.js";
import {
  failureText,
  relayStatusLines,
  relayStopped,
  startFailure,
  withReleasesLink,
  works,
} from "./relay-status.js";
import type { ReleasesLink } from "./relay-status.js";
import { slowStartCard } from "./slow-start.js";
import { KIND_ICON, sidebarKind, sidebarLabel, sidebarName } from "./simple-view-model.js";
import type { StatusKind } from "./simple-view-model.js";
import { savingLimits } from "./limits.js";
import { showToolNote, toolLock, toolOf } from "./ai-tool.js";
import {
  canPickSavedTool,
  pickSavedTool,
  savedToolDraft,
  savingHiveTool,
} from "./choose-hive-saved-tool.js";
import { showToolTiles } from "./tool-tiles.js";
import { invoke } from "./commands.js";
import {
  byId,
  joinedHives,
  newTool,
  page,
  renderSetup,
  saveChoice,
  showNewsAfter,
} from "./choose-hive.js";
import type { ForagerState } from "./choose-hive.js";

const showSlowStart = slowStartCard(() => byId("btn-start"));

// The foot of the sidebar: the state in words, colour and shape, and the hive.
export function showInSidebar(kind: StatusKind, label: string, hive: string): void {
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = label;
  byId("sidebar-hive").textContent = hive;
}

export function renderSidebar(): void {
  if (page.state === null) return showInSidebar("disconnected", "Not connected", "");
  const kind = sidebarKind(page.state, works(page.state));
  showInSidebar(kind, sidebarLabel(page.state), sidebarName(page.state));
}

// The words "releases page" of a relay line, as the link that opens
// Forager's releases in the browser.
function releasesAnchor({ text, href }: ReleasesLink): HTMLAnchorElement {
  const link = document.createElement("a");
  link.href = href;
  link.textContent = text;
  return link;
}

// Why no task is running, where tasks run, and whether a newer Forager is
// out, as the service reports it.
export function renderRelay(): void {
  renderSidebar();
  showSlowStart(page.state);
  // The card says it, and more.
  if (page.state?.starting && byId("status").textContent === "Starting…")
    byId("status").textContent = "";
  // While a start is on its way, the reason the last one failed is not news.
  const lines = page.state && !page.starting ? relayStatusLines(page.state) : [];
  // The same text put in again would be read out again.
  const line = byId("relay-status");
  const text = lines.join(" ");
  if (line.textContent !== text) {
    // The releases page the update lines name is a link; the rest is words.
    line.replaceChildren(
      ...lines.flatMap((words, at) => {
        const parts = withReleasesLink(words).map((part) =>
          typeof part === "string" ? part : releasesAnchor(part),
        );
        return at > 0 ? [" ", ...parts] : parts;
      }),
    );
  }
  byId("simple-view-link").hidden = !page.state?.relay;
  renderModelKept();
}

// Says, before Start is pressed, that a running relay does not take the model
// and effort picked. Shown once the hive has accepted them.
export function renderModelKept(): void {
  const relay = page.state && !relayStopped(page.state) ? page.state.relay : null;
  byId("model-status").textContent =
    relay && page.checked && page.rules?.can_start
      ? modelKeptText(page.checked, relay.model ?? null, toolOf(page.state))
      : "";
}

// The chosen AI tool, and what choosing it brings.
export function renderTool(): void {
  const lock = toolLock(page.state);
  const own = page.state?.hive_tool;
  const defaults = page.state?.defaults;
  const canPick = canPickSavedTool();
  const draft = savedToolDraft();
  showToolTiles(byId("tool"), {
    chosen: draft ?? (defaults ? (own ?? "") : toolOf(page.state)),
    defaultTool: defaults?.tool,
    saved: joinedHives().find(({ name }) => name === page.state?.hive?.hive_name)?.own_tools,
    locked: savingHiveTool() || page.state === null || (!canPick && lock !== null),
  });
  byId("tool-own").textContent = own === undefined ? "" : " · own";
  byId("tool-note").textContent = canPick ? "" : (lock ?? "");
  showToolNote(byId("tool-sign-in"), page.state);
}

// Save `tool` as the chosen hive's own, or with "" have the hive follow the
// default. The service answers with the consent, the model and the effort it has
// for that tool, and the hive is asked again.
export async function saveTool(tool: string): Promise<void> {
  if (savingHiveTool()) return;
  if (canPickSavedTool() && toolLock(page.state)) return pickSavedTool(tool);
  // A service from before that has one tool for every hive.
  const hive = page.state?.defaults ? { hive: page.state.hive?.hive_name } : {};
  try {
    page.state = await invoke<ForagerState>("set_tool", { ...hive, tool });
  } catch (err) {
    renderTool();
    byId("tool-note").textContent = `Could not change the AI tool: ${err}`;
    return;
  }
  renderTool();
  void newTool();
}

// The role saved for the joined hive's relay. Left alone while the
// contributor is typing in the box.
export function renderRole(): void {
  const box = byId<HTMLInputElement>("role");
  if (document.activeElement !== box) box.value = page.state?.relay_role ?? "";
}

const ROLE_NOT_SAVED = "Could not save the role:";

// Save the role in the box, if it differs from the saved one. Says whether
// the box and the service now agree, so Start never runs with another role
// than the one shown.
export async function saveRole(): Promise<boolean> {
  const role = cleanRole(byId<HTMLInputElement>("role").value);
  const line = byId("role-status");
  if (role === (page.state?.relay_role ?? null)) {
    // The box has what is saved again. That another role was not saved is over.
    if (line.textContent?.startsWith(ROLE_NOT_SAVED)) line.textContent = "";
    return true;
  }
  try {
    const answer = await invoke<ForagerState>("set_relay_role", { role });
    page.state = answer;
    line.textContent = roleSavedText(role, answer.relay !== null);
    renderRelay();
    return true;
  } catch (err) {
    line.textContent = `${ROLE_NOT_SAVED} ${err}`;
    return false;
  }
}

// Wait for a save that Start must not overtake. Says whether it was made: if
// not, `line` says why.
async function isSaved(save: Promise<boolean>, line: string): Promise<boolean> {
  byId<HTMLButtonElement>("btn-start").disabled = true;
  const saved = await save;
  renderSetup();
  if (!saved) byId(line).scrollIntoView({ block: "nearest" });
  return saved;
}

// Make a change to the page without moving the Start button in the window:
// the lines that change are partly above it.
function keepStartInPlace(change: () => void): void {
  const top = () => byId("btn-start").getBoundingClientRect().top;
  const before = top();
  change();
  window.scrollBy(0, top() - before);
  // At the top of the page there is nothing left to scroll: the lines that
  // moved from above Start to below it leave their room behind.
  const up = before - top();
  const form = byId("hub-form");
  if (up > 0) form.style.paddingBottom = `${(parseFloat(form.style.paddingBottom) || 0) + up}px`;
}

// Say beside the Start button that the relay did not start. `text` is empty
// when the relay line says why. `focused` is whether Start had the focus when
// it was pressed: it lost it when it was disabled.
function startFailed(text: string, focused: boolean): void {
  page.starting = false;
  keepStartInPlace(() => {
    // "This hive accepts this setup." would contradict a refusal below it.
    byId("rules").hidden = true;
    renderSetup();
    // Without a hive there is no Start button to say it beside.
    showNewsAfter(byId("setup").hidden ? "hub-form" : "btn-start");
    byId("status").textContent = text;
    renderRelay();
  });
  if (focused && document.activeElement === document.body)
    byId("btn-start").focus({ preventScroll: true });
  byId(text === "" ? "relay-status" : "status").scrollIntoView({ block: "nearest" });
}

export async function start(): Promise<void> {
  if (savingLimits() && !(await isSaved(page.limitsSaved, "limits-status"))) return;
  const button = byId<HTMLButtonElement>("btn-start");
  const focused = document.activeElement === button;
  button.disabled = true;
  page.starting = true;
  keepStartInPlace(() => {
    showNewsAfter("btn-start");
    renderRelay();
    byId("status").textContent = "Starting…";
  });
  byId("status").scrollIntoView({ block: "nearest" });
  // The warning was accepted: saved before anything is sent to the hive.
  const { hive, http_unaccepted: unaccepted } = page.state ?? {};
  if (unaccepted && hive) {
    const accepted = { hive: hive.hive_name, address: hive.hub_url };
    try {
      page.state = await invoke<ForagerState>("accept_http", accepted);
    } catch (err) {
      startFailed(`Could not save that you accept this connection: ${err}`, focused);
      return;
    }
  }
  // What the hive's rules were checked for when Start was clicked, whatever
  // is typed into the boxes while the start is on its way.
  const choice = page.choice;
  // A role typed but not yet saved is saved first; a role that cannot be
  // saved stops the start, and the line under the box says why.
  if (!(await saveRole())) {
    startFailed(
      "Could not start: the role is not saved. The line under its box says why.",
      focused,
    );
    byId("role-status").scrollIntoView({ block: "nearest" });
    return;
  }
  // What the hive has of its own is saved, so the start below gives its relay
  // the model and effort that were checked. A choice that cannot be saved stops the
  // start, and the status line says why.
  if (choice) {
    try {
      await saveChoice(choice);
    } catch (err) {
      const text = failureText(err, page.state);
      startFailed(text === null ? "" : `Could not save the model and effort: ${text}`, focused);
      return;
    }
  }
  try {
    page.state = await invoke<ForagerState>("start_contributing");
    byId("status").textContent = "Started.";
    window.location.href = "simple-view.html";
  } catch (err) {
    const answer = await invoke<ForagerState>("get_state").catch(() => page.state);
    page.state = answer;
    // A failure the relay line already tells is not told again here.
    const text = failureText(err, answer);
    startFailed(text === null ? "" : startFailure("Could not start", err), focused);
  }
}
