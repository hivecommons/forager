import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The look of the Permissions window, ui/permissions.html, in ui/app.css: one
// card per permission and an action bar with Close, in both colour schemes.

// The window as open_permissions in src-tauri/src/commands.rs opens it, and
// the smallest size of the main window.
const WINDOW = { width: 700, height: 600 };
const SMALLEST = { width: 600, height: 500 };

// The colours ui/app.css gives the page and a card in each scheme.
const COLOURS = {
  light: { page: "rgb(244, 245, 247)", card: "rgb(255, 255, 255)" },
  dark: { page: "rgb(28, 28, 30)", card: "rgb(34, 38, 45)" },
};

// Every permission has a heading in the document.
const PERMISSIONS = [...readFileSync("docs/permissions.md", "utf8").matchAll(/^## (.+)$/gm)].map(
  (match) => match[1],
);

test.use({ viewport: WINDOW });

// The page with a scripted app. Every call is kept in `window.calls`.
const open = async (page: Page) => {
  await page.addInitScript(() => {
    const calls: string[] = [];
    Object.assign(window, {
      calls,
      __TAURI__: {
        core: {
          async invoke(command: string) {
            calls.push(command);
            return null;
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  });
  await page.goto("/permissions");
  await expect(page.getByRole("article").first()).toBeVisible();
};

const calls = (page: Page) => page.evaluate(() => (window as unknown as { calls: string[] }).calls);

const close = (page: Page) =>
  page.locator(".action-bar").getByRole("button", { name: "Close", exact: true });

// The elements whose content is wider than they are, and the controls past the
// window's right edge.
const tooWide = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll("*")]
      .filter(
        (el) =>
          (el.clientWidth > 1 && el.scrollWidth > el.clientWidth) ||
          (el.matches("button, summary") && el.getBoundingClientRect().right > innerWidth),
      )
      .map((el) => `${el.tagName.toLowerCase()}#${el.id}.${el.className}`),
  );

test("each permission is a card with its name, kind, reason and closed Details", async ({
  page,
}) => {
  await open(page);
  expect(PERMISSIONS.length).toBeGreaterThan(0);

  for (const name of PERMISSIONS) {
    const card = page.locator(".card-stack").getByRole("article", { name, exact: true });
    await expect(card).toHaveCSS("border-top-left-radius", "10px");
    await expect(card.getByRole("heading", { name, exact: true, level: 2 })).toBeVisible();

    const kind = card.locator(".card-header .chip");
    await expect(kind).toHaveText(/^(filesystem|process|network|ipc)$/);
    await expect(kind).toHaveClass(`chip chip-${await kind.textContent()}`);
    await expect(card.locator("p.card-text")).toHaveText(/\w+.*\.$/);

    // The list is there, and hidden until it is asked for.
    const details = card.locator("details.disclosure");
    await expect(details.locator("li").first()).toBeHidden();
    await details.getByText("Details", { exact: true }).click();
    await expect(details.locator("li").first()).toBeVisible();
  }
  await expect(page.getByRole("article")).toHaveCount(PERMISSIONS.length);
});

test("Close is always in view and closes the window", async ({ page }) => {
  await open(page);
  await expect(close(page)).toBeInViewport({ ratio: 1 });
  await page.getByRole("article").last().scrollIntoViewIfNeeded();
  await expect(close(page)).toBeInViewport({ ratio: 1 });

  await close(page).click();
  expect(await calls(page)).toEqual(["close_permissions_window"]);
});

test("Page Down scrolls the page as soon as the window is open, behind the bar", async ({
  page,
}) => {
  await open(page);
  await expect(close(page)).toBeInViewport({ ratio: 1 });
  await page.keyboard.press("PageDown");
  await expect(page.getByRole("heading", { level: 1 })).not.toBeInViewport();
  await expect(close(page)).toBeInViewport({ ratio: 1 });
});

test("Tab goes from Help through every Details to Close, and never stops behind the bar", async ({
  page,
}) => {
  await open(page);
  const bar = page.locator(".action-bar");
  await expect(bar).toBeInViewport({ ratio: 1 });
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Help with this page" })).toBeFocused();
  for (const name of PERMISSIONS) {
    await page.keyboard.press("Tab");
    const summary = page.getByRole("article", { name, exact: true }).locator("summary");
    await expect(summary).toBeFocused();
    await expect
      .poll(async () => {
        const [control, top] = [await summary.boundingBox(), await bar.boundingBox()];
        return control!.y >= 0 && control!.y + control!.height <= top!.y;
      }, `Details of "${name}" is in view above the bar`)
      .toBe(true);
  }
  await page.keyboard.press("Tab");
  await expect(close(page)).toBeFocused();
});

for (const colorScheme of ["light", "dark"] as const) {
  for (const size of [WINDOW, SMALLEST]) {
    test(`${colorScheme} scheme, ${size.width} x ${size.height}: the page has the design, fits from side to side and is accessible`, async ({
      page,
    }) => {
      await page.emulateMedia({ colorScheme });
      await page.setViewportSize(size);
      await open(page);
      await expect(page.locator("body")).toHaveCSS("background-color", COLOURS[colorScheme].page);
      for (const card of await page.getByRole("article").all())
        await expect(card).toHaveCSS("background-color", COLOURS[colorScheme].card);
      // The app's content security policy refuses inline styles.
      await expect(page.locator("style, [style]")).toHaveCount(0);

      expect(await tooWide(page)).toEqual([]);
      expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

      // The same with every Details open.
      await page.evaluate(() => {
        for (const details of document.querySelectorAll("details")) details.open = true;
      });
      await expect(page.locator(".disclosure-body li").last()).toBeVisible();
      expect(await tooWide(page)).toEqual([]);
      expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    });
  }
}
