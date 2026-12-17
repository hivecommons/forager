// Simple View: while a task runs, its hive, repository, issue or pull
// request, running time and progress; Forager's state in words, colour and
// shape; Pause and "No new tasks".

import {
  KIND_MARK,
  announcement,
  fields,
  modeLabel,
  pauseControl,
  statusKind,
  whyLine,
  windowTitle,
} from "./simple-view-model.ts";
import type { SimpleState } from "./simple-view-model.ts";
import { invoke, listen } from "./tauri.ts";

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

let state: SimpleState | null = null;
let shown: SimpleState | null = null;
// When the state arrived, so the running time counts on between snapshots.
let receivedAt = Date.now();
let noNewTasks = false;

function renderDetails(): void {
  if (!state) return;
  const since = Math.floor((Date.now() - receivedAt) / 1000);
  const list = byId<HTMLDListElement>("details");
  const rows = fields(state, since);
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
  for (const row of rows) {
    const value = list.querySelector<HTMLElement>(`dd[data-field="${row.key}"]`);
    if (value && value.textContent !== row.value) value.textContent = row.value;
  }
}

function render(): void {
  if (!state) return;
  const kind = statusKind(state.mode);
  byId("state").dataset.kind = kind;
  byId("state-mark").textContent = KIND_MARK[kind];
  byId("state-label").textContent = modeLabel(state.mode);
  document.title = windowTitle(state.mode);

  renderDetails();
  byId("why").textContent = whyLine(state);

  const pause = pauseControl(state);
  const button = byId<HTMLButtonElement>("btn-pause");
  button.textContent = pause.label;
  button.disabled = pause.disabled;

  if (state.mode === "Draining") noNewTasks = true;
  byId<HTMLInputElement>("no-new-tasks").checked = noNewTasks;

  const said = announcement(shown, state);
  if (said !== null) byId("announce").textContent = said;
  shown = state;
}

function receive(next: SimpleState): void {
  state = next;
  receivedAt = Date.now();
  render();
}

async function send(command: string, args?: Record<string, unknown>): Promise<boolean> {
  byId("error").textContent = "";
  try {
    receive(await invoke<SimpleState>(command, args));
    return true;
  } catch (err) {
    byId("error").textContent = `Forager could not do that: ${err}`;
    return false;
  }
}

document.addEventListener("DOMContentLoaded", async () => {
  byId("btn-pause").addEventListener("click", () => {
    void send(state?.mode === "Paused" ? "resume" : "pause");
  });
  const checkbox = byId<HTMLInputElement>("no-new-tasks");
  checkbox.addEventListener("change", async () => {
    const wanted = checkbox.checked;
    if (await send("set_no_new_tasks", { enabled: wanted })) noNewTasks = wanted;
    checkbox.checked = noNewTasks;
  });

  void listen<SimpleState>("forager://state", receive);
  try {
    receive(await invoke<SimpleState>("get_state"));
  } catch (err) {
    byId("state-label").textContent = "Not connected";
    byId("error").textContent = `Forager's background service is not answering: ${err}`;
  }
  // Keep the running time current; the service sends a state only on change.
  setInterval(renderDetails, 15_000);
});
