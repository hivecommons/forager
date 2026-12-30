import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// Where a section of Help is when Help is opened at it: at the top of what can
// be seen, with nothing of the section before it above, and marked for a moment.

// The Help window as `open_help` opens it, the main window at its smallest, and
// a small Help window.
const HELP_WINDOW = { width: 760, height: 640 };
const SMALLEST = { width: 600, height: 500 };
const SMALL_HELP_WINDOW = { width: 480, height: 320 };

const TOPICS = ["getting-started", "troubleshooting", "permissions"];
const appFile = (topic: string) => (topic === "getting-started" ? "/help" : `/help-${topic}`);

type Place = { id: string; gap: number; before: number; atEnd: boolean };

// Where the heading `id` is. `gap` is the space above it. `before` is how much
// of the block before it shows in that space. `atEnd` is whether the document
// can scroll no further.
const placeOf = (page: Page, id: string) =>
  page.evaluate((id): Place => {
    const heading = document.getElementById(id) as HTMLElement;
    const scroller = heading.closest(".main, .window-body") as HTMLElement;
    const top = scroller.getBoundingClientRect().top;
    const before = heading.previousElementSibling;
    return {
      id,
      gap: heading.getBoundingClientRect().top - top,
      before: before ? Math.max(0, before.getBoundingClientRect().bottom - top) : 0,
      atEnd: scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 1,
    };
  }, id);

// Follow a link to every section of the open page in turn, and give the places
// that are wrong. A section near the end of a document can be lower: the
// document is then at its end.
const wrongPlaces = async (page: Page) => {
  const ids = await page
    .locator("article :is(h3, h4)[id]")
    .evaluateAll((all) => all.map(({ id }) => id));
  expect(ids.length).toBeGreaterThan(5);
  const wrong: Place[] = [];
  for (const id of ids) {
    await page.evaluate((id) => (window.location.hash = id), id);
    const place = await placeOf(page, id);
    const atTop = place.gap >= 4 && place.gap <= 14 && place.before === 0;
    if (!atTop && !(place.atEnd && place.gap > 14)) wrong.push(place);
  }
  return wrong;
};

// The browser can scroll there a moment after the page is loaded.
const expectAtTop = (page: Page, id: string) =>
  expect(async () => {
    const place = await placeOf(page, id);
    expect(place.before, "of the section before is shown").toBe(0);
    expect(place.gap).toBeGreaterThanOrEqual(4);
    expect(place.gap).toBeLessThanOrEqual(14);
  }).toPass({ timeout: 5000 });

test("the Help window opens at a section with nothing of the one before it", async ({ page }) => {
  await page.setViewportSize(HELP_WINDOW);
  // What "Help with this page" asks for on Welcome and on the consent page.
  for (const section of ["1-setup-checks", "2-consent-what-forager-will-do"]) {
    await page.goto(`/help/getting-started#${section}`);
    await expectAtTop(page, section);
  }
});

test("every section of the Help window is at the top once a link leads to it", async ({ page }) => {
  for (const size of [HELP_WINDOW, SMALL_HELP_WINDOW]) {
    await page.setViewportSize(size);
    for (const topic of TOPICS) {
      await page.goto(`/help/${topic}`);
      expect(await wrongPlaces(page), `${topic} at ${size.width} x ${size.height}`).toEqual([]);
    }
  }
});

test("every section of the Help page opened from the sidebar is at the top", async ({ page }) => {
  await page.setViewportSize(SMALLEST);
  for (const topic of TOPICS) {
    await page.goto(appFile(topic));
    expect(await wrongPlaces(page), topic).toEqual([]);
  }
  // Opened at the section, not moved to it.
  await page.goto("/help#3-choosing-a-hive");
  await expectAtTop(page, "3-choosing-a-hive");
});

// Go to the section `id` and stop its mark at `part` of its time, from 0 to 1.
// 1 is after it. Gives what is drawn, and where the heading and its text are.
const markAt = (page: Page, id: string, part: number) =>
  page.evaluate(
    ([id, part]) => {
      window.location.hash = "";
      window.location.hash = id as string;
      const heading = document.getElementById(id as string) as HTMLElement;
      for (const animation of heading.getAnimations()) {
        animation.pause();
        const { duration } = animation.effect!.getComputedTiming();
        if (part === 1) animation.finish();
        else animation.currentTime = Number(duration) * (part as number);
      }
      const { backgroundColor, outlineStyle } = getComputedStyle(heading);
      const next = heading.nextElementSibling as HTMLElement;
      const box = (el: HTMLElement) => JSON.stringify(el.getBoundingClientRect());
      return { backgroundColor, outlineStyle, boxes: [box(heading), box(next)] };
    },
    [id, part] as const,
  );

const NONE = "rgba(0, 0, 0, 0)";
const MARK = { light: "rgb(233, 239, 253)", dark: "rgb(33, 48, 65)" };

for (const colorScheme of ["light", "dark"] as const) {
  test(`the section Help is opened at is marked for a moment, ${colorScheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme, reducedMotion: "no-preference" });
    for (const url of ["/help/getting-started", "/help"]) {
      await page.goto(url);
      const other = page.locator("[id='2-consent-what-forager-will-do']");
      const start = await markAt(page, "3-choosing-a-hive", 0);
      expect(start.backgroundColor).toBe(MARK[colorScheme]);
      // Forced colours take the background away and keep the outline.
      expect(start.outlineStyle).toBe("solid");
      await expect(other).toHaveCSS("background-color", NONE);
      expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

      const end = await markAt(page, "3-choosing-a-hive", 1);
      expect(end).toEqual({ backgroundColor: NONE, outlineStyle: "none", boxes: start.boxes });
    }
  });
}

test("the mark does not fade when reduced motion is asked for", async ({ page }) => {
  await page.goto("/help/getting-started");
  for (const [reducedMotion, fades] of [
    ["no-preference", true],
    ["reduce", false],
  ] as const) {
    await page.emulateMedia({ colorScheme: "light", reducedMotion });
    const late = await markAt(page, "3-choosing-a-hive", 0.9);
    expect(late.backgroundColor !== MARK.light, reducedMotion).toBe(fades);
    expect(late.backgroundColor).not.toBe(NONE);
  }
});
