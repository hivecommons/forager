// The choose-hive screen's list of the hives hivectl has: which one is chosen,
// and the button that chooses another.

import { joinFailureText, LOADING, refusedForHttp } from "./hive-choice.js";
import type { JoinedHive } from "./hive-choice.js";
import { invoke } from "./commands.js";
import {
  byId,
  chip,
  isHttp,
  isListed,
  join,
  joinParts,
  page,
  pushButton,
  say,
  shownAddress,
  textLine,
} from "./choose-hive.js";

let joined: JoinedHive[] = [];
// What the list says while it has no hive in it.
let emptyNote = LOADING;
// The hive whose warning is open, and that warning. It is kept when the list
// is drawn again, with the box as it was ticked.
let asking: { name: string; hub: string; parts: HTMLElement } | null = null;
// What the list shows. It is drawn again only for something else, so that a
// press that is under way counts.
let drawn = "";

export const joinedHives = (): JoinedHive[] => joined;

export async function refreshJoined(): Promise<void> {
  try {
    joined = await invoke<JoinedHive[]>("joined_hives");
    emptyNote = "None yet.";
  } catch (err) {
    emptyNote = "Could not read your hives from hivectl.";
    say(`Could not read your hives from hivectl: ${err}`);
  }
}

// Say how choosing a hive goes, under the list.
function note(text: string, failed = false): void {
  const status = byId("joined-status");
  status.textContent = text;
  status.classList.toggle("text-danger", failed);
  if (failed) status.scrollIntoView({ block: "nearest" });
}

// Choose a hive hivectl already has. Its own name and address go to the
// service, so that hivectl's profile is found and nothing is registered.
async function workFor({ name, hub }: JoinedHive): Promise<void> {
  const address = hub || byId<HTMLInputElement>("hub-url").value;
  note(`Switching to ${name}…`);
  const failed = await join(address, address, name);
  note("");
  if (failed === null) return;
  say("");
  // The service refuses before anything is sent to the hive.
  if (!refusedForHttp(failed)) return note(joinFailureText(name, failed), true);
  const parts = document.createElement("div");
  parts.className = "hive-asks";
  parts.append(
    ...joinParts({
      name,
      address,
      asks: true,
      label: `Work for ${name}`,
      note,
      cancel: () => {
        asking = null;
        note("");
        renderJoined();
        focusRow(name);
      },
      done: () => note(""),
    }),
  );
  asking = { name, hub, parts };
  renderJoined();
  const heading = parts.querySelector("h3");
  if (heading) heading.tabIndex = -1;
  heading?.focus();
}

// The focus goes to a hive's button, or to its name when it has none.
function focusRow(name: string, wantsButton = true): void {
  const rows = [...byId("joined").querySelectorAll<HTMLElement>("li")];
  const row = rows.find((item) => item.dataset.hive === name);
  const button = wantsButton ? row?.querySelector<HTMLElement>(".hive-actions button") : null;
  (button ?? row?.querySelector<HTMLElement>("h3") ?? byId("joined-heading")).focus();
}

export function renderJoined(): void {
  const chosen = page.state?.hive?.hive_name.toLowerCase();
  const rows = joined.map((hive) => ({
    hive,
    chosen: hive.name.toLowerCase() === chosen,
    // Only a list that was read says that a hive is not in it.
    off: hive.hub !== "" && isListed(hive.hub) === false,
  }));
  const asked = ({ hive }: { hive: JoinedHive }) =>
    hive.name === asking?.name && hive.hub === asking.hub;
  if (!rows.some((row) => asked(row) && !row.chosen)) asking = null;
  const now = JSON.stringify([rows, emptyNote, asking?.name]);
  if (now === drawn) return;
  drawn = now;

  const list = byId("joined");
  const active = document.activeElement as HTMLElement | null;
  const focused = list.contains(active) ? active?.closest("li")?.dataset.hive : undefined;
  list.replaceChildren(
    ...rows.map((row) => {
      const { hive } = row;
      const item = document.createElement("li");
      item.className = "row hive-row hive-card";
      item.dataset.hive = hive.name;
      const name = document.createElement("h3");
      name.className = "row-label row-label-strong";
      name.textContent = hive.name;
      name.tabIndex = -1;
      const head = document.createElement("div");
      head.className = "hive-head";
      head.append(name);
      if (row.chosen) head.append(chip("Chosen", "chip-success"));
      if (row.off) head.append(chip("Not on the hub"));
      if (isHttp(hive.hub)) head.append(chip("Not encrypted", "chip-warning"));
      const text = document.createElement("div");
      text.className = "row-text";
      text.append(head);
      if (hive.hub !== "") text.append(textLine(shownAddress(hive.hub), "row-desc"));
      if (hive.disabled)
        text.append(textLine("Taking no new work: it is turned off in hivectl.", "row-desc"));
      item.append(text);
      if (asking && asked(row)) item.append(asking.parts);
      else if (!row.chosen) {
        const actions = document.createElement("div");
        actions.className = "hive-actions";
        actions.append(pushButton(`Work for ${hive.name}`, "", () => void workFor(hive)));
        item.append(actions);
      }
      return item;
    }),
  );
  if (rows.length === 0) {
    const item = document.createElement("li");
    item.className = "row";
    item.textContent = emptyNote;
    list.append(item);
  }
  if (focused === undefined) return;
  // What had the focus may still be there, in the warning.
  if (active?.isConnected) active.focus();
  else focusRow(focused, active?.tagName === "BUTTON");
}
