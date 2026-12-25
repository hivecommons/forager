// Turns the lines of a session's screen into pieces of plain text with their
// colours. The text is whatever an AI put on its screen: only colours and
// plain attributes are read from its escape sequences, every other one is
// dropped, and nothing here makes HTML of it. Kept free of the DOM for tests.

export interface Piece {
  text: string;
  /// CSS colours; null is the screen's own.
  color: string | null;
  background: string | null;
  bold: boolean;
  faint: boolean;
  italic: boolean;
  underline: boolean;
  strike: boolean;
  /// How many columns one character takes that a font may draw at another
  /// width; null for text every monospace font draws right.
  columns: 1 | 2 | null;
}

/// No real screen is wider.
const MAX_COLUMNS = 1000;

const BASE = [
  "#3b4048", "#f07178", "#98c379", "#e5c07b", "#6cb2f7", "#d38aea", "#56b6c2", "#d7dae0",
  "#8b93a1", "#ff8b92", "#b5e08f", "#ffd68a", "#8cc6ff", "#e6a6fb", "#7fdbe6", "#ffffff",
]; // prettier-ignore

/// The colour `index` of the 256 a terminal has.
function indexed(index: number): string | null {
  if (!(index >= 0 && index <= 255)) return null;
  if (index < 16) return BASE[index];
  if (index >= 232) {
    const grey = 8 + (index - 232) * 10;
    return `rgb(${grey}, ${grey}, ${grey})`;
  }
  const level = (value: number) => (value === 0 ? 0 : 55 + value * 40);
  const cube = index - 16;
  return `rgb(${level(Math.floor(cube / 36))}, ${level(Math.floor(cube / 6) % 6)}, ${level(cube % 6)})`;
}

interface Style {
  fg: string | null;
  bg: string | null;
  bold: boolean;
  faint: boolean;
  italic: boolean;
  underline: boolean;
  strike: boolean;
  inverse: boolean;
  hidden: boolean;
}

const PLAIN: Style = {
  fg: null,
  bg: null,
  bold: false,
  faint: false,
  italic: false,
  underline: false,
  strike: false,
  inverse: false,
  hidden: false,
};

/// `style` after the numbers of one "ESC [ … m".
function styled(style: Style, numbers: string): Style {
  const next = { ...style };
  // "4:3" is one kind of underline: only its first number matters.
  const codes = numbers.split(";").map((code) => Number(code.split(":")[0]));
  for (let i = 0; i < codes.length; i++) {
    const code = codes[i];
    if (code === 38 || code === 48) {
      let colour: string | null = null;
      if (codes[i + 1] === 5) {
        colour = indexed(codes[i + 2]);
        i += 2;
      } else if (codes[i + 1] === 2) {
        const parts = codes.slice(i + 2, i + 5);
        if (parts.length === 3 && parts.every((part) => part >= 0 && part <= 255))
          colour = `rgb(${parts.join(", ")})`;
        i += 4;
      }
      if (code === 38) next.fg = colour;
      else next.bg = colour;
    } else if (code === 0) Object.assign(next, PLAIN);
    else if (code === 1) next.bold = true;
    else if (code === 2) next.faint = true;
    else if (code === 3) next.italic = true;
    else if (code === 4) next.underline = numbers !== "4:0";
    else if (code === 7) next.inverse = true;
    else if (code === 8) next.hidden = true;
    else if (code === 9) next.strike = true;
    else if (code === 22) next.bold = next.faint = false;
    else if (code === 23) next.italic = false;
    else if (code === 24) next.underline = false;
    else if (code === 27) next.inverse = false;
    else if (code === 28) next.hidden = false;
    else if (code === 29) next.strike = false;
    else if (code >= 30 && code <= 37) next.fg = indexed(code - 30);
    else if (code === 39) next.fg = null;
    else if (code >= 40 && code <= 47) next.bg = indexed(code - 40);
    else if (code === 49) next.bg = null;
    else if (code >= 90 && code <= 97) next.fg = indexed(code - 82);
    else if (code >= 100 && code <= 107) next.bg = indexed(code - 92);
  }
  return next;
}

/// In this order: colours, any other escape sequence (one that talks to the
/// terminal with its text, one with numbers, a short one), control characters.
const SEQUENCE =
  /\x1b\[([\d;:]*)m|\x1b[\]PX^_][^\x07\x1b]*(?:\x07|\x1b\\)?|\x1b\[[0-?]*[ -/]*[@-~]?|\x1b[ -/]*[0-~]?|[\x00-\x1f\x7f-\x9f]/g; // prettier-ignore

/// What the letters stand for while a program draws lines with them.
const LINES: Record<string, string> = {
  j: "┘", k: "┐", l: "┌", m: "└", n: "┼", q: "─", t: "├", u: "┤", v: "┴", w: "┬", x: "│",
  a: "▒", "`": "◆", f: "°", g: "±", "~": "·", o: "⎺", p: "⎻", r: "⎼", s: "⎽",
}; // prettier-ignore

/// Characters that take no column of their own.
const JOINS = /^[\p{Mark}\p{Cf}\u{1f3fb}-\u{1f3ff}]$/u;
/// Characters that take two.
const WIDE =
  /^[\p{Script=Han}\p{Script=Hangul}\p{Script=Hiragana}\p{Script=Katakana}\p{Emoji_Presentation}\u3000-\u303e\uff01-\uff60\uffe0-\uffe6]$/u;
/// Text whose width every monospace font has right: Latin, lines and blocks.
const EVEN = /^[\u0020-\u024f\u2500-\u259f]$/;

/// The text in `text`, split where a character needs its columns said.
function split(text: string): { text: string; columns: 1 | 2 | null }[] {
  const parts: { text: string; columns: 1 | 2 | null }[] = [];
  for (const char of text) {
    const last = parts.at(-1);
    if (last && JOINS.test(char)) last.text += char;
    else if (EVEN.test(char)) {
      if (last?.columns === null) last.text += char;
      else parts.push({ text: char, columns: null });
    } else parts.push({ text: char, columns: WIDE.test(char) ? 2 : 1 });
  }
  return parts;
}

/// The pieces of each of `lines`. A colour goes on until it is changed, into
/// the next line too.
export function readScreen(lines: string[]): Piece[][] {
  let style = PLAIN;
  let drawing = false;
  return lines.map((line) => {
    const pieces: Piece[] = [];
    let room = MAX_COLUMNS;
    const add = (raw: string) => {
      if (raw === "" || room <= 0) return;
      let text = raw.slice(0, room);
      room -= text.length;
      if (drawing) text = text.replace(/[`-~]/g, (char) => LINES[char] ?? char);
      if (style.hidden) text = " ".repeat(text.length);
      const [front, back] = style.inverse
        ? [style.bg ?? "var(--screen)", style.fg ?? "var(--screen-text)"]
        : [style.fg, style.bg];
      const { bold, faint, italic, underline, strike } = style;
      for (const part of split(text))
        pieces.push({
          ...part,
          color: front,
          background: back,
          bold,
          faint,
          italic,
          underline,
          strike,
        });
    };
    let from = 0;
    for (const match of line.matchAll(SEQUENCE)) {
      add(line.slice(from, match.index));
      from = match.index + match[0].length;
      if (match[1] !== undefined) style = styled(style, match[1]);
      else if (match[0] === "\x0e") drawing = true;
      else if (match[0] === "\x0f") drawing = false;
    }
    add(line.slice(from));
    return pieces;
  });
}
