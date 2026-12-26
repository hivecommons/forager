// What the keys of the keyboard send to a terminal program, as xterm sends it.
// Kept free of the DOM for tests.

export interface Key {
  key: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
  /// AltGr writes characters: it is not Ctrl or Alt.
  altGraph: boolean;
}

/// The key that takes the keyboard out of the session.
export const LEAVE_KEY = "F6";

/// The most characters of one paste.
export const LONGEST_PASTE = 16_000;

const CURSOR: Record<string, string> = {
  ArrowUp: "A", ArrowDown: "B", ArrowRight: "C", ArrowLeft: "D", End: "F", Home: "H",
}; // prettier-ignore
const NUMBERED: Record<string, number> = {
  Insert: 2, Delete: 3, PageUp: 5, PageDown: 6,
  F5: 15, F7: 18, F8: 19, F9: 20, F10: 21, F11: 23, F12: 24,
}; // prettier-ignore
const FUNCTION: Record<string, string> = { F1: "P", F2: "Q", F3: "R", F4: "S" };

/// The characters `key` sends, or null when it is not a key of its own here:
/// a character that comes as text, a paste, or a key of the desktop.
export function keyText(key: Key): string | null {
  const ctrl = key.ctrlKey && !key.altGraph;
  const alt = key.altKey && !key.altGraph;
  if (key.metaKey || key.key === LEAVE_KEY) return null;
  const modifiers = 1 + (key.shiftKey ? 1 : 0) + (alt ? 2 : 0) + (ctrl ? 4 : 0);
  const escape = alt ? "\x1b" : "";
  switch (key.key) {
    case "Enter":
      // With Shift or Alt a new line in the text, as Claude Code takes it.
      return key.shiftKey || alt ? "\x1b\r" : "\r";
    case "Backspace":
      return escape + (ctrl ? "\b" : "\x7f");
    case "Tab":
      return ctrl || alt ? null : key.shiftKey ? "\x1b[Z" : "\t";
    case "Escape":
      return escape + "\x1b";
  }
  if (key.key in CURSOR)
    return modifiers === 1 ? `\x1b[${CURSOR[key.key]}` : `\x1b[1;${modifiers}${CURSOR[key.key]}`;
  if (key.key in NUMBERED)
    return modifiers === 1
      ? `\x1b[${NUMBERED[key.key]}~`
      : `\x1b[${NUMBERED[key.key]};${modifiers}~`;
  if (key.key in FUNCTION)
    return modifiers === 1
      ? `\x1bO${FUNCTION[key.key]}`
      : `\x1b[1;${modifiers}${FUNCTION[key.key]}`;
  if ([...key.key].length !== 1) return null;
  if (ctrl) {
    // Ctrl+V pastes, and Ctrl+Shift belongs to the window.
    if (key.shiftKey || key.key.toLowerCase() === "v") return null;
    if (key.key === " ") return escape + "\0";
    const code = key.key.toUpperCase().charCodeAt(0);
    return code >= 0x40 && code <= 0x5f ? escape + String.fromCharCode(code - 0x40) : null;
  }
  return alt ? escape + key.key : null;
}

/// What a paste of `text` sends: its lines, and no other control character, so
/// that a copied escape sequence is no key.
export function pasteText(text: string): string {
  return text.replace(/\r\n?/g, "\n").replace(/[\x00-\x08\x0b-\x1f\x7f-\x9f]/g, "");
}
