// The choose-hive screen's box for a hive's own address, for a hive that is
// not on the hub: asking what answers there, and joining it. Also what the
// chosen hive's card says about such a hive.

import { foundNotes, joinFailureText, latestOnly, openWorkText, STALE } from "./hive-choice.js";
import type { FoundHive } from "./hive-choice.js";
import { HTTP_REMEMBERED, httpWarning } from "./http-warning.js";
import { linkedHive } from "./linked-hive.js";
import { invoke } from "./tauri.js";
import { byId, isListed, join, page, renderSetup, say } from "./choose-hive.js";
import type { ForagerState } from "./choose-hive.js";

const HINT =
  "For a hive that is not on the hub, such as one you run yourself. Its owner can give you the address.";
const find = latestOnly((address: string) => invoke<FoundHive>("find_hive", { address }));

function note(text: string, failed = false): void {
  byId("address-note").textContent = text;
  byId("address-note").classList.toggle("text-danger", failed);
}

export const chip = (text: string, kind = ""): HTMLElement =>
  Object.assign(document.createElement("span"), {
    className: `chip ${kind}`.trim(),
    textContent: text,
  });

// The parts of the page make their buttons and lines of text with these.
export const pushButton = (text: string, kind: string, press: () => void): HTMLButtonElement => {
  const made = document.createElement("button");
  made.type = "button";
  made.className = `btn ${kind}`.trim();
  made.textContent = text;
  made.addEventListener("click", press);
  return made;
};

export const textLine = (text: string, className: string): HTMLElement =>
  Object.assign(document.createElement("p"), { className, textContent: text });

function clear(): void {
  byId("found").replaceChildren();
}

interface Wanted {
  name: string;
  address: string;
  // The address is without encryption, and that is not accepted yet.
  asks: boolean;
  // What the button that joins says.
  label: string;
  // Say how the join goes; `failed` when it did not work.
  note(text: string, failed?: boolean): void;
  cancel(): void;
  done(): void;
}

// What comes before a join: the warning when it `asks`, Cancel, and the
// button that joins.
export function joinParts(wanted: Wanted): HTMLElement[] {
  const { name, address, asks, note } = wanted;
  const warning = asks ? httpWarning(() => (go.disabled = !warning?.tick.checked)) : null;
  const go = pushButton(wanted.label, "btn-primary", async () => {
    go.disabled = true;
    // The box that was ticked is what is saved.
    if (warning) warning.tick.disabled = true;
    note(`Joining ${name}…`);
    let failed: string | null = null;
    if (asks)
      await invoke<ForagerState>("accept_http", { hive: name, address }).catch((err) => {
        failed = `Could not save that you accept this connection: ${err}`;
      });
    if (failed === null) {
      // The error the service refused the join with, code beside words.
      const error = await join(address, address, name);
      if (error !== null) failed = joinFailureText(name, error);
    }
    if (failed === null) return wanted.done();
    say("");
    note(failed, true);
    go.disabled = false;
    if (warning) warning.tick.disabled = false;
    go.focus();
  });
  go.disabled = asks;
  const foot = document.createElement("div");
  foot.className = "card-foot";
  const remembered = textLine(asks ? HTTP_REMEMBERED : "", "hint");
  foot.append(remembered, pushButton("Cancel", "", wanted.cancel), go);
  return warning ? [warning.box, foot] : [foot];
}

// The hive that answered, and what to accept before it is joined.
function showFound(found: FoundHive): void {
  const card = document.createElement("div");
  card.className = "card found-card";
  const header = document.createElement("div");
  header.className = "card-header";
  const title = document.createElement("h3");
  title.className = "card-title";
  title.textContent = found.name;
  title.tabIndex = -1;
  const listed = isListed(found.address);
  header.append(title);
  if (!listed) header.append(chip("Not on the hub"));
  header.append(textLine(openWorkText(found.open_work), "card-meta"));
  const address = document.createElement("p");
  address.className = "card-text";
  address.append(Object.assign(document.createElement("code"), { textContent: found.shown }));
  card.append(
    header,
    address,
    ...foundNotes(found, listed).map((text) => textLine(text, "card-text")),
  );

  card.append(
    ...joinParts({
      name: found.name,
      address: found.address,
      asks: found.http && !found.accepted,
      label: found.joined ? `Work for ${found.name}` : "Join",
      note,
      cancel: () => {
        clear();
        note(HINT);
        byId("hive-address").focus();
      },
      done: () => {
        clear();
        note(HINT);
        byId<HTMLInputElement>("hive-address").value = "";
      },
    }),
  );
  byId("found").replaceChildren(card);
  title.focus();
}

export function wireAddress(): void {
  const box = byId<HTMLInputElement>("hive-address");
  byId("address-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    clear();
    note("Asking that address…");
    try {
      const found = await find(box.value);
      if (found === STALE) return;
      note(HINT);
      showFound(found);
    } catch (err) {
      note(fromLink ? `The link did not lead to a hive: ${err}` : `${err}`, true);
      // The box is below the list of hives, where nobody the link brought
      // looks. A hive that is found takes the focus, which scrolls to it.
      if (fromLink) byId("address-note").scrollIntoView({ block: "center" });
    }
  });
  // What was found is not at the address being typed.
  box.addEventListener("input", () => {
    clear();
    note(HINT);
    // What is asked from here on is the contributor's own typing, not a link.
    fromLink = false;
  });
}

// Whether the hive being asked is one a link named, so that a link whose
// hive is not valid, or that does not answer, says it was the link's.
let fromLink = false;

// Open the hive a link named (`?hive=…` in the page's address) as if its
// address was typed: asked, and shown with the button that joins it. The
// link only points — joining stays the contributor's own act — and a hive
// that is not valid, or that does not answer, gets the message above.
export function openLinkedHive(): void {
  const hive = linkedHive(window.location.search);
  if (hive === null) return;
  fromLink = true;
  byId<HTMLInputElement>("hive-address").value = hive;
  byId<HTMLFormElement>("address-form").requestSubmit();
}

// What a chosen hive that is not on the hub said about itself, asked once for
// each address. The list of the hub's hives has nothing about it.
let about: { address: string; hive: FoundHive | null } | null = null;

function aboutChosen(address: string): FoundHive | null {
  if (about?.address === address) return about.hive;
  const asked: typeof about = { address, hive: null };
  about = asked;
  void invoke<FoundHive>("find_hive", { address })
    .then((hive) => {
      asked.hive = hive;
      if (about === asked) renderSetup();
    })
    // The card says less.
    .catch(() => {});
  return null;
}

export const isHttp = (address: string): boolean => /^(http|ws):/i.test(address);

// A hive's address the way a contributor types it.
export const shownAddress = (address: string): string =>
  address.replace(/^ws/i, "http").replace(/\/contribute\/?$/, "");

let warning: { hive: string; box: HTMLElement; tick: HTMLInputElement } | null = null;

// Whether Start waits for the box of the warning to be ticked.
export function startWaitsForHttp(): boolean {
  return Boolean(page.state?.http_unaccepted) && !warning?.tick.checked;
}

// The chosen hive's card: that it is not on the hub, and the warning before
// Start when its address is without encryption and that is not accepted.
export function renderChosenAddress(): void {
  const hive = page.state?.hive ?? null;
  if (hive === null) return;
  const { hub_url: address, hive_name: name } = hive;
  const http = isHttp(address);
  const off = isListed(address) === false;
  const chips = off ? [chip("Not on the hub")] : [];
  if (http && !page.state?.http_unaccepted) chips.push(chip("Not encrypted", "chip-warning"));
  byId("chosen-chips").replaceChildren(...chips);
  byId("chosen-address").textContent = off || http ? shownAddress(address) : "";
  if (off) {
    const said = aboutChosen(address);
    byId("chosen-work").textContent = said ? openWorkText(said.open_work) : "";
    byId("chosen-description").textContent = said?.description ?? "";
  }
  if (!page.state?.http_unaccepted) {
    warning = null;
    byId("chosen-warning").replaceChildren();
  } else if (warning?.hive !== `${name} ${address}`) {
    warning = { hive: `${name} ${address}`, ...httpWarning(renderSetup) };
    byId("chosen-warning").replaceChildren(
      warning.box,
      textLine(HTTP_REMEMBERED, "hint card-hint"),
    );
  }
}
