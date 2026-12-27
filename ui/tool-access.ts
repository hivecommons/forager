// The row of the Preferences page for an AI tool that is given an API key. A key
// goes to the service once, which keeps it in the desktop's password store: the
// page never gets it back.

import { keySaved, toolInfo, toolOf } from "./ai-tool.js";
import type { AccessState } from "./ai-tool.js";
import { invoke } from "./tauri.js";

const byId = <T extends HTMLElement>(id: string): T => document.getElementById(id) as T;

// The tool the rows are shown for: what was typed or said for another one goes.
let shownFor = "";
let saving = false;

function say(id: string, text: string, failed = false): void {
  byId(id).classList.toggle("text-danger", failed);
  byId(id).textContent = text;
}

/// Show what the tool of `state` is given.
export function showAccess(state: AccessState | null): void {
  const tool = toolOf(state);
  const { access } = toolInfo(tool);
  const key = byId<HTMLInputElement>("tool-key");
  if (shownFor !== tool) {
    shownFor = tool;
    key.value = "";
    say("tool-key-status", "");
  }
  byId("tool-key-row").hidden = access === undefined;
  const saved = keySaved(state);
  const left = saved ? byId("tool-key-form") : byId("btn-remove-key");
  const focused = left.contains(document.activeElement);
  byId("tool-key-form").hidden = saved;
  byId("btn-remove-key").hidden = !saved;
  // The control that had the focus is gone: go on with the other one.
  if (focused && access) (saved ? byId("btn-remove-key") : key).focus();
  const optional =
    access?.key.required === false ? " Leave it empty if your server asks for none." : "";
  byId("tool-key-desc").textContent = saved
    ? "Saved in this desktop's password store."
    : `Kept in this desktop's password store.${optional}`;
}

/// Have the rows save what is changed in them. `receive` gets the state the
/// service answers with.
export function connectAccess(receive: (state: AccessState) => void): void {
  const key = byId<HTMLInputElement>("tool-key");

  const save = async (
    command: string,
    args: Record<string, string>,
    done: string,
    failed: string,
  ): Promise<void> => {
    const tool = shownFor;
    saving = true;
    let text = done;
    let ok = true;
    let next: AccessState | null = null;
    try {
      next = await invoke<AccessState>(command, { tool, ...args });
    } catch (err) {
      text = `${failed}: ${err}`;
      ok = false;
    }
    saving = false;
    if (next !== null) receive(next);
    // Another tool may have been chosen meanwhile.
    if (shownFor === tool) say("tool-key-status", text, !ok);
  };

  byId("tool-key-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    const name = toolInfo(shownFor).access?.key.name;
    if (name === undefined || saving) return;
    const typed = key.value;
    if (typed.trim() === "") return say("tool-key-status", "Enter an API key first.", true);
    // It is not left in the page, also when it could not be saved.
    key.value = "";
    say("tool-key-status", "Saving… Your desktop may ask you to unlock its password store.");
    const args = { name, key: typed };
    await save("set_tool_key", args, "The next start uses it.", "Could not save the key");
  });
  byId("btn-remove-key").addEventListener("click", async () => {
    const name = toolInfo(shownFor).access?.key.name;
    if (name === undefined || saving) return;
    const done = "Removed. A running relay keeps the key it was started with.";
    await save("remove_tool_key", { name }, done, "Could not remove the key");
  });
}
