import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The Feedback page, ui/feedback.html, with a scripted app. Nothing here
// reaches GitHub: every request outside this computer is refused and fails the
// test.

const ISSUES = "https://github.com/hivecommons/forager/issues";
const signedIn = { state: "signed_in", login: "example-user" };
const REPORT = "**A problem.**\n\n## What happened\nThe list was empty.\n\nSent from Forager\n";
// The issue page a finish without a browser links.
const ISSUE_PAGE =
  "https://github.com/hivecommons/forager/issues/new?title=The+model+list+is+empty";

interface Answers {
  state: object | null;
  account: object;
  // The outcomes `send_feedback` and `look_for_feedback` give, in turn. "wait"
  // is one the test gives with `answer`.
  send: (object | "wait")[];
  look: object[];
  issues: object[] | "fails";
  whole: boolean;
  clipboard: boolean;
  // Whether finishing in the browser opens one, false for a computer whose
  // opener finds no browser.
  opened: boolean;
}
const answers: Answers = {
  state: {
    mode: "Idle",
    reason: null,
    relay: null,
    task: null,
    hive: { hub_url: "https://alpha.example", hive_name: "alpha" },
  },
  account: signedIn,
  send: [{ state: "sent", number: 123, held: false }],
  look: [],
  issues: [{ number: 57, title: "Model list stays empty when the hive was down" }],
  whole: true,
  clipboard: true,
  opened: true,
};

interface Scripted {
  calls: [string, Record<string, unknown>][];
  answers: Answers;
  answer: (outcome: object) => void;
  copied: string[];
}

const open = async (page: Page, given: Partial<Answers> = {}) => {
  const outside: string[] = [];
  await page.route(/^https:/, (route) => {
    outside.push(route.request().url());
    return route.abort();
  });
  await page.addInitScript(
    ({ answers, REPORT, issuePage }) => {
      const calls: [string, unknown][] = [];
      const copied: string[] = [];
      const scripted = { calls, copied, answers, answer: (_: object) => {} };
      // What the app keeps while another page is open: here for this tab.
      const kept = (name: string) => JSON.parse(sessionStorage.getItem(name) ?? "null");
      const keep = (name: string, value: unknown) =>
        sessionStorage.setItem(name, JSON.stringify(value));
      const done = (outcome: object | null) => {
        keep("outcome", outcome);
        return outcome;
      };
      const run = async (command: string, args: Record<string, unknown>) => {
        switch (command) {
          case "get_state":
            if (!answers.state) throw "no answer";
            return answers.state;
          case "kept_feedback":
            return { page: kept("page"), outcome: kept("outcome") };
          case "keep_feedback":
            if (!args.page) keep("outcome", null);
            return keep("page", args.page);
          case "open_issues":
            if (answers.issues === "fails") throw "no";
            return answers.issues;
          case "feedback_account":
            return answers.account;
          case "feedback_report":
            return { title: args.title, text: REPORT, account: answers.account };
          case "send_feedback": {
            const next = answers.send.shift();
            if (next !== "wait") return done(next ?? null);
            done({ state: "sending" });
            return new Promise((resolve) => {
              scripted.answer = (outcome) => resolve(done(outcome));
            });
          }
          case "look_for_feedback":
            return done(answers.look.shift() ?? null);
          case "finish_in_browser":
            return {
              opened: answers.opened,
              whole: answers.whole,
              address: answers.opened ? null : issuePage,
            };
          case "open_help":
            return null;
          default:
            throw new Error(`The test has no answer for ${command}`);
        }
      };
      Object.defineProperty(navigator, "clipboard", {
        configurable: true,
        value: {
          async writeText(text: string) {
            if (!answers.clipboard) throw new Error("not allowed");
            copied.push(text);
          },
        },
      });
      Object.assign(window, {
        scripted,
        foragerTest: {
          core: {
            async invoke(command: string, args: Record<string, unknown> = {}) {
              calls.push([command, JSON.parse(JSON.stringify(args))]);
              return run(command, args);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { answers: { ...answers, ...given }, REPORT, issuePage: ISSUE_PAGE },
  );
  await page.goto("/feedback");
  await expect(page.locator("#sidebar-state")).not.toHaveText("Connecting…");
  return outside;
};

const calls = (page: Page, command: string) =>
  page.evaluate(
    (command) =>
      (window as unknown as { scripted: Scripted }).scripted.calls
        .filter(([name]) => name === command)
        .map(([, args]) => args),
    command,
  );
const scripted = <T>(page: Page, get: (scripted: Scripted) => T) =>
  page.evaluate(`(${get.toString()})(window.scripted)`) as Promise<T>;

const role = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
// The questions and Review both have a title.
const title = (page: Page) => page.getByLabel("Title").and(page.locator(":visible"));
const design = (page: Page) =>
  page.getByRole("switch", { name: "Is this about how Forager looks or is laid out?" });

const fill = async (page: Page) => {
  await title(page).fill("The model list is empty");
  await page.getByLabel("What happened?").fill("The list was empty.");
};
const toReview = async (page: Page) => {
  await fill(page);
  await role(page, "Review").click();
  await expect(page.getByLabel("Report", { exact: true })).toBeVisible();
};

test("Feedback is in the sidebar of every page, just under Help", async ({ page }) => {
  await open(page);
  for (const name of [
    "simple-view",
    "activity",
    "choose-hive",
    "relays",
    "preferences",
    "help",
    "feedback",
  ]) {
    await page.goto(`/${name}`);
    const entries = await page
      .locator('nav[aria-label="Sections"] .nav-item')
      .evaluateAll((links) =>
        links.map((link) => [link.textContent?.trim(), link.getAttribute("href")]),
      );
    expect(entries.slice(-2), name).toEqual([
      ["Help", "help.html"],
      ["Feedback", "feedback.html"],
    ]);
  }
  await expect(page.locator('.nav-item[aria-current="page"]')).toHaveText("Feedback");
});

test("a problem and an idea have their own questions and answers", async ({ page }) => {
  await open(page);
  await expect(role(page, "Something is wrong")).toHaveAttribute("aria-pressed", "true");
  await expect(design(page)).toBeHidden();
  await fill(page);
  await role(page, "I have an idea").click();
  await expect(role(page, "I have an idea")).toHaveAttribute("aria-pressed", "true");
  await expect(role(page, "Something is wrong")).toHaveAttribute("aria-pressed", "false");
  await expect(title(page)).toHaveValue("The model list is empty");
  await expect(page.getByLabel("What would you like?")).toHaveValue("");
  await expect(page.getByLabel("What would it help you do?")).toBeVisible();
  await role(page, "Something is wrong").click();
  await expect(page.getByLabel("What happened?")).toHaveValue("The list was empty.");
  await expect(page.getByLabel("What did you expect?")).toBeVisible();
});

test("a design idea asks for the page and what is hard there", async ({ page }) => {
  await open(page);
  await role(page, "I have an idea").click();
  await expect(page.getByLabel("Which page is it about?")).toBeHidden();
  await design(page).check();
  const options = await page
    .getByLabel("Which page is it about?")
    .locator("option")
    .allTextContents();
  expect(options).toEqual([
    "Choose a page",
    "Status",
    "Activity",
    "Hives",
    "Preferences",
    "Help",
    "Feedback",
    "Your relays",
    "Welcome",
    "What Forager will do",
    "Permissions",
    "Somewhere else",
  ]);
  await title(page).fill("Make Stop easier to find");
  await page.getByLabel("What is hard to see, find or use there?").fill("Stop is hidden.");
  await page.getByLabel("What would you like instead?").fill("A button at the top.");
  await role(page, "Review").click();
  await expect(page.getByText("Choose a page.", { exact: true })).toBeVisible();
  await expect(page.getByLabel("Which page is it about?")).toBeFocused();
  await page.getByLabel("Which page is it about?").selectOption("Status");
  await role(page, "Review").click();
  await expect(page.locator("#public-note")).toHaveText(
    /This will be public, under your GitHub account example-user\.\s+A maintainer looks at the design before anyone builds it\./,
  );
  expect(await calls(page, "feedback_report")).toEqual([
    {
      title: "Make Stop easier to find",
      draft: {
        kind: "design",
        first: "Stop is hidden.",
        second: "A button at the top.",
        page: "Status",
        diagnostics: false,
        names: false,
      },
    },
  ]);
  await role(page, "Send").click();
  await expect(page.locator("#outcome-note")).toHaveText(
    "Have a sketch or a screenshot? Open the issue and drag it in.",
  );
  const [sent] = await calls(page, "send_feedback");
  expect(sent.message).toMatchObject({ kind: "design" });
});

test("a design sent without the hold label is sent like any other", async ({ page }) => {
  for (const held of [true, false]) {
    await open(page, { send: [{ state: "sent", number: 9, held }] });
    await role(page, "I have an idea").click();
    await design(page).check();
    await title(page).fill("A title");
    await page.getByLabel("Which page is it about?").selectOption("Somewhere else");
    await page.getByLabel("What is hard to see, find or use there?").fill("It");
    await role(page, "Review").click();
    await role(page, "Send").click();
    await expect(page.locator("#outcome")).toHaveText(
      /^\s*Sent\. Thank you\.\s+Your report is issue #9\. GitHub tells you when someone answers\.\s+Have a sketch or a screenshot\? Open the issue and drag it in\.\s+Open on GitHub\s+Finish in the browser\s*$/,
    );
    await expect(role(page, "Finish in the browser")).toBeHidden();
  }
});

test("diagnostics are on for a problem, off for an idea, and names are off", async ({ page }) => {
  await open(page);
  const diagnostics = page.getByRole("switch", { name: "Include diagnostics" });
  const names = page.getByRole("switch", { name: "Include hive and relay names" });
  await expect(diagnostics).toBeChecked();
  await expect(names).not.toBeChecked();
  await role(page, "I have an idea").click();
  await expect(diagnostics).not.toBeChecked();
  await expect(names).toBeHidden();
  await diagnostics.check();
  await names.check();
  await role(page, "Something is wrong").click();
  await diagnostics.uncheck();
  await expect(names).toBeHidden();
  await fill(page);
  await role(page, "Review").click();
  const [asked] = await calls(page, "feedback_report");
  expect(asked.draft).toMatchObject({ diagnostics: false, names: true });
});

test("similar reports appear under the title and the title is not sent", async ({ page }) => {
  const outside = await open(page);
  await expect(page.locator("#similar li")).toHaveCount(0);
  await title(page).fill("The model list is empty");
  const link = page.getByRole("link", { name: "Model list stays empty when the hive was down" });
  await expect(link).toHaveAttribute("href", `${ISSUES}/57`);
  await expect(page.getByText("Is it one of these? Then add to it instead.")).toBeVisible();
  await expect(page.locator("#similar-hint")).toHaveAttribute("role", "status");
  await title(page).fill("Something else");
  await expect(link).toHaveCount(0);
  expect(await calls(page, "open_issues")).toEqual([{}]);
  expect(outside).toEqual([]);
});

test("without the list of issues the page goes on", async ({ page }) => {
  await open(page, { issues: "fails" });
  await toReview(page);
  await expect(page.locator("#similar li")).toHaveCount(0);
});

test("what is missing is said under its field, which gets the focus", async ({ page }) => {
  await open(page);
  await role(page, "Review").click();
  await expect(title(page)).toBeFocused();
  await expect(title(page)).toHaveAttribute("aria-invalid", "true");
  await expect(title(page)).toHaveAccessibleDescription("Give it a title.");
  await expect(page.getByText("Write an answer here.")).toBeVisible();
  await title(page).fill("A title");
  await expect(page.getByText("Give it a title.")).toBeHidden();
  await role(page, "Review").click();
  await expect(page.getByLabel("What happened?")).toBeFocused();
  expect(await calls(page, "feedback_report")).toEqual([]);
});

test("what Review shows is exactly what is sent, once", async ({ page }) => {
  const outside = await open(page, { send: ["wait"] });
  await toReview(page);
  await expect(page.locator("#public-note")).toHaveText(
    /^\s*This will be public, under your GitHub account example-user\.\s+A maintainer/,
  );
  await expect(page.locator("#design-note")).toBeHidden();
  await expect(page.locator("#title")).toBeFocused();
  await expect(page.locator("#text")).toHaveValue(REPORT);
  await title(page).fill("A better title");
  await page.locator("#text").fill("Only this.\n");
  expect(await calls(page, "send_feedback")).toEqual([]);

  await role(page, "Send").dblclick();
  await role(page, "Send").press("Enter");
  await expect(page.locator("#review-status")).toHaveText("Sending…");
  await expect(role(page, "Send")).toHaveAttribute("aria-disabled", "true");
  await expect(role(page, "Send")).toBeFocused();
  await expect(page.locator("#text")).not.toBeEditable();
  await scripted(page, (it) => it.answer({ state: "sent", number: 123, held: false }));
  await expect(page.getByRole("heading", { name: "Sent. Thank you." })).toBeFocused();
  await expect(page.getByText("Your report is issue #123.")).toBeVisible();
  await expect(page.getByRole("link", { name: "Open on GitHub" })).toHaveAttribute(
    "href",
    `${ISSUES}/123`,
  );
  expect(await calls(page, "send_feedback")).toEqual([
    {
      message: {
        kind: "problem",
        title: "A better title",
        text: "Only this.\n",
        account: "example-user",
      },
    },
  ]);
  expect(outside).toEqual([]);

  await role(page, "Send another").click();
  await expect(title(page)).toHaveValue("");
  await expect(page.locator("#title")).toBeFocused();
});

test("a changed report stays when the answers do not change", async ({ page }) => {
  await open(page);
  await toReview(page);
  await page.locator("#text").fill("Changed here.");
  await role(page, "Back").click();
  await expect(page.getByLabel("What happened?")).toHaveValue("The list was empty.");
  await role(page, "Review").click();
  await expect(page.locator("#text")).toHaveValue("Changed here.");
  await role(page, "Back").click();
  await page.getByLabel("What did you expect?").fill("A full list.");
  await role(page, "Review").click();
  await expect(page.locator("#text")).toHaveValue(REPORT);
});

test("a draft is still there after another page, and gone once it is sent", async ({ page }) => {
  await open(page);
  await fill(page);
  await page.getByRole("link", { name: "Preferences", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Preferences" })).toBeVisible();
  await page.goto("/feedback");
  await expect(title(page)).toHaveValue("The model list is empty");
  await role(page, "Review").click();
  await page.locator("#text").fill("Changed here.");
  await page.goto("/feedback");
  await expect(page.locator("#text")).toHaveValue("Changed here.");
  await role(page, "Send").click();
  await expect(page.getByText("Sent. Thank you.")).toBeVisible();
  await page.goto("/feedback");
  await expect(title(page)).toHaveValue("");
});

test("a report on its way is waited for by a page that opens meanwhile", async ({ page }) => {
  await open(page, { send: ["wait"] });
  await toReview(page);
  await role(page, "Send").click();
  await page.goto("/feedback");
  await expect(page.locator("#review-status")).toHaveText("Sending…");
  // Not ready for a press, so Playwright would wait for it.
  await role(page, "Send").click({ force: true });
  expect(await calls(page, "send_feedback")).toEqual([]);
  await page.evaluate(() =>
    sessionStorage.setItem("outcome", '{"state":"sent","number":5,"held":false}'),
  );
  await expect(page.getByText("Your report is issue #5.")).toBeVisible();
});

test("a failure keeps the text and offers three ways on", async ({ page }) => {
  const why = "GitHub could not be reached.";
  await open(page, { send: [{ state: "not_sent", why }, ...answers.send] });
  await toReview(page);
  await role(page, "Send").click();
  await expect(page.getByRole("heading", { name: "Not sent" })).toBeFocused();
  await expect(page.locator("#outcome-detail")).toHaveText(`${why} Your text is still here.`);
  await expect(page.locator("#text")).toHaveValue(REPORT);
  await role(page, "Copy").click();
  await expect(page.locator("#review-status")).toHaveText("Copied.");
  expect(await scripted(page, (it) => it.copied)).toEqual([`The model list is empty\n\n${REPORT}`]);
  await role(page, "Finish in the browser").click();
  await expect(page.locator("#review-status")).toHaveText("Opened. Send the report there.");
  expect(await calls(page, "finish_in_browser")).toEqual([
    { title: "The model list is empty", text: REPORT },
  ]);
  await role(page, "Try again").click();
  await expect(page.getByText("Sent. Thank you.")).toBeVisible();
});

test("a report too long for an address is copied, or selected", async ({ page }) => {
  for (const [clipboard, said] of [
    [true, "Opened. The report is too long to be filled in, so it is copied: paste it there."],
    [
      false,
      "Opened. The report is too long to be filled in. It is selected: press Ctrl+C, then paste it there.",
    ],
  ] as const) {
    await open(page, { account: { state: "signed_out" }, whole: false, clipboard });
    if (clipboard) await toReview(page);
    await role(page, "Finish in the browser").click();
    await expect(page.locator("#review-status")).toHaveText(said);
  }
});

// A computer whose opener finds no browser: the report is still finished,
// from the issue page the review links.
test("a report can be finished without a browser", async ({ page }) => {
  for (const [clipboard, said] of [
    [
      true,
      "The browser could not be opened. The report is copied: open the linked page and paste it there.",
    ],
    [
      false,
      "The browser could not be opened. The report is selected: press Ctrl+C, open the linked page and paste it there.",
    ],
  ] as const) {
    await open(page, { account: { state: "signed_out" }, opened: false, whole: false, clipboard });
    if (clipboard) await toReview(page);
    await role(page, "Finish in the browser").click();
    await expect(page.locator("#review-status")).toHaveText(said);
    await expect(page.getByRole("link", { name: "Open the issue page" })).toHaveAttribute(
      "href",
      ISSUE_PAGE,
    );
  }

  // What the loop above left in the page's keeping would show its review
  // again on a page that opens anew: this last part starts from nothing.
  await page.evaluate(() => sessionStorage.removeItem("page"));
  await open(page, { account: { state: "signed_out" }, opened: false });
  await toReview(page);
  await role(page, "Finish in the browser").click();
  await expect(page.locator("#review-status")).toHaveText(
    "The browser could not be opened. Send the report from the linked page.",
  );
});

// The linked issue page opens in a tab of its own, so the review that links
// it — and the report it holds — stays in reach beside it.
test("the linked issue page opens in a new tab", async ({ page }) => {
  await open(page, { account: { state: "signed_out" }, opened: false });
  await toReview(page);
  await role(page, "Finish in the browser").click();
  const link = page.getByRole("link", { name: "Open the issue page" });
  await expect(link).toHaveAttribute("href", ISSUE_PAGE);
  // The issue page itself is not fetched: only where the link opened is
  // checked.
  await page.context().route(
    (url) => url.href.startsWith(ISSUE_PAGE),
    (route) => route.fulfill({ contentType: "text/html", body: "" }),
  );
  const newTab = page.waitForEvent("popup");
  await link.click();
  const tab = await newTab;
  await expect(tab).toHaveURL(/forager\/issues\/new\?title=/);
  expect(page.context().pages()).toHaveLength(2);
  await expect(page).toHaveURL(/feedback/);
  await expect(page.locator("#review-status")).toHaveText(
    "The browser could not be opened. Send the report from the linked page.",
  );
});

test("without a sign-in the report can be finished, and sent once there is one", async ({
  page,
}) => {
  await open(page, { account: { state: "signed_out" } });
  await toReview(page);
  await expect(
    page.getByRole("heading", { name: "Forager is not signed in to GitHub" }),
  ).toBeFocused();
  await expect(page.locator("#public-note")).toBeHidden();
  await expect(role(page, "Send")).toHaveCount(0);
  await expect(role(page, "Finish in the browser")).toBeVisible();
  await expect(role(page, "Copy")).toBeVisible();
  await expect(page.getByRole("link", { name: "Open setup checklist" })).toHaveAttribute(
    "href",
    "first-run.html",
  );
  await scripted(page, (it) => {
    it.answers.account = { state: "signed_in", login: "example-user" };
  });
  await role(page, "Try again").click();
  await expect(role(page, "Send")).toBeVisible();
  await expect(page.locator("#outcome")).toBeHidden();
  await expect(page.locator("#text")).toHaveValue(REPORT);
  expect(await calls(page, "send_feedback")).toEqual([]);
});

test("a sign-in GitHub does not confirm is told apart", async ({ page }) => {
  await open(page, { account: { state: "unverified" } });
  await toReview(page);
  await expect(page.locator("#outcome-title")).toHaveText("GitHub did not confirm the sign-in");
  await expect(page.locator("#outcome-link")).toBeHidden();
});

test("an uncertain send is looked for before another is offered", async ({ page }) => {
  await open(page, {
    send: [{ state: "uncertain", looked: false }, ...answers.send],
    look: [
      { state: "uncertain", looked: false },
      { state: "uncertain", looked: true },
    ],
  });
  await toReview(page);
  await role(page, "Send").click();
  await expect(page.getByRole("heading", { name: "It may have been sent" })).toBeFocused();
  await expect(role(page, "Finish in the browser")).toBeHidden();
  await expect(page.getByRole("link", { name: "Open the issue list" })).toHaveAttribute(
    "href",
    ISSUES,
  );
  for (const command of ["Send", "Try again"]) await expect(role(page, command)).toHaveCount(0);
  await role(page, "Check again").click();
  await expect(role(page, "Check again")).toBeVisible();
  await role(page, "Check again").click();
  await expect(page.locator("#outcome-detail")).toHaveText(
    "GitHub's answer never came. The report is not in the issue list, so you can send it again.",
  );
  expect((await calls(page, "send_feedback")).length).toBe(1);
  await role(page, "Try again").click();
  await expect(page.getByText("Sent. Thank you.")).toBeVisible();
});

test("an uncertain send that arrived is shown as sent", async ({ page }) => {
  await open(page, {
    send: [{ state: "uncertain", looked: false }],
    look: [{ state: "sent", number: 77, held: false }],
  });
  await toReview(page);
  await role(page, "Send").click();
  await role(page, "Check again").click();
  await expect(page.getByText("Your report is issue #77.")).toBeVisible();
  expect((await calls(page, "send_feedback")).length).toBe(1);
});

test("a security problem has its own way", async ({ page }) => {
  await open(page);
  await expect(page.getByRole("link", { name: "Report it privately" })).toHaveAttribute(
    "href",
    "https://github.com/hivecommons/forager/blob/main/SECURITY.md",
  );
});

// The main window as it opens, and its smallest size.
const SIZES = [
  { width: 800, height: 600 },
  { width: 600, height: 500 },
];
const LONG = "a-long-word-without-a-space-".repeat(8);

for (const colorScheme of ["light", "dark"] as const) {
  test(`every step fits and is accessible, ${colorScheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    await open(page, {
      send: [{ state: "not_sent", why: "GitHub could not be reached." }, ...answers.send],
      issues: [{ number: 57, title: `The model list is empty ${LONG}` }],
      account: { state: "signed_in", login: "a".repeat(39) },
    });
    const check = async (step: string) => {
      for (const size of SIZES) {
        await page.setViewportSize(size);
        const wide = await page.locator("html, .main, .main *").evaluateAll((elements) =>
          elements
            .filter((el) => el.scrollWidth > el.clientWidth + 1 && el.clientWidth > 0)
            .filter((el) => !["TEXTAREA", "INPUT", "SELECT"].includes(el.tagName))
            .map((el) => el.id || el.className || el.tagName),
        );
        expect(wide, `${step} at ${size.width}`).toEqual([]);
      }
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations, step).toEqual([]);
    };
    await fill(page);
    await check("problem");
    await title(page).fill("");
    await role(page, "I have an idea").click();
    await design(page).check();
    await role(page, "Review").click();
    await check("design with errors");
    await role(page, "Something is wrong").click();
    await toReview(page);
    await check("review");
    await role(page, "Send").click();
    await expect(page.getByText("Not sent")).toBeVisible();
    await check("not sent");
    await role(page, "Try again").click();
    await expect(page.getByText("Sent. Thank you.")).toBeVisible();
    await check("sent");
  });
}
