import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The skins (ui/skin.ts, ui/skin.css) as a browser tab has them, where the
// server answers for skin.css. Its answers here are those of the real one: the
// Rust tests in crates/forager-core/src/skin compare the files with it.

const SKINS = ["hive", "hive-light", "nord", "star-trek", "terminal"] as const;
const sheet = (name: string) => readFileSync(`tests/fixtures/skins/${name}.css`, "utf8");

const hive = { hub_url: "wss://hive.example/contribute", hive_name: "example-hive" };
const state = {
  mode: "Working",
  reason: null,
  hive,
  relay: { hive_name: "example-hive", status: "working", isolation: "podman", version: "6.0.0" },
  task: {
    repository: "example-org/example-repo",
    issue_or_pr: "#123",
    elapsed_seconds: 1080,
    progress: "Running the tests",
  },
  quota: {
    tool: "Claude Code",
    percent_remaining: 28,
    reserve_percent: 25,
    window_reset_seconds: null,
  },
  quota_reserve_percent: 25,
  tool: "claude",
  setup: { consent: "Ok" },
};

declare global {
  interface Window {
    tellState?: (state: object) => void;
  }
}

/// A tab of a Forager whose skin is `worn.name`, "" for its own look. Another
/// skin is saved as the server does it, unless `refuse`.
async function tab(page: Page, file: string, worn: { name: string }, refuse = false) {
  await page.addInitScript((first) => {
    class Events extends EventTarget {
      onopen: (() => void) | null = null;
      onerror: (() => void) | null = null;
      constructor() {
        super();
        const tell = (state: object) =>
          this.dispatchEvent(new MessageEvent("forager://state", { data: JSON.stringify(state) }));
        window.tellState = tell;
        setTimeout(() => {
          this.onopen?.();
          this.dispatchEvent(new Event("open"));
          tell(first);
        });
      }
      close() {}
    }
    Object.assign(window, { EventSource: Events });
  }, state);
  await page.route("**/skin.css*", (route) =>
    route.fulfill({ contentType: "text/css", body: worn.name ? sheet(worn.name) : "" }),
  );
  await page.route("**/api/invoke/*", async (route) => {
    const command = new URL(route.request().url()).pathname.split("/").at(-1);
    const args = (route.request().postDataJSON() ?? {}) as { skin?: string };
    if (command === "update_settings" && refuse)
      return route.fulfill({ status: 422, json: "The settings could not be saved" });
    if (command === "update_settings") {
      // The service keeps the choice that follows the hive as no choice, and
      // the answer says so.
      const skin = args.skin === "of-the-hive" ? undefined : args.skin;
      worn.name = skin === "normal" ? "" : (skin ?? "");
      return route.fulfill({ json: { ...state, skin } });
    }
    if (command === "get_state") return route.fulfill({ json: state });
    if (command === "tool_models") return route.fulfill({ json: ["claude-opus-5-5"] });
    if (command === "joined_hives" || command === "list_hub_hives")
      return route.fulfill({ json: [] });
    return route.fulfill({ json: null });
  });
  await page.goto(file);
}

for (const colorScheme of ["light", "dark"] as const) {
  test.describe(colorScheme, () => {
    test.use({ colorScheme });
    for (const name of SKINS) {
      for (const file of ["simple-view.html", "choose-hive.html", "preferences.html"]) {
        test(`${name}: ${file} can be read and nothing is cut off`, async ({ page }) => {
          await page.setViewportSize({ width: 1280, height: 900 });
          await tab(page, file, { name });
          await expect(page.locator("#sidebar-state")).toHaveText(/Working/);
          const [light, dark] = sheet(name).split("@media");
          const primary = await page
            .locator("html")
            .evaluate((html) => getComputedStyle(html).getPropertyValue("--primary").trim());
          expect(colorScheme === "light" ? light : dark).toContain(`--primary: ${primary};`);
          expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
          const wide = await page.locator("html").evaluate((el) => el.scrollWidth - el.clientWidth);
          expect(wide).toBeLessThanOrEqual(0);
        });
      }
    }
  });
}

test.describe("Preferences", () => {
  test.use({ colorScheme: "dark" });

  test("a skin is chosen, saved and put on without loading the page again", async ({ page }) => {
    const worn = { name: "" };
    await tab(page, "preferences.html", worn);
    const skin = page.getByLabel("Skin", { exact: true });
    await expect(skin).toBeEnabled();
    await expect(skin).toHaveValue("of-the-hive");
    await expect(skin.locator("option:checked")).toHaveText("Same as the hive I work for");

    await page.evaluate(() => Object.assign(window, { samePage: true }));
    await skin.selectOption({ label: "Nord" });
    await expect(page.locator("#skin-status")).toHaveText("Saved.");
    // Every open tab is told the new state.
    await page.evaluate((next) => window.tellState?.(next), { ...state, skin: "nord" });
    await expect(page.locator("body")).toHaveCSS("background-color", "rgb(46, 52, 64)");
    await expect(page.locator("link[data-skin]")).toHaveCount(1);
    await expect(skin).toHaveValue("nord");
    expect(await page.evaluate(() => "samePage" in window)).toBe(true);
  });

  test("a skin that cannot be saved says so and the old choice stays", async ({ page }) => {
    await tab(page, "preferences.html", { name: "" }, true);
    const skin = page.getByLabel("Skin", { exact: true });
    await skin.selectOption("terminal");
    await expect(page.locator("#skin-status")).toHaveText(/^Could not change the skin: .*saved/);
    await expect(skin).toHaveValue("of-the-hive");
  });

  test("the Hive skin is a choice of its own, not the hive's", async ({ page }) => {
    const worn = { name: "" };
    await tab(page, "preferences.html", worn);
    const skin = page.getByLabel("Skin", { exact: true });
    await skin.selectOption({ label: "Hive" });
    await expect(page.locator("#skin-status")).toHaveText("Saved.");
    // Kept as the skin named "hive", not read as the choice that follows the
    // hive and turned back into it.
    await expect(skin).toHaveValue("hive");
    await expect(skin.locator("option:checked")).toHaveText("Hive");
    expect(worn.name).toBe("hive");
    await page.evaluate((next) => window.tellState?.(next), { ...state, skin: "hive" });
    await expect(page.locator("body")).toHaveCSS("background-color", "rgb(20, 17, 11)");
  });

  test("another hive brings its own skin", async ({ page }) => {
    const worn = { name: "" };
    await tab(page, "preferences.html", worn);
    await expect(page.locator("body")).toHaveCSS("background-color", "rgb(8, 11, 15)");
    worn.name = "terminal";
    const next = { ...state, hive: { ...hive, hub_url: "wss://other.example/contribute" } };
    await page.evaluate((next) => window.tellState?.(next), next);
    await expect(page.locator("body")).toHaveCSS("background-color", "rgb(0, 0, 0)");
  });
});

test("the page of a live session does not ask for what it is not told", async ({ page }) => {
  // As the server answers on the address of the session tabs.
  await page.route("**/api/events", (route) =>
    route.fulfill({ status: 403, json: "This tab may not do that." }),
  );
  await page.route("**/api/invoke/*", (route) => route.fulfill({ json: null }));
  const asked: string[] = [];
  page.on("request", (request) => asked.push(new URL(request.url()).pathname));
  await page.goto("session.html", { waitUntil: "networkidle" });
  await expect(page.locator("#forager-ended")).toHaveCount(0);
  expect(asked).not.toContain("/api/events");
  expect(asked).toContain("/skin.css");
});
