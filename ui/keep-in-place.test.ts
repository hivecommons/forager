// keepInPlace: a button stays under the pointer while the text above it
// changes, until it is clicked. The page is faked: a button whose place in
// the page is a number, a window that records how it was scrolled, and an
// observer that the test fires by hand.

import assert from "node:assert/strict";
import { test } from "node:test";
import { keepInPlace } from "./keep-in-place.ts";

type Listener = () => void;

function fakePage(innerHeight = 600) {
  const listeners = new Map<string, Listener[]>();
  const on = (type: string, fn: Listener) =>
    listeners.set(type, [...(listeners.get(type) ?? []), fn]);
  const fire = (target: string, type: string) =>
    (listeners.get(`${target}:${type}`) ?? []).forEach((fn) => fn());
  const page = { buttonTop: 300, scrollY: 0, scrolls: [] as number[] };
  const button = {
    offsetHeight: 40,
    getBoundingClientRect: () => ({ top: page.buttonTop - page.scrollY }),
    addEventListener: (type: string, fn: Listener) => on(`button:${type}`, fn),
  };
  const section = { addEventListener: (type: string, fn: Listener) => on(`section:${type}`, fn) };
  let observe: Listener = () => {};
  const body = { style: { minHeight: "" } };
  Object.assign(globalThis, {
    window: {
      get scrollY() {
        return page.scrollY;
      },
      innerHeight,
      addEventListener: (type: string, fn: Listener) => on(`window:${type}`, fn),
      scrollBy: (_x: number, y: number) => {
        page.scrolls.push(y);
        page.scrollY += y;
      },
    },
    document: { body },
    MutationObserver: class {
      constructor(fn: Listener) {
        observe = fn;
      }
      observe() {}
    },
  });
  keepInPlace(button as unknown as HTMLElement, section as unknown as HTMLElement);
  return { page, body, fire, change: () => observe() };
}

test("nothing is scrolled before something in the section is used", () => {
  const { page, change } = fakePage();
  page.buttonTop += 50;
  change();
  assert.deepEqual(page.scrolls, []);
});

test("a text that pushes the button down scrolls the page by as much", () => {
  const { page, body, fire, change } = fakePage();
  fire("section", "focusin");
  page.buttonTop += 50;
  change();
  assert.deepEqual(page.scrolls, [50]);
  assert.equal(page.scrollY, 50);
  assert.equal(body.style.minHeight, "650px");
  // The button is where it was in the window, and a second change is measured from there.
  page.buttonTop -= 20;
  change();
  assert.deepEqual(page.scrolls, [50, -20]);
});

test("a change that does not move the button scrolls nothing", () => {
  const { page, fire, change } = fakePage();
  fire("section", "focusin");
  change();
  assert.deepEqual(page.scrolls, []);
});

test("after the click the page is left to the click's own code", () => {
  const { page, fire, change } = fakePage();
  fire("section", "focusin");
  fire("button", "click");
  page.buttonTop += 50;
  change();
  assert.deepEqual(page.scrolls, []);
});

test("a button out of the window is not followed", () => {
  const { page, fire, change } = fakePage(600);
  page.buttonTop = 900;
  fire("section", "focusin");
  page.buttonTop += 50;
  change();
  assert.deepEqual(page.scrolls, []);
});

test("code that also scrolled has put the page where it wants it", () => {
  const { page, fire, change } = fakePage();
  fire("section", "focusin");
  page.buttonTop += 50;
  page.scrollY += 10;
  change();
  assert.deepEqual(page.scrolls, []);
});
