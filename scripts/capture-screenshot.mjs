// Captures the Simple View screenshot that the Flathub metainfo links.
//
// Flathub requires a graphical application to carry at least one screenshot
// whose URL resolves, and its reviewers click the links in the metainfo. The
// metainfo links the image from a release tag, so the committed file
// flatpak/screenshots/simple-view.png must be inside the tagged tree (see
// docs/flathub.md).
//
// The Simple View shows live state from Forager's background service, which
// a build machine does not have. The capture therefore loads the built page
// in headless WebKit — the engine the app window runs in — with the same
// scripted "Working" state as tests/ui/simple-view.spec.ts: a task running
// on a hive, so the picture shows the page doing its job without a hive, a
// relay or a sign-in.
//
// Build the UI first (`npm run build`); the page is served from dist/:
//   node scripts/capture-screenshot.mjs
// CI runs the same command in .github/workflows/screenshot.yml and keeps the
// PNG as an artifact.
import { createServer } from "node:http";
import { mkdirSync, readFileSync, statSync } from "node:fs";
import { dirname, extname, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { webkit } from "@playwright/test";

const root = fileURLToPath(new URL("../", import.meta.url));
const dist = resolve(root, "dist");
const output = resolve(root, "flatpak/screenshots/simple-view.png");

// The window the app opens (src-tauri/tauri.conf.json): 800×600 logical
// pixels, captured at device scale 2 as on a hi-dpi screen, so the picture
// stays crisp where a software store shows it larger.
const VIEWPORT = { width: 800, height: 600 };
const DEVICE_SCALE_FACTOR = 2;

// The pages follow the desktop's colour scheme; the light one is captured.
const COLOUR_SCHEME = "light";

// A task 18 minutes into running the tests on a hive: the state of
// tests/ui/simple-view.spec.ts, unchanged, so capture and test agree on
// what the Simple View looks like while it works.
const state = {
  mode: "Working",
  reason: null,
  hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
  relay: {
    hive_name: "example-hive",
    status: "working",
    isolation: "podman",
    version: "6.0.0",
  },
  task: {
    repository: "example-org/example-repo",
    issue_or_pr: "#123",
    elapsed_seconds: 1080,
    progress: "Running the tests",
  },
  quota: {
    tool: "Claude Code",
    percent_remaining: 62,
    reserve_percent: 20,
    window_reset_seconds: null,
  },
};

// The hive the page says it has joined, as `joined_hives` answers.
const joined = [
  { name: "example-hive", hub: "https://hub.example", active: true, disabled: false },
];

// "Recent work" asks for the finished tasks by itself (`finished_tasks`).
// Three example tasks of the last day, each ended so many minutes before the
// capture, so the card shows what it shows after a working day and never its
// "did not answer" text.
const finished = [
  { minutes_ago: 35, number: 118, opened: 121 },
  { minutes_ago: 140, number: 112, opened: 117 },
  { minutes_ago: 265, number: 109, opened: 114 },
];

const MIME = {
  ".css": "text/css",
  ".html": "text/html",
  ".js": "text/javascript",
  ".json": "application/json",
  ".png": "image/png",
  ".svg": "image/svg+xml",
};

// A one-file static server for dist/, so the capture needs no other process
// and no fixed port: only GET requests for the page and its assets.
const serveDist = () =>
  new Promise((listening) => {
    const server = createServer((request, response) => {
      const sent = (status, body, type) => {
        response.writeHead(status, { "content-type": type ?? "text/plain" });
        response.end(body);
      };
      let file = null;
      try {
        // Only files inside dist/: the URL parser drops dot segments, the
        // leading slash is stripped so the path is joined under dist/, and
        // the result is checked to stay inside it.
        const url = new URL(request.url ?? "/", "http://localhost");
        const asked = resolve(dist, decodeURIComponent(url.pathname).replace(/^\/+/, ""));
        file = asked.startsWith(dist + sep) && statSync(asked).isFile() ? asked : null;
      } catch {
        file = null;
      }
      if (file === null) {
        sent(404, "Not found");
        return;
      }
      sent(200, readFileSync(file), MIME[extname(file)] ?? "application/octet-stream");
    });
    server.listen(0, "127.0.0.1", () => listening(server));
  });

const die = (message) => {
  console.error(`capture-screenshot: ${message}`);
  process.exit(1);
};

const server = await serveDist();
const browser = await webkit.launch();
try {
  const port = server.address().port;
  const page = await browser.newPage({
    viewport: VIEWPORT,
    deviceScaleFactor: DEVICE_SCALE_FACTOR,
    colorScheme: COLOUR_SCHEME,
  });
  // The scripted service of the test suite: get_state answers with the
  // state above, joined_hives and finished_tasks with the examples, and the
  // subscriptions the page opens on load register.
  await page.addInitScript(
    ({ state, joined, finished }) => {
      const MINUTE = 60_000;
      const repository = "example-org/example-repo";
      const tasks = finished.map(({ minutes_ago, number, opened }) => ({
        ended_at: new Date(Date.now() - minutes_ago * MINUTE).toISOString(),
        repository,
        number,
        result: "finished",
        rework: false,
        pushed: null,
        opened_pull_request: true,
        pull_requests: [{ repository, number: opened }],
        why: null,
        seconds: 1380,
        model: null,
        effort: null,
      }));
      Object.assign(window, {
        __TAURI__: {
          core: {
            async invoke(command) {
              if (command === "get_state") return state;
              if (command === "joined_hives") return joined;
              if (command === "finished_tasks") {
                return { state: "tasks", hive: "example-hive", tasks, more: false };
              }
              throw new Error(`The capture does not answer ${command}`);
            },
          },
          event: {
            async listen() {
              return () => {};
            },
          },
        },
      });
    },
    { state, joined, finished },
  );
  await page.goto(`http://127.0.0.1:${port}/simple-view.html`);

  // The state must have arrived and been rendered before anything is shot:
  // the label starts as "Connecting to the background service…", so wait
  // for it to say the scripted state is working, then check it exactly.
  const label = page.locator("#state-label");
  await label.filter({ hasText: "Working" }).waitFor();
  const mode = await label.textContent();
  if (mode !== "Working") die(`the Simple View did not reach the Working state: ${mode}`);
  await page
    .locator("dd[data-field='repository']")
    .filter({ hasText: "example-org/example-repo" })
    .waitFor();

  // "Recent work" must show the example tasks, not "Loading…" and not a
  // message that something did not answer.
  await page.locator(".work-summary").filter({ hasText: "In the last 24 hours" }).waitFor();
  const text = await page.locator("body").innerText();
  if (/did not answer|cannot be shown/.test(text)) {
    die("the Simple View shows a failure message");
  }

  // Let the state card's colour transition and the fonts finish, so the
  // capture is not taken mid-change (the contrast tests wait the same way).
  await page.evaluate(() =>
    Promise.all(
      document
        .getAnimations()
        .filter((animation) => animation instanceof CSSTransition)
        .map((animation) => animation.finished),
    ),
  );
  await page.evaluate(() => document.fonts.ready);

  mkdirSync(dirname(output), { recursive: true });
  await page.screenshot({ path: output });
} finally {
  await browser.close();
  server.close();
}

// A PNG of the viewport, at the size the device scale factor gives: a blank
// or clipped capture must not reach the repository.
const png = readFileSync(output);
const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const width = png.readUInt32BE(16);
const height = png.readUInt32BE(20);
if (!png.subarray(0, 8).equals(PNG_SIGNATURE)) die(`${output} is not a PNG`);
if (png.length < 1000) die(`${output} is too small to be the page (${png.length} bytes)`);
const expectedWidth = VIEWPORT.width * DEVICE_SCALE_FACTOR;
const expectedHeight = VIEWPORT.height * DEVICE_SCALE_FACTOR;
if (width !== expectedWidth || height !== expectedHeight) {
  die(`${output} is ${width}×${height}, not the ${expectedWidth}×${expectedHeight} viewport`);
}
console.log(`Captured ${output} (${png.length} bytes, ${width}×${height})`);
