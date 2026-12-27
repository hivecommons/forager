// The choose-hive screen's hub form: the list of the hub's hives, the
// descriptions that arrive after it, joining a hive through hivectl, and the
// hives already joined.

import {
  accessNote,
  canJoin,
  chosenHives,
  describeHive,
  hiveTitle,
  hubOrigin,
  joinAddress,
  joinFailureText,
  latestOnly,
  markJoined,
  openWorkText,
  STALE,
} from "./hive-choice.js";
import type { HubHive, JoinedHive } from "./hive-choice.js";
import { channel, invoke } from "./tauri.js";
import {
  byId,
  checkRules,
  loadOffer,
  page,
  render,
  renderSidebar,
  say,
  showNewsAfter,
  showSavedChoice,
} from "./choose-hive.js";
import type { ForagerState } from "./choose-hive.js";

// Replaced as a whole by each list that is loaded.
let hubHives: HubHive[] = [];
let joined: JoinedHive[] = [];
// What the box of each list says while the list has no hive in it.
const LOADING = "Loading hives…";
let hubNote = LOADING;
let joinedNote = LOADING;
// An answer for a hub that has since been replaced by another load is dropped.
const listHubHives = latestOnly((hub: string) => invoke<HubHive[]>("list_hub_hives", { hub }));

// A hive's open work, and first of all that it is offline.
function workText(hive: HubHive): string {
  const work = openWorkText(hive.open_work);
  return canJoin(hive) ? work : `Offline. ${work}`;
}

export function renderHives(): void {
  const list = byId<HTMLUListElement>("hives");
  const active = document.activeElement;
  const focusedRow = list.contains(active) ? active?.closest<HTMLElement>("li") : null;
  const focusedHive = focusedRow?.dataset.hiveKey;
  const focusedAction = active?.getAttribute("data-hive-action");
  let focusTarget = focusedHive ? byId("hives-heading") : null;

  list.replaceChildren();
  const hub = byId<HTMLInputElement>("hub-url").value;
  const chosenOnes = chosenHives(hubHives, page.state?.hive ?? null, hub);
  for (const [i, hive] of markJoined(hubHives, joined, hub).entries()) {
    const address = joinAddress(hive, hub);
    const item = document.createElement("li");
    item.className = "row hive-row";
    item.dataset.hiveKey = JSON.stringify([hubOrigin(address), hive.name]);
    const title = hiveTitle(hive);
    const name = document.createElement("h3");
    name.className = "row-label row-label-strong";
    name.textContent = title;
    name.tabIndex = -1;
    const description = document.createElement("p");
    // One line; the pointer over it shows the whole text.
    description.className = "row-desc truncate";
    description.textContent = describeHive(hive);
    description.title = describeHive(hive);
    const work = document.createElement("p");
    work.className = "row-meta";
    work.textContent = workText(hive);
    const button = document.createElement("button");
    button.type = "button";
    button.className = "btn";
    button.dataset.hiveAction = "join";
    const chosen = chosenOnes[i];
    button.textContent = chosen
      ? "Chosen"
      : !canJoin(hive)
        ? `${title} is offline`
        : hive.joined
          ? `Work for ${title}`
          : `Join ${title}`;
    button.disabled = chosen || !canJoin(hive);
    button.addEventListener("click", async () => {
      const failed = await join(hub, address, hive.name);
      if (failed !== null) say(failed);
    });
    const restoreFocus = focusedHive === item.dataset.hiveKey;
    if (restoreFocus) focusTarget = focusedAction === "join" && !button.disabled ? button : name;
    const text = document.createElement("div");
    text.className = "row-text";
    text.append(name, description);
    const actions = document.createElement("div");
    actions.className = "hive-actions";
    const note = accessNote(hive);
    if (note !== null) {
      const access = document.createElement("p");
      access.className = "row-desc";
      access.textContent = note;
      const request = document.createElement("button");
      request.type = "button";
      request.className = "btn";
      request.dataset.hiveAction = "request";
      request.textContent = "Request access in the browser";
      request.addEventListener("click", () => openHiveList(hub));
      if (restoreFocus && focusedAction === "request") focusTarget = request;
      text.append(access);
      actions.append(request);
    }
    actions.append(button);
    item.append(text, work, actions);
    list.append(item);
  }
  if (hubHives.length === 0) {
    const item = document.createElement("li");
    item.className = "row";
    item.textContent = hubNote;
    list.append(item);
  }
  focusTarget?.focus();
}

export function renderJoined(): void {
  const list = byId<HTMLUListElement>("joined");
  list.replaceChildren();
  for (const hive of joined) {
    const item = document.createElement("li");
    const notes = [
      hive.active ? "asked first" : "",
      hive.disabled ? "taking no new work" : "",
    ].filter(Boolean);
    item.textContent = notes.length > 0 ? `${hive.name} (${notes.join(", ")})` : hive.name;
    list.append(item);
  }
  if (joined.length === 0) {
    const item = document.createElement("li");
    item.textContent = joinedNote;
    list.append(item);
  }
}

// The head of the chosen hive's card. The hub's list has its open work and
// its description; when it is not in the list, the card has its name only.
export function renderChosen(name: string): void {
  const chosen = chosenHives(
    hubHives,
    page.state?.hive ?? null,
    byId<HTMLInputElement>("hub-url").value,
  );
  const hive = hubHives.find((_, i) => chosen[i]);
  byId("chosen-name").textContent = hive ? hiveTitle(hive) : name;
  byId("chosen-work").textContent = hive ? workText(hive) : "";
  byId("chosen-description").textContent = hive ? describeHive(hive) : "";
}

// Whether the hub's list has the hive at `address`; null while there is no list.
export function isListed(address: string): boolean | null {
  if (hubHives.length === 0) return null;
  const hub = byId<HTMLInputElement>("hub-url").value;
  return hubHives.some((hive) => hubOrigin(joinAddress(hive, hub)) === hubOrigin(address));
}

export async function refreshJoined(): Promise<void> {
  try {
    joined = await invoke<JoinedHive[]>("joined_hives");
    joinedNote = "None yet.";
  } catch (err) {
    joinedNote = "Could not read your hives from hivectl.";
    say(`Could not read your hives from hivectl: ${err}`);
  }
}

export async function loadHives(): Promise<void> {
  const hub = byId<HTMLInputElement>("hub-url").value;
  say(LOADING);
  if (hubHives.length === 0) {
    hubNote = LOADING;
    renderHives();
  }
  try {
    const answer = await listHubHives(hub);
    if (answer === STALE) return;
    hubHives = answer;
    say(`${hubHives.length} hives on this hub.`);
  } catch (err) {
    hubHives = [];
    say(`Could not list the hub's hives: ${err}`);
  }
  hubNote = "No hives listed yet.";
  render();
  void describeHives();
}

// Look up the descriptions the list came without. Each is put in its row when
// it arrives, and dropped when another list has taken this one's place.
async function describeHives(): Promise<void> {
  const hives = hubHives;
  if (hives.length === 0) return;
  try {
    const found = channel<{ index: number; description: string }>(({ index, description }) => {
      if (hives !== hubHives || hives[index].description === description) return;
      hives[index].description = description;
      showDescription(index);
    });
    await invoke("describe_hives", { hives, found });
  } catch {
    // The rows say the project and the repository instead.
  }
}

// Only the text changes: the row, its buttons and the focus stay.
function showDescription(index: number): void {
  const line = byId("hives").children[index].querySelector<HTMLElement>(".row-desc");
  if (line) line.textContent = line.title = describeHive(hubHives[index]);
  const hub = byId<HTMLInputElement>("hub-url").value;
  const chosen = page.state?.hive ?? null;
  if (!chosen || !chosenHives(hubHives, chosen, hub)[index]) return;
  // The text in the card can take more lines, or fewer: scroll by as much, so
  // that a control below it stays under the pointer.
  const held = document.querySelector("a:hover, button:hover, input:hover, select:hover");
  const top = () => held?.getBoundingClientRect().top ?? 0;
  const before = top();
  renderChosen(chosen.hive_name);
  window.scrollBy(0, top() - before);
}

// Join a hive and make it the chosen one. Answers why it could not be joined,
// or null.
export async function join(hub: string, address: string, hive: string): Promise<string | null> {
  showNewsAfter("hub-form");
  byId("rules").hidden = false;
  say(`Joining ${hive}…`);
  try {
    const answer = await invoke<ForagerState>("join_hive", { hub, address, hive });
    page.state = answer;
    renderSidebar();
    // What was asked of the last hive goes, and the chosen hive is asked for
    // its offer of models.
    page.rulesRequest++;
    page.rules = null;
    page.accepts = null;
    void loadOffer();
    // A choice saved for this hive is what the rules are checked for below.
    showSavedChoice();
    // What was said about the last hive's role is not about this one's.
    byId("role-status").textContent = "";
    await refreshJoined();
    say(`Joined ${answer.hive?.hive_name ?? hive}.`);
    render();
    if (answer.setup.consent !== "Ok") {
      window.location.href = "consent.html";
    } else {
      // The model and effort already chosen are checked against the new hive.
      void checkRules();
      // The next step is above the list of hives: bring it onto the screen.
      byId("setup").scrollIntoView();
    }
    return null;
  } catch (err) {
    return joinFailureText(hive, err);
  }
}

async function openHiveList(hub: string): Promise<void> {
  showNewsAfter("hub-form");
  try {
    await invoke("open_hive_list", { hub });
    say("Request access on the hub's page, then come back to join once it is approved.");
  } catch (err) {
    say(`Could not open the hub's hive list: ${err}`);
  }
}
