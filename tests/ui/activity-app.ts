import type { Page } from "@playwright/test";

// The scripted app for the specs of finished tasks: tasks as the app gives them,
// a page that gets them, and what to look at.

// The main window as tauri.conf.json opens it, and its smallest size.
export const WINDOW = { width: 800, height: 600 };
export const SMALLEST = { width: 600, height: 500 };

// "Now" for the page. The hive writes its times in UTC.
export const NOW = "2026-12-24T14:10:00Z";
export const CLOCK = { locale: "en-GB", timezoneId: "UTC" };

export const relay = { status: "working", isolation: "podman" };
export const running = {
  repository: "example-org/garden-app",
  issue_or_pr: "#495",
  elapsed_seconds: 60,
};
export const working = {
  mode: "Working",
  reason: null,
  hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
  relay,
  task: running,
  quota: null,
  relay_model: null,
  relays: [],
  relay_roles: {},
};

export const task = (more: object = {}) => ({
  ended_at: "2026-12-24T14:05:00Z",
  repository: "example-org/garden-app",
  number: 482,
  result: "finished",
  rework: false,
  pushed: null,
  opened_pull_request: false,
  pull_requests: [],
  why: null,
  seconds: 1381,
  model: "claude-opus-5-5",
  effort: "high",
  ...more,
});
export const opened = (number: number) => ({
  opened_pull_request: true,
  pull_requests: [{ repository: "example-org/garden-app", number }],
});
export const tasks = [
  task(opened(491)),
  task({
    ended_at: "2026-12-24T12:31:00Z",
    repository: "example-org/docs",
    number: 118,
    result: "handed_back",
    why: "the relay lost its connection",
  }),
  task({
    ended_at: "2026-12-23T22:10:00Z",
    number: 471,
    rework: true,
    pushed: true,
    pull_requests: [{ repository: "example-org/garden-app", number: 471 }],
  }),
  task({ ended_at: "2026-12-23T21:00:00Z", number: 470, result: "no_result" }),
  task({
    ended_at: "2026-12-21T09:15:00Z",
    number: 460,
    result: "failed",
    why: "<img src=x onerror=alert(1)> " + "w".repeat(170),
  }),
];
export const list = (tasks: object[], more: object = {}) => ({
  state: "tasks",
  hive: "example-hive",
  tasks,
  more: false,
  ...more,
});

export interface TestWindow {
  calls: [string, unknown][];
  answer: unknown;
  held: (() => void)[] | null;
  send(event: string, payload: unknown): void;
}

// The page with a scripted app. `finished_tasks` answers with `answer`, and
// fails when that is null. Once `hold` was called an answer waits for `release`.
export const open = async (page: Page, url: string, answer: unknown, state: unknown = working) => {
  await page.clock.install({ time: new Date(NOW) });
  await page.addInitScript(
    ({ answer, state }) => {
      const handlers = new Map<string, ((event: { payload: unknown }) => void)[]>();
      const scripted: TestWindow = {
        calls: [],
        answer,
        held: null,
        send(event, payload) {
          for (const handler of handlers.get(event) ?? []) handler({ payload });
        },
      };
      Object.assign(window, scripted, {
        __TAURI__: {
          core: {
            async invoke(command: string, args?: unknown) {
              const test = window as unknown as TestWindow;
              test.calls.push([command, args]);
              if (command === "get_state") return state;
              if (command !== "finished_tasks") return null;
              const { answer, held } = test;
              if (held) await new Promise<void>((resolve) => held.push(resolve));
              if (answer === null) throw new Error("no service");
              return answer;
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
    { answer, state },
  );
  await page.goto(url);
};

export const answerWith = (page: Page, answer: unknown) =>
  page.evaluate((answer) => {
    (window as unknown as TestWindow).answer = answer;
  }, answer);
export const hold = (page: Page) =>
  page.evaluate(() => {
    (window as unknown as TestWindow).held = [];
  });
// Let the held answer number `index` go.
export const release = (page: Page, index: number) =>
  page.evaluate((index) => (window as unknown as TestWindow).held![index](), index);
export const send = (page: Page, event: string, payload: unknown) =>
  page.evaluate(
    ([event, payload]) => (window as unknown as TestWindow).send(event as string, payload),
    [event, payload],
  );
// The periods asked for, one entry for each time the hive was asked.
export const asked = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as TestWindow).calls
      .filter(([command]) => command === "finished_tasks")
      .map(([, args]) => (args as { days: number }).days),
  );

export const rows = (page: Page) => page.locator(".work > li");

// The boxes whose content does not fit sideways, and the controls past the
// window's edge.
export const overflow = (page: Page) =>
  page.evaluate(() => {
    const name = (el: Element) => `${el.tagName.toLowerCase()}#${el.id}.${el.className}`;
    const boxes = [...document.querySelectorAll<HTMLElement>("*")].filter((el) => {
      if (el === document.documentElement || el === document.body) return true;
      const { overflowX, overflowY } = getComputedStyle(el);
      return (overflowX !== "visible" || overflowY !== "visible") && el.clientWidth > 1;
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

export const SILENT = { state: "no_answer", hive: "example-hive" };

// Each answer, a part of what it shows, and the ways on it offers.
export const SITUATIONS: [name: string, answer: unknown, text: string, controls: string[]][] = [
  ["some work", list(tasks), "#482", []],
  ["no work", list([]), "No finished tasks in the last 7 days.", []],
  ["no answer", SILENT, "The hive did not answer, so your", ["Try again"]],
  [
    "signed out",
    { state: "signed_out", hive: "example-hive" },
    "Forager is not signed in to GitHub",
    ["Open setup checklist"],
  ],
  [
    "sign-in not confirmed",
    { state: "sign_in_unverified", hive: "example-hive" },
    "GitHub did not confirm your sign-in",
    ["Try again", "Open setup checklist"],
  ],
  ["no hive", { state: "no_hive" }, "No hive is chosen", ["Choose a hive"]],
];
