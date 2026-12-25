// What the parts of the choose-hive screen share, with the status lines, the
// sidebar, the role and the share of the usage to keep.

import {
  cleanRole,
  reserveOptions,
  reserveSavedText,
  roleSavedText,
  modelKeptText,
} from "./hive-choice.js";
import type { CheckResult, HubHive, RulesCheck } from "./hive-choice.js";
import { relayStatusLines, relayStopped } from "./relay-status.js";
import type { RelayState } from "./relay-status.js";
import { slowStartCard } from "./slow-start.js";
import { KIND_ICON, sidebarKind, sidebarLabel } from "./simple-view-model.js";
import type { StatusKind } from "./simple-view-model.js";
import { invoke } from "./tauri.js";

export interface ForagerState extends RelayState {
  hive: { hub_url: string; hive_name: string } | null;
  // The running task, if there is one. This page only asks whether there is.
  task?: object | null;
  setup: { consent: CheckResult };
  // The share of the usage kept for the contributor, in percent. The service
  // sends it whether or not a relay runs.
  quota_reserve_percent?: number;
}

export const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

// `again` is there when the hive could not be asked: whether it can be asked
// again, or is being asked again.
export type Answer = RulesCheck & { again?: "ready" | "asking" };

// What the box of each list says while the list has no hive in it.
export const LOADING = "Loading hives…";

// What the parts of the page share. It is one object because a module cannot
// assign to another module's variable.
export const page = {
  state: null as ForagerState | null,
  rules: null as Answer | null,
  // The chosen hive's answer to a check with no model: what it accepts. Shown
  // while there is no answer for a typed model.
  accepts: null as RulesCheck | null,
  // The hive, model and effort the answer in `rules` is for: what Start saves
  // for the hive's relay.
  checked: null as { hive: string; model: string; effort: string } | null,
  // Whether a model was picked or typed or an effort picked in this visit. From
  // then on a saved choice no longer replaces what is shown.
  choiceEdited: false,
  // Counts rules checks, so an answer for an earlier model or effort is dropped.
  rulesRequest: 0,
  // Replaced as a whole by each list that is loaded.
  hubHives: [] as HubHive[],
  // What the box of the hub's list says while the list has no hive in it.
  hubNote: LOADING,
  // How many saves of the share to keep are on their way.
  reserveSaves: 0,
  // Whether a start is on its way: Start was pressed and has no answer yet.
  starting: false,
};

const showSlowStart = slowStartCard(() => byId("btn-start"));

// Put the status line and the relay line after `id`: the hub form at the top
// of the page, or the Start button once it is pressed, so that what Start did
// is said where the contributor is looking.
export function showNewsAfter(id: "hub-form" | "btn-start"): void {
  const status = byId("status");
  if (byId(id).nextElementSibling !== status) byId(id).after(status, byId("relay-status"));
  // The lines are back in the room keepStartInPlace kept for them.
  if (id === "hub-form") byId(id).style.paddingBottom = "";
}

// Say something in the status line. What Start did stays there until another
// control is used: a list of hives that arrives late does not replace it.
export function say(text: string): void {
  if (byId("btn-start").nextElementSibling === byId("status")) return;
  byId("status").textContent = text;
}

// The foot of the sidebar: the state in words, colour and shape, and the hive.
export function showInSidebar(kind: StatusKind, label: string, hive: string): void {
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = label;
  byId("sidebar-hive").textContent = hive;
}

export function renderSidebar(): void {
  if (page.state === null) return showInSidebar("disconnected", "Not connected", "");
  const kind = sidebarKind(page.state, Boolean(page.state.task));
  showInSidebar(kind, sidebarLabel(page.state), page.state.hive?.hive_name ?? "");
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
  const text = page.state && !page.starting ? relayStatusLines(page.state).join(" ") : "";
  // The same text put in again would be read out again.
  const line = byId("relay-status");
  if (line.textContent !== text) line.textContent = text;
  byId("simple-view-link").hidden = !page.state?.relay;
  renderModelKept();
}

// Says, before Start is pressed, that a running relay does not take the model
// and effort picked. Shown once the hive has accepted them.
export function renderModelKept(): void {
  const relay = page.state && !relayStopped(page.state) ? page.state.relay : null;
  byId("model-status").textContent =
    relay && page.checked && page.rules?.can_start
      ? modelKeptText(page.checked, relay.model ?? null)
      : "";
}

// The role saved for the joined hive's relay. Left alone while the
// contributor is typing in the box.
export function renderRole(): void {
  const box = byId<HTMLInputElement>("role");
  if (document.activeElement !== box) box.value = page.state?.relay_role ?? "";
}

// Save the role in the box, if it differs from the saved one. Says whether
// the box and the service now agree, so Start never runs with another role
// than the one shown.
export async function saveRole(): Promise<boolean> {
  const role = cleanRole(byId<HTMLInputElement>("role").value);
  if (role === (page.state?.relay_role ?? null)) return true;
  try {
    page.state = await invoke<ForagerState>("set_relay_role", { role });
    byId("role-status").textContent = roleSavedText(role, page.state.relay !== null);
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
  if (page.reserveSaves > 0) return;
  const box = byId<HTMLSelectElement>("reserve");
  const saved = page.state?.quota_reserve_percent;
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
export async function saveReserve(): Promise<boolean> {
  const percent = Number(byId<HTMLSelectElement>("reserve").value);
  page.reserveSaves++;
  let text: string;
  let saved = true;
  try {
    page.state = await invoke<ForagerState>("update_settings", { quotaReservePercent: percent });
    text = reserveSavedText(percent, page.state.relay !== null && !relayStopped(page.state));
  } catch (err) {
    text = `Could not save what to keep for yourself: ${err}`;
    saved = false;
  }
  page.reserveSaves--;
  byId("reserve-status").textContent = text;
  renderReserve();
  renderRelay();
  return saved;
}
