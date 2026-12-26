// The session window: what one relay's AI shows, read about once a second
// while the window can be seen. It cannot send anything to the AI.

import { consoleCommand, controlCommand, watchCommand } from "./session-command.js";
import { readScreen } from "./session-screen.js";
import type { Piece } from "./session-screen.js";
import { invoke } from "./tauri.js";

interface Snapshot {
  columns: number;
  rows: number;
  cursor: [number, number] | null;
  lines: string[];
}

interface SessionView {
  relay: string;
  isolation: string | null;
  state: "live" | "stopped" | "closed" | "no_answer";
  snapshot: Snapshot | null;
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

/// The wait between two looks, and the longest one when they are slow or fail.
const PAUSE = 1_000;
const LONGEST_PAUSE = 10_000;
/// After this many looks in a row without an answer the page gives the old
/// screen up.
const PATIENCE = 3;

let failures = 0;
let looking = false;
let timer: number | undefined;
// The runtime the relay last ran in, so the commands stay when it stops.
let isolation: string | null = null;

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
  const cursor = document.createElement("div");
  cursor.id = "cursor";
  cursor.className = "screen-cursor";
  const [column, row] = snapshot.cursor;
  // The padding of .screen-lines comes first.
  cursor.style.insetInlineStart = `calc(0.5rem + ${column}ch)`;
  cursor.style.insetBlockStart = `calc(0.5rem + ${row * 1.25}em)`;
  lines.append(cursor);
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
  byId("watch-part").hidden = closed;
  byId("leave-tmux").hidden = closed;
  byId("holds").hidden = closed;
  byId("leave-console").hidden = !closed;
  setText("watch-command", watchCommand(relay, isolation));
  setText("control-command", closed ? consoleCommand(relay) : controlCommand(relay, isolation));
}

function show(view: SessionView): void {
  const { relay } = view;
  const waits = view.state === "no_answer" && failures < PATIENCE;
  setText("relay", relay);
  document.title = `Forager — Session of ${relay}`;
  byId("screen").setAttribute("aria-label", `Session of ${relay}`);
  isolation = view.isolation ?? isolation;
  showCommands(relay, isolation === "krun");

  if (view.snapshot) {
    drawScreen(view.snapshot);
    setText("seen", "Watching. Keys you press here do nothing.");
  } else if (view.state === "stopped") {
    setText("seen", `${relay} is not running. Its session shows here when it runs again.`);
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
  const pause = failures > 0 ? PAUSE * 2 ** failures : Math.max(PAUSE, took * 4);
  looking = false;
  timer = window.setTimeout(() => void look(), Math.min(pause, LONGEST_PAUSE));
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
  byId("copy-control").addEventListener("click", () => void copy("control-command"));
  document.addEventListener("visibilitychange", () => void look());
  void look();
});
