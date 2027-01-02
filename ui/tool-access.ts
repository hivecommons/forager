// The rows of the Preferences page for an AI tool that is given the address of
// a server and an API key. A key goes to the service once, which keeps it in
// the desktop's password store: the page never gets it back.

import { keySaved, toolInfo, toolOf } from "./ai-tool.js";
import type { AccessState } from "./ai-tool.js";
import { invoke } from "./commands.js";

const KEY_OF_ANOTHER_SERVER =
  "The saved API key was removed, because it was for another server. Enter the key for this one.";
const KEY_GONE_WITH_ADDRESS = "The saved API key was removed too, because it was for that server.";
const UNLOCK = "Saving… Your desktop may ask you to unlock its password store.";

/// One set of the rows.
export interface AccessRows {
  /// Show what the tool of `state` is given, and in a set from the template
  /// what it is for.
  show(state: AccessState | null, uses?: string): void;
  /// Have the rows save what is changed in them. `receive` gets the state the
  /// service answers with.
  connect(receive: (state: AccessState) => void): void;
  /// Put the keyboard focus where the tool is given what it still needs, or
  /// where its key is taken away.
  lead(): void;
}

/// A set of the rows made from the page's template, after those made before.
export function addAccessRows(prefix: string): AccessRows {
  const template = document.getElementById("tool-rows") as HTMLTemplateElement;
  const rows = template.content.cloneNode(true) as DocumentFragment;
  for (const name of ["id", "for", "aria-describedby"])
    for (const part of rows.querySelectorAll(`[${name}]`)) {
      const ids = part.getAttribute(name)!.split(" ");
      part.setAttribute(name, ids.map((id) => prefix + id).join(" "));
    }
  template.before(rows);
  return accessRows(prefix);
}

/// The rows whose ids start with `prefix`: without one, those of the default
/// tool.
export function accessRows(prefix = ""): AccessRows {
  const byId = <T extends HTMLElement>(id: string): T => document.getElementById(prefix + id) as T;

  // The tool the rows are shown for: what was typed or said for another one goes.
  let shownFor = "";
  // The address saved for it, and whether a key is.
  let kept = "";
  let keyed = false;
  let saving = false;
  // The save of an address that is under way. It gives whether it was saved.
  let addressSave: Promise<boolean> | null = null;

  function say(id: string, text: string, failed = false): void {
    byId(id).classList.toggle("text-danger", failed);
    byId(id).textContent = text;
  }

  function show(state: AccessState | null, uses = ""): void {
    const tool = toolOf(state);
    const { access, short } = toolInfo(tool);
    for (const row of ["tool-address-row", "tool-key-row"]) {
      for (const name of byId(row).querySelectorAll("[data-tool-name]")) name.textContent = short;
      for (const text of byId(row).querySelectorAll("[data-uses]")) text.textContent = uses;
    }
    const address = byId<HTMLInputElement>("tool-address");
    const key = byId<HTMLInputElement>("tool-key");
    const last = shownFor === tool ? { kept, keyed } : null;
    if (last === null) {
      shownFor = tool;
      key.value = "";
      address.value = "";
      say("tool-address-status", "");
      say("tool-key-status", "");
    }
    byId("tool-address-row").hidden = !access?.address;
    kept = state?.tool_addresses?.[tool] ?? "";
    // Left alone while the contributor is typing in it.
    if (document.activeElement !== address && !saving) address.value = kept;

    byId("tool-key-row").hidden = access === undefined;
    const saved = (keyed = keySaved(state));
    // The service removes a key with the address of the server it is for.
    if (last?.keyed && !saved && last.kept !== kept)
      say("tool-key-status", kept === "" ? KEY_GONE_WITH_ADDRESS : KEY_OF_ANOTHER_SERVER);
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

  function connect(receive: (state: AccessState) => void): void {
    const address = byId<HTMLInputElement>("tool-address");
    const key = byId<HTMLInputElement>("tool-key");

    const save = async (
      line: string,
      command: string,
      args: Record<string, string>,
      done: string,
      failed: string,
    ): Promise<boolean> => {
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
      // The box of an address that was refused has the saved one again, unless
      // the contributor is still in it and can correct what they typed.
      else if (shownFor === tool && document.activeElement !== address) address.value = kept;
      // Another tool may have been chosen meanwhile.
      if (shownFor === tool) say(line, text, !ok);
      return ok;
    };

    // A click on a button below leaves the address box, which saves the address
    // first. The button's own work waits for that, and is done only if the
    // address was saved and the rows are still for the same tool.
    const addressIsSaved = async (): Promise<boolean> => {
      const tool = shownFor;
      const saved = addressSave === null || (await addressSave);
      return saved && shownFor === tool;
    };

    address.addEventListener("change", async () => {
      const typed = address.value.trim();
      const done = typed === "" ? "Removed." : "Saved. The next start uses it.";
      const args = { address: typed };
      // Another server's address also removes the key from the password store.
      if (keyed) say("tool-address-status", UNLOCK);
      const failed = "Could not save the address";
      const running = save("tool-address-status", "set_tool_address", args, done, failed);
      addressSave = running;
      await running;
      if (addressSave === running) addressSave = null;
    });
    byId("tool-key-form").addEventListener("submit", async (event) => {
      event.preventDefault();
      // The server the key is for: another address can be typed while this one
      // is being saved. The service refuses a key for another server.
      const server = address.value.trim();
      if (!(await addressIsSaved())) return;
      const name = toolInfo(shownFor).access?.key.name;
      if (name === undefined || saving) return;
      const typed = key.value;
      if (typed.trim() === "") return say("tool-key-status", "Enter an API key first.", true);
      // It is not left in the page, also when it could not be saved.
      key.value = "";
      say("tool-key-status", UNLOCK);
      const args = { name, key: typed, address: server };
      await save(
        "tool-key-status",
        "set_tool_key",
        args,
        "The next start uses it.",
        "Could not save the key",
      );
    });
    byId("btn-remove-key").addEventListener("click", async () => {
      // With the address of another server the key is gone already.
      if (!(await addressIsSaved()) || !keyed) return;
      const name = toolInfo(shownFor).access?.key.name;
      if (name === undefined || saving) return;
      const done = "Removed. A running relay keeps the key it was started with.";
      await save("tool-key-status", "remove_tool_key", { name }, done, "Could not remove the key");
    });
  }

  function lead(): void {
    const needsAddress = !byId("tool-address-row").hidden && kept === "";
    byId(needsAddress ? "tool-address" : keyed ? "btn-remove-key" : "tool-key").focus();
  }

  return { show, connect, lead };
}
