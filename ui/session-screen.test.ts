import assert from "node:assert/strict";
import { test } from "node:test";

import { readScreen } from "./session-screen.ts";

const text = (...lines: string[]) =>
  readScreen(lines).map((pieces) => pieces.map((piece) => piece.text).join(""));

/// The pieces of one line, each as its text and what differs from plain text.
const look = (line: string) =>
  readScreen([line])[0].map((piece) => {
    const { text, ...rest } = piece;
    const set = Object.entries(rest).filter(([, value]) => value !== null && value !== false);
    return set.length ? [text, Object.fromEntries(set)] : text;
  });

test("colours and plain attributes are read, as tmux writes them", () => {
  assert.deepEqual(
    look(
      "\x1b[1m\x1b[31mred\x1b[0m\x1b[39m\x1b[49m \x1b[38;5;208m208\x1b[39m \x1b[48;2;10;200;30mtrue",
    ),
    [
      ["red", { color: "#f07178", bold: true }],
      " ",
      ["208", { color: "rgb(255, 135, 0)" }],
      " ",
      ["true", { background: "rgb(10, 200, 30)" }],
    ],
  );
  assert.deepEqual(look("\x1b[3;4:3mboth\x1b[23mline\x1b[24mnone \x1b[2;9mfaint"), [
    ["both", { italic: true, underline: true }],
    ["line", { underline: true }],
    "none ",
    ["faint", { faint: true, strike: true }],
  ]);
  assert.deepEqual(look("\x1b[92;104mbright"), [
    ["bright", { color: "#b5e08f", background: "#8cc6ff" }],
  ]);
  assert.deepEqual(look("\x1b[7mswapped \x1b[31mred"), [
    ["swapped ", { color: "var(--screen)", background: "var(--screen-text)" }],
    ["red", { color: "var(--screen)", background: "#f07178" }],
  ]);
});

test("a colour goes on into the next line until it is changed", () => {
  const [, second, third] = readScreen(["\x1b[44mone", "two\x1b[49m", "three"]);
  assert.equal(second[0].background, "#6cb2f7");
  assert.equal(third[0].background, null);
});

test("colours that are none, and numbers without an end, change nothing", () => {
  for (const line of ["\x1b[38;5;999mx", "\x1b[38;2;1;2;999mx", "\x1b[38;2;1mx", "\x1b[38mx"])
    assert.deepEqual(look(line), ["x"], JSON.stringify(line));
  assert.deepEqual(text(`\x1b[${"1;".repeat(50_000)}mx`), ["x"]);
});

test("sequences that would do more than colour text are dropped with their text", () => {
  assert.deepEqual(
    text(
      "a\x1b]8;;https://evil.example/\x1b\\link\x1b]8;;\x1b\\b",
      "a\x1b]52;c;ZXZpbA==\x07b",
      "a\x1b]0;evil title\x07b",
      "a\x1b[6n\x1b[c\x1b[>0q\x1b[?2004h\x1b[2J\x1b[10;10Hb",
      "a\x1bP+q544e\x1b\\\x1b_evil\x1b\\\x1b^evil\x1b\\b",
      "a\x1bc\x1b(0\x1b7b",
      "a\x1b]52;c;never ends",
      "a\x1b[31",
      "a\x1b",
      "a\x00\x07\x08\x7f\x9b\x9db",
    ),
    ["alinkb", "ab", "ab", "ab", "ab", "ab", "a", "a", "a", "ab"],
  );
});

test("hidden text is not shown, and markup is text", () => {
  assert.deepEqual(text("\x1b[8msecret\x1b[28m <b onclick=x>&amp;"), ["       <b onclick=x>&amp;"]);
});

test("a very long line ends, and a broken character does no harm", () => {
  assert.equal(text("x".repeat(1_000_000))[0].length, 1000);
  assert.deepEqual(text("bad \ufffd\ufffd end \ud800"), ["bad \ufffd\ufffd end \ud800"]);
});

test("characters a font may draw at another width have their columns", () => {
  assert.deepEqual(look("⏺ 你🐝 e\u0301 ┌─┐"), [
    ["⏺", { columns: 1 }],
    " ",
    ["你", { columns: 2 }],
    ["🐝", { columns: 2 }],
    " e\u0301 ┌─┐",
  ]);
  assert.deepEqual(look("👩\u200d💻"), [
    ["👩\u200d", { columns: 2 }],
    ["💻", { columns: 2 }],
  ]);
});

test("the letters a program draws lines with become lines", () => {
  assert.deepEqual(text("\x0elqk\x0f lqk \x0ex\x0f"), ["┌─┐ lqk │"]);
});
