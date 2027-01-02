// The session window: what one relay's AI shows, read about once a second
// while the window can be seen, and more often while the contributor is in
// control. Only then do keys go to the AI.

import { shownName } from "./relay-copies.js";
import { consoleCommand, controlCommand, logsCommand, watchCommand } from "./session-command.js";
import { LEAVE_KEY, LONGEST_PASTE, keyText, pasteText } from "./session-keys.js";
import { readScreen } from "./session-screen.js";
import type { Piece } from "./session-screen.js";
import { invoke } from "./commands.js";

interface Snapshot {
  columns: number;
  rows: number;
  cursor: [number, number] | null;
  lines: string[];
}

interface SessionView {
  relay: string;
  isolation: string | null;
  state: "live" | "stopped" | "closed" | "no_screen" | "no_answer";
  snapshot: Snapshot | null;
  control: boolean;
  /// Why control ended by itself.
  ended: "forgotten" | "lost" | null;
}

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

const setText = (id: string, text: string): void => {
  const el = byId(id);
  // A status line that is set again to the same words may be read out again.
  if (el.textContent !== text) el.textContent = text;
};

/// The wait between two looks, the one while in control, and the longest one
/// when they are slow or fail.
const PAUSE = 1_000;
const PAUSE_IN_CONTROL = 200;
const LONGEST_PAUSE = 10_000;
/// After this many looks in a row without an answer the page gives the old
/// screen up.
const PATIENCE = 3;

let failures = 0;
let looking = false;
let again = false;
let timer: number | undefined;
// The runtime the relay last ran in, so the commands stay when it stops.
let isolation: string | null = null;
// Whether its AI tool works without a screen. That stays too.
let noScreen = false;
let control = false;
// Keys not sent yet. They go one call at a time, so they stay in order. They are
// dropped when control ends.
let waiting = "";
let sending = false;

function piece({ text, columns, ...look }: Piece): Node {
  const names = (["bold", "faint", "italic", "underline", "strike"] as const).filter(
    (name) => look[name],
  );
  if (!columns && names.length === 0 && look.color === null && look.background === null)
    return document.createTextNode(text);
  const span = document.createElement("span");
  span.textContent = text;
  span.className = [...names, ...(columns ? ["cell"] : [])].join(" ");
  // Set through the style object: the content security policy refuses styles
  // written in markup.
  if (look.color !== null) span.style.color = look.color;
  if (look.background !== null) span.style.backgroundColor = look.background;
  if (columns) span.style.inlineSize = `${columns}ch`;
  return span;
}

// What each line shows, so only a line that changed is replaced and a selection
// in the others stays.
let shown: string[] = [];
// Where the cursor was.
let place = "";

function drawScreen(snapshot: Snapshot): void {
  const lines = byId("lines");
  const screen = readScreen(snapshot.lines);
  const next = screen.map((pieces) => JSON.stringify(pieces));
  const rows = lines.getElementsByClassName("screen-line");
  while (rows.length > next.length) rows[rows.length - 1].remove();
  screen.forEach((pieces, i) => {
    if (i < rows.length && shown[i] === next[i]) return;
    const row = document.createElement("div");
    row.className = "screen-line";
    row.append(...pieces.map(piece));
    if (i < rows.length) rows[i].replaceWith(row);
    else lines.append(row);
  });
  shown = next;

  document.getElementById("cursor")?.remove();
  if (snapshot.cursor === null) return;
  const [column, row] = snapshot.cursor;
  // The padding of .screen-lines comes first.
  const left = `calc(0.5rem + ${column}ch)`;
  const top = `calc(0.5rem + ${row * 1.25}em)`;
  Object.assign(byId("keys").style, { insetInlineStart: left, insetBlockStart: top });
  const cursor = document.createElement("div");
  cursor.id = "cursor";
  cursor.className = "screen-cursor";
  Object.assign(cursor.style, { insetInlineStart: left, insetBlockStart: top });
  lines.append(cursor);
  // Where the contributor types stays in view.
  if (control && place !== `${snapshot.cursor}`)
    cursor.scrollIntoView({ block: "nearest", inline: "nearest" });
  place = `${snapshot.cursor}`;
}

function clearScreen(): void {
  byId("lines").replaceChildren();
  shown = [];
}

// The screen, or the empty place for it.
function showScreen(): void {
  const empty = shown.length === 0;
  byId("screen").hidden = empty;
  byId("empty").hidden = !empty;
}

function showCommands(relay: string, closed: boolean): void {
  if (isolation === null) return;
  byId("terminal").hidden = false;
  byId("logs-part").hidden = !noScreen;
  byId("control-part").hidden = noScreen;
  byId("watch-part").hidden = closed || noScreen;
  byId("leave-tmux").hidden = closed || noScreen;
  byId("holds").hidden = closed || noScreen;
  byId("leave-console").hidden = !closed;
  setText("logs-command", logsCommand(relay));
  setText("watch-command", watchCommand(relay, isolation));
  setText("control-command", closed ? consoleCommand(relay) : controlCommand(relay, isolation));
}

// In control or watching: the buttons, the place for keys and the frame.
function showControl(next: boolean, canTake: boolean): void {
  // A button that goes away or is disabled does not keep the keyboard focus.
  const focused = document.activeElement;
  const [take, back, keys] = [byId<HTMLButtonElement>("take"), byId("back"), byId("keys")];
  take.hidden = next;
  take.disabled = !canTake;
  back.hidden = !next;
  keys.hidden = !next;
  byId("screen").toggleAttribute("data-control", next);
  // The place for keys takes the session's place in the order of the keyboard.
  byId("screen").tabIndex = next ? -1 : 0;
  if (next && !control) keys.focus();
  else if (!next && control && (focused === back || focused === keys)) {
    if (canTake) take.focus();
    else byId("terminal").querySelector("summary")?.focus();
  }
  if (!next) waiting = "";
  control = next;
}

function show(view: SessionView): void {
  const relay = shownName(view.relay);
  const waits = view.state === "no_answer" && failures < PATIENCE;
  setText("relay", relay);
  document.title = `Forager — Session of ${relay}`;
  byId("screen").setAttribute("aria-label", `Session of ${relay}`);
  isolation = view.isolation ?? isolation;
  if (view.state === "live" || view.state === "no_screen") noScreen = view.state === "no_screen";
  showCommands(view.relay, isolation === "krun");

  if (view.snapshot) {
    drawScreen(view.snapshot);
    setText(
      "seen",
      view.control
        ? "You are in control. What you type goes to the AI."
        : view.ended === "forgotten"
          ? "Watching again: for ten minutes you pressed no key."
          : view.ended === "lost"
            ? "Watching again: the session ended your control."
            : "Watching. Keys you press here do nothing.",
    );
  } else if (view.state === "stopped") {
    setText("seen", `${relay} is not running. Its session shows here when it runs again.`);
  } else if (view.state === "no_screen") {
    setText(
      "seen",
      `The AI of ${relay} works without a screen, so there is no session to show. The command below shows what the relay does.`,
    );
  } else if (view.state === "closed") {
    setText(
      "seen",
      `${relay} runs in a krun microVM, and Forager cannot look inside. Use the command below.`,
    );
  } else {
    setText(
      "seen",
      waits
        ? "The session does not answer. Connecting again…"
        : `Forager cannot read the session of ${relay}. It keeps trying. The commands below may still work.`,
    );
  }
  // While it connects again the last screen stays. Later it would only mislead.
  if (!view.snapshot && !waits) clearScreen();
  showScreen();
  byId("keys").setAttribute("aria-label", `Keys for the AI of ${relay}`);
  showControl(view.control === true, view.snapshot !== null);
}

async function look(): Promise<void> {
  // One at a time, and none while nobody can see the window.
  if (looking || document.hidden) return;
  looking = true;
  clearTimeout(timer);
  const started = performance.now();
  try {
    const view = await invoke<SessionView>("session_view");
    failures = view.state === "no_answer" ? failures + 1 : 0;
    show(view);
  } catch {
    failures += 1;
    setText("seen", "Forager's background service does not answer. Connecting again…");
    if (failures >= PATIENCE) clearScreen();
    showScreen();
  }
  const took = performance.now() - started;
  const usual = control ? PAUSE_IN_CONTROL : PAUSE;
  const pause = failures > 0 ? PAUSE * 2 ** failures : Math.max(usual, took * 4);
  looking = false;
  timer = window.setTimeout(() => void look(), again ? 0 : Math.min(pause, LONGEST_PAUSE));
  again = false;
}

// Look again at once, after what the page just did. A look under way may be
// from before it, so another follows.
function lookNow(): void {
  if (looking) again = true;
  else void look();
}

async function changeControl(command: "take_control" | "let_go", problem: string): Promise<void> {
  setText("problem", "");
  try {
    await invoke(command);
  } catch (err) {
    setText("problem", `${problem}: ${err}`);
  }
  lookNow();
}

async function send(text: string): Promise<void> {
  if (!control || text === "") return;
  waiting += text;
  if (sending) return;
  sending = true;
  setText("problem", "");
  while (waiting !== "") {
    // Two pastes in a row can be more than one call takes. No character is cut
    // in two.
    let end = LONGEST_PASTE;
    if (/[\ud800-\udbff]/.test(waiting.charAt(end - 1))) end -= 1;
    const keys = waiting.slice(0, end);
    waiting = waiting.slice(end);
    try {
      await invoke("session_keys", { keys });
    } catch (err) {
      waiting = "";
      setText("problem", `The AI did not get your last keys: ${err}`);
    }
  }
  sending = false;
  lookNow();
}

function listenForKeys(): void {
  const keys = byId<HTMLTextAreaElement>("keys");
  keys.addEventListener("keydown", (event) => {
    // An input method is at work: what it writes comes as text.
    // WebKit says so with key code 229 where isComposing is already over.
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === LEAVE_KEY) {
      event.preventDefault();
      byId("back").focus();
      return;
    }
    const { key, ctrlKey, altKey, shiftKey, metaKey } = event;
    const altGraph = event.getModifierState("AltGraph");
    const text = keyText({ key, ctrlKey, altKey, shiftKey, metaKey, altGraph });
    if (text === null) return;
    event.preventDefault();
    void send(text);
  });
  const typed = () => {
    const text = keys.value;
    keys.value = "";
    void send(pasteText(text));
  };
  keys.addEventListener("input", (event) => {
    if (!(event as InputEvent).isComposing) typed();
  });
  keys.addEventListener("compositionend", typed);
  keys.addEventListener("paste", (event) => {
    event.preventDefault();
    const text = pasteText(event.clipboardData?.getData("text/plain") ?? "");
    if (text.length > LONGEST_PASTE)
      setText("problem", `That is too long to paste: ${text.length} characters.`);
    else void send(text);
  });
  // A click on the session goes on with typing, unless it selected text.
  byId("screen").addEventListener("click", () => {
    if (control && window.getSelection()?.isCollapsed) keys.focus({ preventScroll: true });
  });
}

// Copy a command, or select it where the clipboard cannot be written.
async function copy(id: string): Promise<void> {
  const command = byId(id);
  try {
    await navigator.clipboard.writeText(command.textContent ?? "");
    setText("copied", "Copied.");
  } catch {
    window.getSelection()?.selectAllChildren(command);
    setText("copied", "The command is selected: press Ctrl+C to copy it.");
  }
}

document.addEventListener("DOMContentLoaded", () => {
  byId("copy-watch").addEventListener("click", () => void copy("watch-command"));
  byId("copy-logs").addEventListener("click", () => void copy("logs-command"));
  byId("copy-control").addEventListener("click", () => void copy("control-command"));
  listenForKeys();
  const dialog = byId<HTMLDialogElement>("take-dialog");
  byId("take").addEventListener("click", () => dialog.showModal());
  byId("take-no").addEventListener("click", () => dialog.close());
  byId("take-yes").addEventListener("click", () => {
    dialog.close();
    void changeControl("take_control", "Forager could not take control");
  });
  byId("back").addEventListener("click", () => {
    void changeControl("let_go", "Forager could not go back to watching");
  });
  document.addEventListener("visibilitychange", () => void look());
  void look();
});
