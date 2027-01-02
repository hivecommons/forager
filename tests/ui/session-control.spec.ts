import { contentSecurityPolicy, expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { keepsTheKeyboard } from "./dialog-keyboard";

// Taking control of a session in its window, and giving it up again.

interface App {
  // What the page asked for, but for its looks at the session.
  calls: string[];
  keys: string[];
  control: boolean;
  ended: string | null;
  // Said by the commands that change something, when set.
  failure: string | null;
  state: string;
  // How long the keys take, in milliseconds.
  takes: number;
}

// The window with a scripted app that remembers who has control, under the
// app's content security policy. Time stands still but for `page.clock`.
const open = async (page: Page) => {
  await page.clock.install();
  await page.route("**/session", async (route) => {
    const response = await route.fetch();
    await route.fulfill({
      response,
      headers: { ...response.headers(), "content-security-policy": contentSecurityPolicy },
    });
  });
  await page.addInitScript(() => {
    const app: App = {
      calls: [],
      keys: [],
      control: false,
      ended: null,
      failure: null,
      state: "live",
      takes: 0,
    };
    document.addEventListener("securitypolicyviolation", (event) =>
      app.calls.push(`refused: ${event.violatedDirective}`),
    );
    const lines = ["Which file?", "> ", ...Array(48).fill("")];
    Object.assign(window, {
      app,
      foragerTest: {
        core: {
          async invoke(command: string, args?: { keys: string }) {
            if (command === "session_view")
              return {
                relay: "bees",
                isolation: "podman",
                state: app.state,
                snapshot:
                  app.state === "live" ? { columns: 200, rows: 50, cursor: [2, 1], lines } : null,
                control: app.control,
                ended: app.ended,
              };
            app.calls.push(command);
            if (app.failure) throw app.failure;
            if (command === "session_keys") {
              if (app.takes) await new Promise((done) => setTimeout(done, app.takes));
              app.keys.push(args!.keys);
            } else {
              app.control = command === "take_control";
              app.ended = null;
            }
          },
        },
      },
    });
  });
  await page.goto("/session");
  await expect(take(page)).toBeEnabled();
};
const app = (page: Page) => page.evaluate(() => (window as unknown as { app: App }).app);
const set = (page: Page, change: Partial<App>) =>
  page.evaluate((change) => Object.assign((window as unknown as { app: App }).app, change), change);
const typed = async (page: Page) => (await app(page)).keys.join("");

const take = (page: Page) => page.locator("#take");
const back = (page: Page) => page.getByRole("button", { name: "Back to watching" });
const seen = (page: Page) => page.getByRole("status").first();
const keys = (page: Page) => page.getByRole("textbox", { name: "Keys for the AI of bees" });
const dialog = (page: Page) => page.getByRole("dialog", { name: "Take control of this session?" });
const IN_CONTROL = "You are in control. What you type goes to the AI.";

const takeControl = async (page: Page) => {
  await take(page).click();
  await dialog(page).getByRole("button", { name: "Take control" }).click();
  await expect(seen(page)).toHaveText(IN_CONTROL);
};

test("Take control says first what it means, and can be left", async ({ page }) => {
  await open(page);
  await take(page).click();
  await expect(dialog(page)).toContainText("What you type goes to the AI.");
  await expect(dialog(page)).toContainText("Ctrl+C and exit can interrupt it or end it.");
  await expect(dialog(page)).toContainText("the relay does not answer the AI's questions for you");
  await expect(dialog(page)).toContainText("after ten minutes without a key");
  await expect(dialog(page).getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toBeHidden();
  await expect(take(page)).toBeFocused();
  expect((await app(page)).calls).toEqual([]);
});

test("the open dialog keeps the keyboard inside it", async ({ page }) => {
  await open(page);
  await take(page).focus();
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeVisible();
  await keepsTheKeyboard(page, dialog(page));
  expect((await app(page)).calls).toEqual([]);
});

test("in control, keys go to the AI in order until the contributor goes back", async ({ page }) => {
  await open(page);
  await expect(keys(page)).toBeHidden();
  await takeControl(page);
  await expect(take(page)).toBeHidden();
  await expect(keys(page)).toBeFocused();

  // The first keys take a while, and the others wait for them.
  await set(page, { takes: 500 });
  await page.keyboard.type("ls; 'q' é");
  await page.keyboard.press("Enter");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("Control+c");
  await page.keyboard.press("Tab");
  await page.clock.runFor(2000);
  await expect.poll(() => typed(page)).toBe("ls; 'q' é\r\x1b[A\x03\t");
  await expect(keys(page)).toHaveValue("");
  await expect(keys(page)).toBeFocused();

  await back(page).click();
  await expect(seen(page)).toHaveText("Watching. Keys you press here do nothing.");
  await expect(keys(page)).toBeHidden();
  await expect(take(page)).toBeFocused();
  await page.keyboard.type("x");
  await page.clock.runFor(2000);
  expect(await typed(page)).toBe("ls; 'q' é\r\x1b[A\x03\t");
  expect(new Set((await app(page)).calls)).toEqual(
    new Set(["take_control", "session_keys", "let_go"]),
  );
});

test("the keyboard can leave the session", async ({ page }) => {
  await open(page);
  await takeControl(page);
  await expect(keys(page)).toHaveAccessibleDescription("Press F6 to leave the session.");
  await page.keyboard.press("F6");
  await expect(back(page)).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(keys(page)).toBeFocused();
  await page.keyboard.press("F6");
  await page.keyboard.press("Enter");
  await expect(take(page)).toBeFocused();
  expect(await typed(page)).toBe("");
});

const paste = (page: Page, text: string) =>
  keys(page).evaluate((box, text) => {
    const data = new DataTransfer();
    data.setData("text/plain", text);
    data.setData("text/html", "<b>not this</b>");
    box.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, cancelable: true }));
  }, text);

test("a paste goes to the AI as text, and one that is too long does not", async ({ page }) => {
  await open(page);
  await takeControl(page);
  await paste(page, "one\r\ntwo; $(three)\x1b[31m\x03");
  await expect.poll(() => typed(page)).toBe("one\ntwo; $(three)[31m");
  await paste(page, "x".repeat(20_000));
  await expect(page.locator("#problem")).toHaveText("That is too long to paste: 20000 characters.");
  expect(await typed(page)).toBe("one\ntwo; $(three)[31m");
});

test("pastes in a row go one after the other, each call within its limit", async ({ page }) => {
  await open(page);
  await takeControl(page);
  await set(page, { takes: 500 });
  await paste(page, "first");
  // The limit falls in the middle of a bee.
  await paste(page, "x" + "🐝".repeat(7_000));
  await paste(page, "🐝".repeat(2_000));
  await page.clock.runFor(3000);
  await expect.poll(() => typed(page)).toBe(`firstx${"🐝".repeat(9_000)}`);
  const { keys } = await app(page);
  expect(keys.map((some) => some.length)).toEqual([5, 15_999, 2_002]);
});

test("text of an input method goes to the AI once it is done", async ({ page }) => {
  await open(page);
  await takeControl(page);
  await keys(page).evaluate((box: HTMLTextAreaElement) => {
    const step = (type: string, event: Event) => box.dispatchEvent(event) && type;
    step("start", new CompositionEvent("compositionstart"));
    box.value = "に";
    step("input", new InputEvent("input", { isComposing: true }));
    box.value = "日本";
    step("input", new InputEvent("input", { isComposing: true }));
    step("end", new CompositionEvent("compositionend", { data: "日本" }));
  });
  await expect.poll(() => typed(page)).toBe("日本");
});

test("the window says when control ends by itself", async ({ page }) => {
  await open(page);
  await takeControl(page);
  await set(page, { control: false, ended: "forgotten" });
  await page.clock.runFor(1000);
  await expect(seen(page)).toHaveText("Watching again: for ten minutes you pressed no key.");
  await expect(take(page)).toBeFocused();

  await takeControl(page);
  await set(page, { failure: "The session did not take the keys." });
  await page.keyboard.type("a");
  await set(page, { control: false, ended: "lost" });
  await page.clock.runFor(1000);
  await expect(page.locator("#problem")).toHaveText(
    "The AI did not get your last keys: The session did not take the keys.",
  );
  await expect(seen(page)).toHaveText("Watching again: the session ended your control.");

  // The relay stops while the contributor is in control.
  await set(page, { failure: null });
  await takeControl(page);
  await expect(page.locator("#problem")).toBeEmpty();
  await set(page, { control: false, ended: "lost", state: "stopped" });
  await page.clock.runFor(1000);
  await expect(seen(page)).toContainText("bees is not running.");
  await expect(take(page)).toBeDisabled();
  await expect(back(page)).toBeHidden();
  await expect(page.locator("details summary")).toBeFocused();
});

test("control that cannot be had is said", async ({ page }) => {
  await open(page);
  await set(page, { failure: "The session did not answer." });
  await take(page).click();
  await dialog(page).getByRole("button", { name: "Take control" }).click();
  await expect(page.locator("#problem")).toHaveText(
    "Forager could not take control: The session did not answer.",
  );
  await expect(seen(page)).toHaveText("Watching. Keys you press here do nothing.");
});

for (const colorScheme of ["light", "dark"] as const)
  test(`being in control fits the window and is accessible, ${colorScheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    await open(page);
    const check = async () => {
      for (const size of [
        { width: 800, height: 600 },
        { width: 600, height: 400 },
      ]) {
        await page.setViewportSize(size);
        const over = await page.evaluate(() => {
          const page = document.documentElement;
          return [page.scrollWidth - page.clientWidth, page.scrollHeight - page.clientHeight];
        });
        expect(over).toEqual([0, 0]);
        const { violations } = await new AxeBuilder({ page }).analyze();
        expect(violations.map((violation) => violation.id)).toEqual([]);
      }
    };
    await page.clock.resume();
    await take(page).click();
    await check();
    await dialog(page).getByRole("button", { name: "Take control" }).click();
    await expect(seen(page)).toHaveText(IN_CONTROL);
    await check();
    expect((await app(page)).calls).toEqual(["take_control"]);
  });

test("two session tabs keep their own commands with shared browser cookies", async ({
  page,
  context,
  baseURL,
}) => {
  const tabs = [
    { page, relay: "bees", scope: `/session/${"a".repeat(64)}`, keys: "", control: false },
    {
      page: await context.newPage(),
      relay: "docs",
      scope: `/session/${"b".repeat(64)}`,
      keys: "",
      control: false,
    },
  ];
  // A scope no cookie is for: a tab of a session that is not its own.
  const outside = `/session/${"c".repeat(64)}`;
  // The actual browser stores both same-name cookies and sends the one for
  // each request path — but WebKit gives a Playwright route handler no Cookie
  // header, so a route cannot check that. The pages and their commands are
  // therefore served by a real server of this test's own, which reads the
  // Cookie header itself and answers a command only with the cookie of the
  // session in its URL, as Forager's server does. The companion Rust test
  // exercises the real router.
  for (const tab of tabs) {
    await context.addCookies([
      {
        name: "forager-session",
        value: tab.relay,
        domain: new URL(baseURL!).hostname,
        path: `${tab.scope}/`,
        httpOnly: true,
        sameSite: "Strict",
      },
    ]);
  }
  const scopes = [...tabs.map(({ scope }) => scope), outside];
  const server = createServer((request, response) => {
    void (async () => {
      try {
        const path = new URL(request.url!, "http://localhost").pathname;
        const scope = scopes.find((scope) => path.startsWith(`${scope}/`));
        const relative = scope ? path.slice(scope.length) : path;
        const chunks: Buffer[] = [];
        for await (const chunk of request) chunks.push(chunk);
        if (scope && relative.startsWith("/api/invoke/")) {
          const tab = tabs.find((tab) => tab.scope === scope);
          if (!tab || request.headers.cookie !== `forager-session=${tab.relay}`) {
            response.writeHead(403, { "content-type": "application/json" });
            response.end(JSON.stringify("Wrong session cookie"));
            return;
          }
          switch (relative.split("/").at(-1)) {
            case "session_view":
              response.writeHead(200, { "content-type": "application/json" });
              response.end(
                JSON.stringify({
                  relay: tab.relay,
                  isolation: "docker",
                  state: "live",
                  snapshot: { columns: 20, rows: 1, cursor: null, lines: [tab.relay] },
                  control: tab.control,
                  ended: null,
                }),
              );
              return;
            case "take_control":
              tab.control = true;
              break;
            case "session_keys":
              tab.keys += JSON.parse(Buffer.concat(chunks).toString("utf8")).keys;
              break;
            case "let_go":
              tab.control = false;
              break;
          }
          response.writeHead(200, { "content-type": "application/json" });
          response.end("null");
          return;
        }
        // The page and its files come from the service that serves the rest.
        const served = await fetch(new URL(relative, baseURL), {
          headers: {
            accept: request.headers.accept ?? "*/*",
            "accept-encoding": "identity",
          },
        });
        const body = Buffer.from(await served.arrayBuffer());
        response.writeHead(served.status, {
          "content-type": served.headers.get("content-type") ?? "application/octet-stream",
          "content-length": body.length,
        });
        response.end(body);
      } catch (error) {
        response.destroy(error instanceof Error ? error : new Error(String(error)));
      }
    })();
  });
  await new Promise<void>((resolve, reject) => server.listen(0, resolve).once("error", reject));
  const address = `http://localhost:${(server.address() as AddressInfo).port}`;
  try {
    for (const tab of tabs) await tab.page.goto(`${address}${tab.scope}/session.html`);
    for (const tab of tabs) {
      await tab.page.bringToFront();
      await tab.page.reload();
      await expect(tab.page).toHaveTitle(`Forager — Session of ${tab.relay}`);
      await takeControl(tab.page);
      await tab.page.keyboard.type(tab.relay);
      await expect.poll(() => tab.keys).toBe(tab.relay);
    }
    await page.bringToFront();
    await back(page).click();
    await expect(seen(page)).toHaveText("Watching. Keys you press here do nothing.");
    expect(tabs[1].control).toBe(true);
    // Without its own session's cookie a tab is refused every command.
    const stranger = await context.newPage();
    await stranger.goto(`${address}${outside}/session.html`);
    await stranger.bringToFront();
    await expect(stranger).toHaveTitle("Forager — Session");
    await expect(stranger.locator("#forager-ended")).toHaveText("Wrong session cookie");
    await expect(take(stranger)).toBeDisabled();
  } finally {
    server.closeAllConnections();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
});
