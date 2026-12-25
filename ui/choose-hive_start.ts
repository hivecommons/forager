// The choose-hive screen's controls around Start: the sidebar and the relay
// line, the AI tool, the role and the share of the usage kept for the
// contributor, and starting to work for the chosen hive.

import {
  cleanRole,
  modelKeptText,
  reserveOptions,
  reserveSavedText,
  roleSavedText,
} from "./hive-choice.js";
import { failureText, relayStatusLines, relayStopped, startFailure } from "./relay-status.js";
import { slowStartCard } from "./slow-start.js";
import { KIND_ICON, sidebarKind, sidebarLabel } from "./simple-view-model.js";
import type { StatusKind } from "./simple-view-model.js";
import { showTool, toolLock, toolOf } from "./ai-tool.js";
import { invoke } from "./tauri.js";
import { byId, setState, showNewsAfter, state } from "./choose-hive.js";
import type { ForagerState } from "./choose-hive.js";
import { checked, newTool, renderSetup, rules } from "./choose-hive_setup.js";

// Whether a start is on its way: Start was pressed and has no answer yet.
export let starting = false;
// The last save of the share to keep: whether it was made.
let reserveSaved = Promise.resolve(true);
// How many saves of the share to keep are on their way.
let reserveSaves = 0;
const showSlowStart = slowStartCard(() => byId("btn-start"));

// The foot of the sidebar: the state in words, colour and shape, and the hive.
export function showInSidebar(kind: StatusKind, label: string, hive: string): void {
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = label;
  byId("sidebar-hive").textContent = hive;
}

export function renderSidebar(): void {
  if (state === null) return showInSidebar("disconnected", "Not connected", "");
  const kind = sidebarKind(state, Boolean(state.task));
  showInSidebar(kind, sidebarLabel(state), state.hive?.hive_name ?? "");
}

// Why no task is running, where tasks run, and whether a newer Forager is
// out, as the service reports it.
export function renderRelay(): void {
  renderSidebar();
  showSlowStart(state);
  // The card says it, and more.
  if (state?.starting && byId("status").textContent === "Starting…")
    byId("status").textContent = "";
  // While a start is on its way, the reason the last one failed is not news.
  const text = state && !starting ? relayStatusLines(state).join(" ") : "";
  // The same text put in again would be read out again.
  const line = byId("relay-status");
  if (line.textContent !== text) line.textContent = text;
  byId("simple-view-link").hidden = !state?.relay;
  renderModelKept();
}

// Says, before Start is pressed, that a running relay does not take the model
// and effort picked. Shown once the hive has accepted them.
export function renderModelKept(): void {
  const relay = state && !relayStopped(state) ? state.relay : null;
  byId("model-status").textContent =
    relay && checked && rules?.can_start ? modelKeptText(checked, relay.model ?? null) : "";
}

// The chosen AI tool, and what choosing it brings.
export function renderTool(): void {
  const lock = toolLock(state);
  showTool(byId<HTMLSelectElement>("tool"), state, lock !== null);
  const signIn =
    "agy needs a Google sign-in, once, in a terminal. After Start, the Status page shows how.";
  byId("tool-note").textContent = lock ?? (toolOf(state) === "agy" ? signIn : "");
}

// Save the AI tool picked. The service answers with the consent, the model and
// the effort it has for that tool, and the hive is asked again.
export async function saveTool(): Promise<void> {
  const tool = byId<HTMLSelectElement>("tool").value;
  try {
    setState(await invoke<ForagerState>("set_tool", { tool }));
  } catch (err) {
    renderTool();
    byId("tool-note").textContent = `Could not change the AI tool: ${err}`;
    return;
  }
  renderTool();
  newTool();
}

// The role saved for the joined hive's relay. Left alone while the
// contributor is typing in the box.
export function renderRole(): void {
  const box = byId<HTMLInputElement>("role");
  if (document.activeElement !== box) box.value = state?.relay_role ?? "";
}

// Save the role in the box, if it differs from the saved one. Says whether
// the box and the service now agree, so Start never runs with another role
// than the one shown.
export async function saveRole(): Promise<boolean> {
  const role = cleanRole(byId<HTMLInputElement>("role").value);
  if (role === (state?.relay_role ?? null)) return true;
  try {
    const answer = await invoke<ForagerState>("set_relay_role", { role });
    setState(answer);
    byId("role-status").textContent = roleSavedText(role, answer.relay !== null);
    renderRelay();
    return true;
  } catch (err) {
    byId("role-status").textContent = `Could not save the role: ${err}`;
    return false;
  }
}

// The saved share of the usage to keep. Left alone while a save is on its
// way, and an unchanged list is not filled again, so it does not close while
// the contributor has it open.
export function renderReserve(): void {
  if (reserveSaves > 0) return;
  const box = byId<HTMLSelectElement>("reserve");
  const saved = state?.quota_reserve_percent;
  box.disabled = saved === undefined;
  if (saved === undefined) return;
  const values = reserveOptions(saved).map(String);
  if (values.join() !== Array.from(box.options, (option) => option.value).join()) {
    box.replaceChildren(
      ...values.map((value) =>
        Object.assign(document.createElement("option"), { value, text: `${value}%` }),
      ),
    );
  }
  box.value = String(saved);
}

// Save the share picked. When it cannot be saved, the box goes back to the
// saved one and the line under it says why. Says whether it is saved.
async function saveReserve(): Promise<boolean> {
  const percent = Number(byId<HTMLSelectElement>("reserve").value);
  reserveSaves++;
  let text: string;
  let saved = true;
  try {
    const answer = await invoke<ForagerState>("update_settings", { quotaReservePercent: percent });
    setState(answer);
    text = reserveSavedText(percent, answer.relay !== null && !relayStopped(answer));
  } catch (err) {
    text = `Could not save what to keep for yourself: ${err}`;
    saved = false;
  }
  reserveSaves--;
  byId("reserve-status").textContent = text;
  renderReserve();
  renderRelay();
  return saved;
}

// The share picked in the box is saved; a start that follows waits for the
// save.
export function reservePicked(): void {
  reserveSaved = saveReserve();
}

// Wait for a save of the share to keep that Start must not overtake. Says
// whether it was made: if not, the line under its box says why.
async function reserveIsSaved(): Promise<boolean> {
  byId<HTMLButtonElement>("btn-start").disabled = true;
  const saved = await reserveSaved;
  renderSetup();
  if (!saved) byId("reserve-status").scrollIntoView({ block: "nearest" });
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
  starting = false;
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
  if (reserveSaves > 0 && !(await reserveIsSaved())) return;
  const button = byId<HTMLButtonElement>("btn-start");
  const focused = document.activeElement === button;
  button.disabled = true;
  starting = true;
  keepStartInPlace(() => {
    showNewsAfter("btn-start");
    renderRelay();
    byId("status").textContent = "Starting…";
  });
  byId("status").scrollIntoView({ block: "nearest" });
  // What the hive's rules were checked for when Start was clicked, whatever
  // is typed into the boxes while the start is on its way.
  const choice = checked;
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
  // The checked model and effort are saved for the hive's relay, so the
  // start below gives them to it. A choice that cannot be saved stops the
  // start, and the status line says why.
  if (choice) {
    try {
      await invoke<ForagerState>("set_relay_model", choice);
    } catch (err) {
      const text = failureText(err, state);
      startFailed(text === null ? "" : `Could not save the model and effort: ${text}`, focused);
      return;
    }
  }
  try {
    setState(await invoke<ForagerState>("start_contributing"));
    byId("status").textContent = "Started.";
    window.location.href = "simple-view.html";
  } catch (err) {
    const answer = await invoke<ForagerState>("get_state").catch(() => state);
    setState(answer);
    // A failure the relay line already tells is not told again here.
    const text = failureText(err, answer);
    startFailed(text === null ? "" : startFailure("Could not start", text), focused);
  }
}
