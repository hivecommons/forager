import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The static pages of the app window design, ui/prototype/app-*.html, styled
// by ui/app.css alone. docs/design/app-window.md describes them.

interface Size {
  width: number;
  height: number;
}

// The main window as tauri.conf.json opens it, its smallest size, and the
// Permissions window.
const WINDOW: Size = { width: 800, height: 600 };
const SMALLEST: Size = { width: 600, height: 500 };
const PERMISSIONS_WINDOW: Size = { width: 700, height: 600 };

interface PrototypePage {
  file: string;
  // Has the sidebar (Status, Hives, Preferences, Help).
  sidebar: boolean;
  // Shows everything in the 800 x 600 window, with nothing to scroll.
  fitsWindow: boolean;
  // Has the list of setup checks.
  checkList?: boolean;
  // Opens in a window of its own, of this size, and must fit that too.
  alsoAt?: Size;
}

// Every prototype page under test.
const PAGES: PrototypePage[] = [
  // To put a new page under test, add its entry at the end of this list.
  // Nothing else in this file changes.
  { file: "app-status.html", sidebar: true, fitsWindow: true },
  { file: "app-status-working.html", sidebar: true, fitsWindow: true },
  { file: "app-status-paused.html", sidebar: true, fitsWindow: true },
  { file: "app-hives.html", sidebar: true, fitsWindow: false },
  { file: "app-preferences.html", sidebar: true, fitsWindow: false },
  { file: "app-help.html", sidebar: true, fitsWindow: false },
  { file: "app-welcome.html", sidebar: false, fitsWindow: true, checkList: true },
  { file: "app-welcome-needs-sign-in.html", sidebar: false, fitsWindow: true, checkList: true },
  { file: "app-permissions.html", sidebar: false, fitsWindow: false, alsoAt: PERMISSIONS_WINDOW },
];

const SCHEMES = ["light", "dark"] as const;
type Scheme = (typeof SCHEMES)[number];

// The page colour app.css sets in each scheme: proof that the scheme under
// test is the one the page is drawn in.
const PAGE_COLOUR: Record<Scheme, string> = {
  light: "rgb(244, 245, 247)",
  dark: "rgb(28, 28, 30)",
};

async function open(page: Page, file: string, scheme: Scheme, size = WINDOW): Promise<void> {
  await page.emulateMedia({ colorScheme: scheme });
  await page.setViewportSize(size);
  const response = await page.goto(`/prototype/${file}`);
  // A page that is not in the build stops here, at once, with its name.
  expect(response?.status(), `ui/prototype/${file} is not in the build`).not.toBe(404);
  await expect(page.locator("body")).toHaveCSS("background-color", PAGE_COLOUR[scheme]);
}

// What does not fit. `wide` and `tall` name the boxes whose content is
// larger than they are: the document, and every box that scrolls or clips
// (text cut with an ellipsis on purpose is left out). `cut` names the
// controls that reach past the left or right edge of the window.
async function overflow(page: Page): Promise<{ wide: string[]; tall: string[]; cut: string[] }> {
  return page.evaluate(() => {
    const name = (el: Element) =>
      `${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ""}${el.classList.length ? `.${[...el.classList].join(".")}` : ""}`;
    const boxes = [...document.querySelectorAll<HTMLElement>("*")].filter((el) => {
      if (el === document.documentElement || el === document.body) return true;
      const style = getComputedStyle(el);
      const clips = [style.overflowX, style.overflowY].some((value) => value !== "visible");
      return clips && style.textOverflow !== "ellipsis" && el.clientWidth > 1;
    });
    const controls = [
      ...document.querySelectorAll<HTMLElement>("a, button, input, select, summary, meter"),
    ].filter((el) => el.getClientRects().length > 0);
    return {
      wide: boxes.filter((el) => el.scrollWidth > el.clientWidth).map(name),
      tall: boxes.filter((el) => el.scrollHeight > el.clientHeight).map(name),
      cut: controls
        .filter((el) => {
          const box = el.getBoundingClientRect();
          return box.left < 0 || box.right > window.innerWidth;
        })
        .map(name),
    };
  });
}

for (const proto of PAGES) {
  for (const scheme of SCHEMES) {
    test.describe(`${proto.file}, ${scheme} scheme`, () => {
      test("has no accessibility violations", async ({ page }) => {
        await open(page, proto.file, scheme);
        const results = await new AxeBuilder({ page }).analyze();
        expect(results.violations).toEqual([]);
      });

      test("has no accessibility violations in the smallest window", async ({ page }) => {
        await open(page, proto.file, scheme, SMALLEST);
        const results = await new AxeBuilder({ page }).analyze();
        expect(results.violations).toEqual([]);
      });

      test("nothing overflows sideways", async ({ page }) => {
        const sizes = proto.alsoAt ? [proto.alsoAt] : [];
        for (const size of [WINDOW, SMALLEST, ...sizes]) {
          await open(page, proto.file, scheme, size);
          const found = await overflow(page);
          expect({ size, wide: found.wide, cut: found.cut }).toEqual({ size, wide: [], cut: [] });
        }
      });

      if (proto.fitsWindow) {
        test("fits the 800 x 600 window without scrolling", async ({ page }) => {
          await open(page, proto.file, scheme);
          expect((await overflow(page)).tall).toEqual([]);
        });
      }

      test("has one h1, a language, a title and one current section", async ({ page }) => {
        await open(page, proto.file, scheme);
        await expect(page.locator("h1")).toHaveCount(1);
        await expect(page.locator("html")).toHaveAttribute("lang", "en");
        await expect(page).toHaveTitle(/^Forager — .+/);
        await expect(page.locator("main")).toHaveCount(1);
        if (proto.sidebar) {
          const current = page.locator('.sidebar .nav-item[aria-current="page"]');
          await expect(current).toHaveCount(1);
          await expect(current).toHaveText((await page.locator("h1").innerText()).trim());
          await expect(page.locator(".sidebar .nav-item")).toHaveText([
            "Status",
            "Hives",
            "Preferences",
            "Help",
          ]);
        } else {
          await expect(page.locator(".sidebar")).toHaveCount(0);
        }
      });

      test("is plain HTML and CSS with real controls of a usable size", async ({ page }) => {
        await open(page, proto.file, scheme);
        // The app's content security policy allows no inline style and the
        // layout must not wait for a script.
        await expect(page.locator("script, style, [style]")).toHaveCount(0);
        await expect(
          page.locator('[role="button"], [role="link"], div[role="switch"]'),
        ).toHaveCount(0);
        // Buttons, navigation, fields and disclosures are at least 32px high.
        // Links inside a sentence are text, not targets with a size of their own.
        const small = await page
          .locator(".btn, .nav-item, select, input, summary")
          .evaluateAll((controls) =>
            controls
              .filter((el) => el.getClientRects().length > 0)
              .filter((el) => el.getBoundingClientRect().height < 32)
              .map((el) => `${el.tagName.toLowerCase()} "${el.textContent?.trim() || el.id}"`),
          );
        expect(small).toEqual([]);
      });

      if (proto.checkList) {
        test("a setup check that is still running has no accessibility violations", async ({
          page,
        }) => {
          await open(page, proto.file, scheme);
          await page.locator(".check").evaluateAll((rows) => {
            for (const row of rows) {
              row.setAttribute("data-state", "checking");
              row.querySelector(".check-status")!.textContent = "Checking…";
            }
          });
          await expect(page.locator(".check-status").first()).toHaveText("Checking…");
          const results = await new AxeBuilder({ page }).analyze();
          expect(results.violations).toEqual([]);
        });
      }
    });
  }
}

for (const scheme of SCHEMES) {
  test.describe(`app window design, ${scheme} scheme`, () => {
    test("Tab reaches the first section link and shows a focus ring", async ({ page }) => {
      await open(page, "app-status.html", scheme);
      // WebKit on macOS moves to links with Option+Tab; elsewhere Tab does.
      await page.keyboard.press(process.platform === "darwin" ? "Alt+Tab" : "Tab");
      const first = page.locator(".sidebar .nav-item").first();
      await expect(first).toBeFocused();
      await expect(first).toHaveText("Status");
      const ring = await first.evaluate((el) => {
        const style = getComputedStyle(el);
        return {
          outline: style.outlineStyle !== "none" ? parseFloat(style.outlineWidth) : 0,
          outlineColour: style.outlineColor,
          shadow: style.boxShadow,
        };
      });
      expect(ring.outline > 0 || ring.shadow !== "none").toBe(true);
      // The ring is the scheme's own focus colour, not the browser's default.
      expect(ring.outlineColour).toBe(
        scheme === "dark" ? "rgb(147, 197, 253)" : "rgb(29, 78, 216)",
      );
    });

    test("the sidebar keeps its link names when it narrows to icons", async ({ page }) => {
      await open(page, "app-status.html", scheme, SMALLEST);
      const sidebar = page.locator(".sidebar");
      expect((await sidebar.boundingBox())?.width).toBeLessThan(60);
      for (const name of ["Status", "Hives", "Preferences", "Help"]) {
        await expect(sidebar.getByRole("link", { name, exact: true })).toBeVisible();
      }
    });

    test("an open disclosure and a switched-on switch have no accessibility violations", async ({
      page,
    }) => {
      await open(page, "app-status.html", scheme);
      await page.locator("summary").click();
      await expect(page.locator("details")).toHaveAttribute("open", "");
      await page.getByRole("switch", { name: "Stop after the current task" }).check();
      const results = await new AxeBuilder({ page }).analyze();
      expect(results.violations).toEqual([]);
      expect((await overflow(page)).tall).toEqual([]);
    });
  });
}
