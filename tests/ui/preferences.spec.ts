import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The Preferences page, ui/preferences.html: each setting shows its saved value
// and is saved when it is changed, and the page has the look of ui/app.css.

const SCHEMES = ["light", "dark"] as const;

// The page colour app.css sets in each scheme.
const PAGE_COLOUR = { light: "rgb(244, 245, 247)", dark: "rgb(28, 28, 30)" };

// The main window as tauri.conf.json opens it, and its smallest size.
const WINDOW = { width: 800, height: 600 };
const SMALLEST = { width: 600, height: 500 };

const opus = { model: "claude-opus-5-5", effort: "high" };
const idle = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  hive: { hub_url: "https://alpha.example", hive_name: "alpha" },
  quota_reserve_percent: 30,
  relay_model: opus,
  relay_role: "reviewer",
};
const noHive = { ...idle, hive: null, relay_model: null, relay_role: null };
const working = {
  ...idle,
  mode: "Working",
  relay: { isolation: "podman", status: "working", role: "reviewer", model: opus },
  task: { repository: "example-org/example-repo", issue_or_pr: "#123", elapsed_seconds: 60 },
};
// Names longer than the window is wide, with nowhere to break them.
const long = {
  ...idle,
  hive: { hub_url: "https://alpha.example", hive_name: "a-long-hive-name-".repeat(6) },
  relay_model: { model: "claude-model-".repeat(10), effort: "high" },
  relay_role: "r".repeat(64),
};

const ready = {
  container_runtime: "Ok",
  hivectl: "Ok",
  github_signin: "Ok",
  claude_signin: "Ok",
};
const twoMissing = {
  ...ready,
  container_runtime: { Missing: { fix: "Install Podman." } },
  github_signin: { Missing: { fix: "Sign in to GitHub in your browser." } },
};

// The page with a scripted service that has `state` (without one it does not
// answer) and keeps what it is given. The hive refuses the effort "low" and
// the model "claude-haiku-5-5". A command in `fails` fails with the text given.
// Every call is kept in `window.calls` with its arguments.
const open = async (
  page: Page,
  state: object | null,
  {
    checks = ready,
    fails = {},
    build = null,
  }: { checks?: object; fails?: Record<string, string>; build?: object | null } = {},
) => {
  await page.addInitScript(
    ({ state, checks, fails, build }) => {
      const calls: [string, unknown][] = [];
      const handlers = new Map<string, ((event: { payload: unknown }) => void)[]>();
      const service = { state, checks, fails, build };
      const change = (part: object) => (service.state = { ...service.state, ...part });
      const run = (command: string, args: Record<string, string>) => {
        switch (command) {
          case "get_state":
            if (service.state === null) throw "no answer";
            return service.state;
          case "run_setup_checks_cmd":
            return service.checks;
          case "plugin:app|version":
            return "1.2.3";
          case "build_commit":
            return service.build;
          case "offered_models":
            return { models: ["claude-opus-5-5", "claude-sonnet-5-5"], all_answered: true };
          case "check_hive_rules": {
            const refused = args.model === "claude-haiku-5-5" || args.effort === "low";
            return {
              can_start: args.model !== "" && !refused,
              why: `The hive refuses ${args.model} with effort ${args.effort}.`,
              accepted_models: ["claude-opus-5-5", "claude-sonnet-5-5"],
              min_effort: "medium",
            };
          }
          case "update_settings":
            return change({ quota_reserve_percent: args.quotaReservePercent });
          case "set_relay_model":
            return change({ relay_model: { model: args.model, effort: args.effort } });
          case "set_relay_role":
            return change({ relay_role: args.role });
          case "open_permissions":
          case "open_help":
            return null;
          default:
            throw new Error(`The test has no answer for ${command}`);
        }
      };
      Object.assign(window, {
        calls,
        service,
        send(event: string, payload: unknown) {
          for (const handler of handlers.get(event) ?? []) handler({ payload });
        },
        __TAURI__: {
          core: {
            async invoke(command: string, args: Record<string, string> = {}) {
              calls.push([command, args]);
              if (command in service.fails) throw service.fails[command];
              return run(command, args);
            },
          },
          event: {
            async listen(event: string, handler: (event: { payload: unknown }) => void) {
              handlers.set(event, [...(handlers.get(event) ?? []), handler]);
              return () => {};
            },
          },
        },
      });
    },
    { state, checks, fails, build },
  );
  await page.goto("/preferences");
  await expect(page.getByRole("heading", { name: "Contributing" })).toBeVisible();
};

interface Scripted {
  calls: [string, unknown][];
  service: { checks: object; fails: Record<string, string> };
  send(event: string, payload: unknown): void;
}
const send = (page: Page, event: string, payload: unknown) =>
  page.evaluate(
    ([event, payload]) => (window as unknown as Scripted).send(event as string, payload),
    [event, payload],
  );
// The arguments `command` was called with, one entry for each call.
const asked = (page: Page, command: string) =>
  page.evaluate(
    (command) =>
      (window as unknown as Scripted).calls
        .filter(([name]) => name === command)
        .map(([, args]) => args),
    command,
  );

const reserve = (page: Page) => page.getByLabel("Keep for myself");
const model = (page: Page) => page.getByLabel("Model", { exact: true });
const modelName = (page: Page) => page.getByLabel("Model name");
const effort = (page: Page) => page.getByLabel("Effort");
const role = (page: Page) => page.getByLabel("Role");
const row = (page: Page, text: string) =>
  page.locator(".row").filter({ has: page.getByText(text, { exact: true }) });

test("each row shows the saved value", async ({ page }) => {
  // Under the content security policy of src-tauri/tauri.conf.json.
  await page.route("**/preferences", async (route) => {
    const response = await route.fetch();
    const policy = { "content-security-policy": "default-src 'self'" };
    await route.fulfill({ response, headers: { ...response.headers(), ...policy } });
  });
  const refused: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") refused.push(message.text());
  });
  await open(page, idle);
  await expect(reserve(page)).toHaveValue("30");
  await expect(model(page)).toHaveValue("claude-opus-5-5");
  await expect(model(page).locator("option")).toHaveText([
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "Another model…",
  ]);
  await expect(modelName(page)).toBeHidden();
  await expect(effort(page)).toHaveValue("high");
  await expect(role(page)).toHaveValue("reviewer");
  await expect(row(page, "Model")).toContainText("Saved for alpha and used from the next start.");
  await expect(row(page, "Model")).toContainText("Minimum effort: medium.");
  await expect(row(page, "Setup checks")).toContainText("All four are ready.");
  await expect(row(page, "Forager")).toContainText("Version 1.2.3");
  // The sections in their order; a section with no row is not there.
  await expect(page.locator(".section-title:visible")).toHaveText([
    "Contributing",
    "Defaults for every hive",
    "Setup and privacy",
    "About",
  ]);
  expect(refused).toEqual([]);
  // Opening the page saves nothing.
  for (const command of ["update_settings", "set_relay_model", "set_relay_role"])
    expect(await asked(page, command)).toEqual([]);
});

test("the share to keep is saved, and comes back when it cannot be", async ({ page }) => {
  await open(page, idle);
  await reserve(page).selectOption("50%");
  await expect(row(page, "Keep for myself")).toContainText("Saved: Forager keeps 50% for you.");
  expect(await asked(page, "update_settings")).toEqual([{ quotaReservePercent: 50 }]);

  await page.evaluate(() => {
    (window as unknown as Scripted).service.fails = { update_settings: "disk full" };
  });
  await reserve(page).selectOption("10%");
  await expect(row(page, "Keep for myself")).toContainText(
    "Could not save what to keep for yourself: disk full",
  );
  await expect(reserve(page)).toHaveValue("50");
});

test("a model and an effort are saved together once the hive accepts them", async ({ page }) => {
  await open(page, idle);
  await model(page).selectOption("claude-sonnet-5-5");
  await expect(row(page, "Model")).toContainText(
    "Saved: the next start uses claude-sonnet-5-5 with effort high.",
  );
  await effort(page).selectOption("max");
  await expect(row(page, "Effort")).toContainText(
    "Saved: the next start uses claude-sonnet-5-5 with effort max.",
  );
  expect(await asked(page, "set_relay_model")).toEqual([
    { hive: "alpha", model: "claude-sonnet-5-5", effort: "high" },
    { hive: "alpha", model: "claude-sonnet-5-5", effort: "max" },
  ]);
  await expect(model(page)).toHaveValue("claude-sonnet-5-5");
  await expect(effort(page)).toHaveValue("max");
});

test("of two quick changes only the last choice is saved", async ({ page }) => {
  await open(page, idle);
  await expect(model(page).locator("option")).toHaveCount(3);
  await page.evaluate(() => {
    for (const [id, value] of [
      ["model", "claude-sonnet-5-5"],
      ["effort", "max"],
    ]) {
      const control = document.getElementById(id) as HTMLSelectElement;
      control.value = value;
      control.dispatchEvent(new Event("change"));
    }
  });
  await expect(row(page, "Effort")).toContainText(
    "Saved: the next start uses claude-sonnet-5-5 with effort max.",
  );
  expect(await asked(page, "set_relay_model")).toEqual([
    { hive: "alpha", model: "claude-sonnet-5-5", effort: "max" },
  ]);
});

test("a choice the hive refuses is not saved, and the saved one comes back", async ({ page }) => {
  await open(page, idle);
  await effort(page).selectOption("low");
  await expect(row(page, "Effort")).toContainText(
    "Could not save the model and effort: The hive refuses claude-opus-5-5 with effort low.",
  );
  await expect(effort(page)).toHaveValue("high");
  expect(await asked(page, "set_relay_model")).toEqual([]);

  // One the hive accepts and the service cannot save.
  await page.evaluate(() => {
    (window as unknown as Scripted).service.fails = { set_relay_model: "disk full" };
  });
  await model(page).selectOption("claude-sonnet-5-5");
  await expect(row(page, "Model")).toContainText("Could not save the model and effort: disk full");
  await expect(model(page)).toHaveValue("claude-opus-5-5");
  await expect(row(page, "Effort")).not.toContainText("Could not save");
});

test("Another model lets a model be typed", async ({ page }) => {
  await open(page, idle);
  await model(page).selectOption("Another model…");
  await expect(modelName(page)).toBeVisible();
  // A new state from the service does not take the box away.
  await send(page, "forager://state", idle);
  await expect(modelName(page)).toBeVisible();
  expect(await asked(page, "set_relay_model")).toEqual([]);

  await modelName(page).fill("claude-haiku-5-5");
  await modelName(page).press("Enter");
  await expect(row(page, "Model")).toContainText("The hive refuses claude-haiku-5-5");
  await expect(modelName(page)).toBeHidden();
  await expect(model(page)).toHaveValue("claude-opus-5-5");
  await expect(model(page)).toBeFocused();

  await model(page).selectOption("Another model…");
  await modelName(page).fill(" claude-opus-7 ");
  await modelName(page).press("Enter");
  await expect(row(page, "Model")).toContainText("Saved: the next start uses claude-opus-7");
  await expect(model(page)).toHaveValue("claude-opus-7");
  expect(await asked(page, "set_relay_model")).toEqual([
    { hive: "alpha", model: "claude-opus-7", effort: "high" },
  ]);
});

test("with no model saved, an effort waits for a model", async ({ page }) => {
  await open(page, { ...idle, relay_model: null });
  await expect(model(page).locator("option:checked")).toHaveText("Choose a model");
  await effort(page).selectOption("max");
  await expect(row(page, "Effort")).toContainText(
    "Choose a model too. The two are saved together.",
  );
  await model(page).selectOption("claude-sonnet-5-5");
  await expect(row(page, "Model")).toContainText("Saved: the next start uses");
  expect(await asked(page, "set_relay_model")).toEqual([
    { hive: "alpha", model: "claude-sonnet-5-5", effort: "max" },
  ]);
});

test("the role is saved, cleared, and comes back when it cannot be saved", async ({ page }) => {
  await open(page, idle);
  await role(page).fill(" Scanner ");
  await role(page).press("Enter");
  await expect(row(page, "Role")).toContainText(
    'The relay will ask the hive for the role "scanner".',
  );
  await expect(role(page)).toHaveValue("scanner");
  await role(page).fill("");
  await role(page).blur();
  await expect(row(page, "Role")).toContainText("No role: the relay takes general work.");
  expect(await asked(page, "set_relay_role")).toEqual([{ role: "scanner" }, { role: null }]);

  await page.evaluate(() => {
    (window as unknown as Scripted).service.fails = { set_relay_role: "not a role name" };
  });
  await role(page).fill("two words");
  await role(page).press("Enter");
  await expect(row(page, "Role")).toContainText("Could not save the role: not a role name");
  await expect(role(page)).toHaveValue("");
});

test("while a relay runs, each change says what the relay does with it", async ({ page }) => {
  await open(page, working);
  const until = "until it is stopped and started again.";
  await reserve(page).selectOption("40%");
  await expect(row(page, "Keep for myself")).toContainText(
    "The relay running now follows this at once, unless it was started with a higher share",
  );
  await model(page).selectOption("claude-sonnet-5-5");
  await expect(row(page, "Model")).toContainText(
    `The relay running now keeps its model and effort (claude-opus-5-5, high) ${until}`,
  );
  await role(page).fill("scanner");
  await role(page).blur();
  await expect(row(page, "Role")).toContainText(`The relay running now keeps its role ${until}`);

  // Back to what the relay was started with: nothing waits for the next start.
  await model(page).selectOption("claude-opus-5-5");
  await expect(row(page, "Model")).toContainText("claude-opus-5-5 with effort high.");
  await expect(row(page, "Model")).not.toContainText("running now");
});

test("with no hive chosen, the page says so and leads to Hives", async ({ page }) => {
  await open(page, noHive);
  await expect(reserve(page)).toHaveValue("30");
  await expect(row(page, "Model, effort and role")).toContainText("You have not chosen one yet.");
  for (const control of [model(page), modelName(page), effort(page), role(page)])
    await expect(control).toBeHidden();
  expect(await asked(page, "check_hive_rules")).toEqual([]);

  // A hive that is chosen brings its rows.
  await send(page, "forager://state", idle);
  await expect(model(page)).toHaveValue("claude-opus-5-5");
  await expect(row(page, "Model, effort and role")).toBeHidden();
  await send(page, "forager://state", noHive);
  await page.getByRole("link", { name: "Choose a hive" }).click();
  await expect(page.getByRole("heading", { name: "Choose a hive", level: 1 })).toBeVisible();
});

test("another hive brings its own model, effort and role", async ({ page }) => {
  await open(page, idle);
  await model(page).selectOption("Another model…");
  await send(page, "forager://state", {
    ...idle,
    hive: { hub_url: "https://beta.example", hive_name: "beta" },
    relay_model: { model: "claude-sonnet-5-5", effort: "medium" },
    relay_role: null,
  });
  await expect(row(page, "Model")).toContainText("Saved for beta");
  await expect(model(page)).toHaveValue("claude-sonnet-5-5");
  await expect(modelName(page)).toBeHidden();
  await expect(effort(page)).toHaveValue("medium");
  await expect(role(page)).toHaveValue("");
});

test("failing setup checks are named, with the way to the checklist", async ({ page }) => {
  await open(page, idle);
  const checks = row(page, "Setup checks");
  await expect(checks).toContainText("All four are ready.");
  await expect(checks.getByRole("link")).toBeHidden();

  // Checks that cannot be run say so, and can be tried again.
  const script = (change: Partial<Scripted["service"]>) =>
    page.evaluate((change) => {
      Object.assign((window as unknown as Scripted).service, change);
    }, change);
  await script({ fails: { run_setup_checks_cmd: "no answer" } });
  const again = checks.getByRole("button", { name: "Check again" });
  await again.click();
  await expect(checks).toContainText("Could not complete setup checks: no answer");

  await script({ fails: {}, checks: twoMissing });
  await again.press("Enter");
  await expect(checks).toContainText("Not ready: Container runtime, GitHub sign-in.");
  await expect(again).toBeHidden();
  const link = checks.getByRole("link", { name: "Open setup checklist" });
  await expect(link).toBeFocused();
  await link.click();
  await expect(page.getByRole("heading", { name: "Welcome to Forager" })).toBeVisible();
});

test("View opens the Permissions window, and says when it cannot", async ({ page }) => {
  await open(page, idle);
  const view = row(page, "Permissions").getByRole("button", { name: "View" });
  await view.click();
  await expect.poll(() => asked(page, "open_permissions")).toHaveLength(1);
  await page.evaluate(() => {
    (window as unknown as Scripted).service.fails = { open_permissions: "no window" };
  });
  await view.click();
  await expect(page.getByRole("alert")).toHaveText(
    "Could not open the Permissions window: no window",
  );
});

// Commit e193e9d9 was made at 10:48:40 UTC on 26 December 2026.
const BUILD = { commit: "e193e9d9", modified: false, committed_at: 1798282120 };
const commit = (page: Page) => page.locator("#commit");

for (const [timezoneId, locale, when] of [
  ["America/New_York", "en-US", /December 26, 2026 at 5:48\sAM EST$/],
  ["Asia/Tokyo", "en-GB", /26 December 2026 at 19:48 (GMT\+9|JST)$/],
] as const) {
  test.describe(`in ${timezoneId}`, () => {
    test.use({ timezoneId, locale });

    test("About has the commit the app was built from, with its local date", async ({ page }) => {
      await open(page, idle, { build: BUILD });
      await expect(row(page, "Forager")).toContainText("Version 1.2.3");
      await expect(commit(page)).toHaveText(/^Commit e193e9d9, /);
      await expect(commit(page)).toHaveText(when);
      await commit(page).scrollIntoViewIfNeeded();
      await expect(commit(page)).toBeInViewport({ ratio: 1 });
    });
  });
}

test("About says when the app was built with local changes, and does without a date", async ({
  page,
}) => {
  await open(page, idle, { build: { ...BUILD, modified: true, committed_at: null } });
  await expect(commit(page)).toHaveText("Commit e193e9d9 with local changes");
});

test("an app that does not know its commit shows its version alone", async ({ page }) => {
  await open(page, idle);
  await expect(row(page, "Forager")).toContainText("Version 1.2.3");
  await expect.poll(() => asked(page, "build_commit")).toHaveLength(1);
  await expect(commit(page)).toBeHidden();
});

test("the page says when the background service does not answer", async ({ page }) => {
  await open(page, null, { fails: { "plugin:app|version": "not allowed" } });
  await expect(page.getByRole("alert")).toHaveText(
    "Forager's background service is not answering: no answer",
  );
  const foot = page.locator("#sidebar-status");
  await expect(foot).toHaveText(/^\s*Not connected\s*$/);
  await expect(reserve(page)).toBeDisabled();
  // Without a version there is no About section.
  await expect(page.locator(".section-title:visible")).toHaveCount(3);

  await send(page, "forager://state", working);
  await expect(page.getByRole("alert")).toHaveText("");
  await expect(foot).toHaveText(/^\s*Working\s*alpha\s*$/);
  await expect(reserve(page)).toHaveValue("30");
  await send(page, "forager://disconnected", null);
  await expect(foot).toHaveText(/^\s*Not connected\s*$/);
});

test("every page with a sidebar has the same one, with Preferences in it", async ({ page }) => {
  // The markup of each file, but for the marked section and the line breaks.
  const sidebar = async (file: string) => {
    const html = await (await page.request.get(file)).text();
    const markup = html.match(/<header class="sidebar">[\s\S]*?<\/header>/)?.[0] ?? "";
    return markup.replace(/ aria-current="(page|true)"/, "").replace(/\s+/g, " ");
  };
  const own = await sidebar("/preferences.html");
  expect(own).toContain('href="preferences.html"');
  for (const file of ["/simple-view.html", "/activity.html", "/choose-hive.html", "/relays.html"])
    expect(await sidebar(file), file).toBe(own);

  await open(page, idle);
  const nav = page.getByRole("navigation", { name: "Sections" });
  await expect(nav.locator(".nav-item").nth(3)).toHaveText("Preferences");
  await expect(nav.locator("[aria-current]")).toHaveCount(1);
  await expect(nav.getByRole("link", { name: "Preferences" })).toHaveAttribute(
    "aria-current",
    "page",
  );
  await nav.getByRole("link", { name: "Status" }).click();
  await nav.getByRole("link", { name: "Preferences" }).click();
  await expect(page.getByRole("heading", { name: "Preferences", level: 1 })).toBeVisible();
});

// The boxes whose content does not fit sideways; an ellipsis is a cut on
// purpose. `cut` names the controls past the window's edge.
const overflow = (page: Page) =>
  page.evaluate(() => {
    const name = (el: Element) => `${el.tagName.toLowerCase()}#${el.id}.${el.className}`;
    const boxes = [...document.querySelectorAll<HTMLElement>("*")].filter((el) => {
      if (el === document.documentElement || el === document.body) return true;
      const { overflowX, overflowY } = getComputedStyle(el);
      const clips = overflowX !== "visible" || overflowY !== "visible";
      // A field shows the start of a long text.
      return clips && !el.matches("input, select") && el.clientWidth > 1;
    });
    const controls = [...document.querySelectorAll("a, button, input, select")];
    return {
      wide: boxes.filter((el) => el.scrollWidth > el.clientWidth).map(name),
      cut: controls
        .filter((el) => el.getClientRects().length > 0)
        .filter((el) => el.getBoundingClientRect().right > window.innerWidth)
        .map(name),
    };
  });

const STATES = [
  { name: "a chosen hive", state: idle, checks: ready },
  { name: "no hive chosen", state: noHive, checks: ready },
  { name: "failing checks", state: idle, checks: twoMissing },
  { name: "long names", state: long, checks: ready },
];

for (const colorScheme of SCHEMES) {
  test.describe(`${colorScheme} scheme`, () => {
    test.use({ colorScheme });

    for (const { name, state, checks } of STATES) {
      test(`${name}: the page has the design, fits the window and is accessible`, async ({
        page,
      }) => {
        await page.setViewportSize(WINDOW);
        await open(page, state, { checks });
        await expect(page.locator("body")).toHaveCSS("background-color", PAGE_COLOUR[colorScheme]);
        await expect(row(page, "Setup checks")).toContainText(/ready\.|Not ready: /);
        await expect(row(page, "Forager")).toBeVisible();
        // With every row there can be, and a message in one.
        if (state.hive !== null) {
          await effort(page).selectOption("low");
          await expect(row(page, "Effort")).toContainText("Could not save");
          await model(page).selectOption("Another model…");
          await expect(modelName(page)).toBeVisible();
        }

        for (const size of [WINDOW, SMALLEST]) {
          await page.setViewportSize(size);
          expect(await overflow(page)).toEqual({ wide: [], cut: [] });
          expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
        }

        // Buttons, section links, lists and fields are at least 32px high.
        const small = await page
          .locator(".btn:visible, .nav-item:visible, input:visible, select:visible")
          .evaluateAll((controls) =>
            controls
              .filter((el) => el.getBoundingClientRect().height < 32)
              .map((el) => el.outerHTML),
          );
        expect(small).toEqual([]);
      });
    }
  });
}
