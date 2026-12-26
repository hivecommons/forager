import assert from "node:assert/strict";
import { test } from "node:test";

import { keyText, pasteText } from "./session-keys.ts";

/// What "Ctrl+Shift+x" sends.
const sent = (keys: string, altGraph = false) => {
  const parts = keys.split("+");
  const key = parts.pop() || "+";
  return keyText({
    key: key === "Space" ? " " : key,
    ctrlKey: parts.includes("Ctrl"),
    altKey: parts.includes("Alt"),
    shiftKey: parts.includes("Shift"),
    metaKey: parts.includes("Meta"),
    altGraph,
  });
};

test("keys send what a terminal sends for them", () => {
  const expected: Record<string, string> = {
    Enter: "\r",
    "Shift+Enter": "\x1b\r",
    Backspace: "\x7f",
    "Alt+Backspace": "\x1b\x7f",
    Tab: "\t",
    "Shift+Tab": "\x1b[Z",
    Escape: "\x1b",
    ArrowUp: "\x1b[A",
    "Ctrl+ArrowLeft": "\x1b[1;5D",
    "Shift+Alt+End": "\x1b[1;4F",
    Home: "\x1b[H",
    Delete: "\x1b[3~",
    "Ctrl+Delete": "\x1b[3;5~",
    PageUp: "\x1b[5~",
    F1: "\x1bOP",
    F5: "\x1b[15~",
    "Ctrl+c": "\x03",
    "Ctrl+Z": "\x1a",
    "Ctrl+[": "\x1b",
    "Ctrl+Space": "\0",
    "Alt+b": "\x1bb",
    "Alt+é": "\x1bé",
  };
  assert.deepEqual(
    Object.fromEntries(Object.keys(expected).map((keys) => [keys, sent(keys)])),
    expected,
  );
});

test("text, pasting and the keys of the window and the desktop are left alone", () => {
  for (const keys of [
    "a",
    "Z",
    "é",
    "Space",
    "Ctrl+v",
    "Ctrl+Shift+C",
    "Ctrl+1",
    "Meta+l",
    "F6",
    "Shift+F6",
    "Shift",
    "Control",
    "Dead",
    "Process",
    "AudioVolumeUp",
    "Ctrl+Tab",
  ])
    // prettier-ignore
    assert.equal(sent(keys), null, keys);
  // AltGr, which some systems report as Ctrl and Alt, writes characters.
  assert.equal(sent("Ctrl+Alt+@", true), null);
});

test("a paste keeps its lines and no other control character", () => {
  assert.equal(pasteText("one\r\ntwo\rthree\tfour\n"), "one\ntwo\nthree\tfour\n");
  assert.equal(pasteText("a\x1b[201~b\x03\x00\x7f\x9bc 🐝é"), "a[201~bc 🐝é");
});
