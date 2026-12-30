import assert from "node:assert/strict";
import { test } from "node:test";
import { act, Channel, invoke as browserInvoke, listen, NOT_RUNNING } from "./browser.ts";
import { invoke } from "./tauri.ts";

type Sent = { url: string; init: RequestInit };

/// Answer every `fetch` with `status` and `body`, and keep what was sent.
function serve(status: number, body: unknown): Sent[] {
  const sent: Sent[] = [];
  Object.assign(globalThis, {
    window: {},
    fetch: async (url: string, init: RequestInit) => {
      sent.push({ url, init });
      return new Response(JSON.stringify(body), { status });
    },
  });
  return sent;
}

test("browser: without the window, a command is a call to the server with Forager's header", async () => {
  const sent = serve(200, { paused: true });
  assert.deepEqual(await invoke("pause", { relay: "bees-review" }), { paused: true });
  assert.equal(sent.length, 1);
  assert.equal(sent[0].url, "/api/invoke/pause");
  assert.equal(sent[0].init.method, "POST");
  assert.equal((sent[0].init.headers as Record<string, string>)["x-forager-request"], "1");
  assert.equal(sent[0].init.body, JSON.stringify({ relay: "bees-review" }));
});

test("browser: a refusal is its text, without the service's code, as in the window", async () => {
  serve(422, "The relay could not be stopped (RELAY_STOP_FAILED)");
  await assert.rejects(
    invoke("quit", { finishFirst: false }),
    (e) => e === "The relay could not be stopped",
  );
});

test("browser: a server that is gone says that Forager is not running", async () => {
  Object.assign(globalThis, {
    window: {},
    fetch: async () => {
      throw new TypeError("Failed to fetch");
    },
  });
  await assert.rejects(browserInvoke("get_state"), (e) => e === NOT_RUNNING);
});

test("browser: the window's commands for windows open a tab, move this one or close it", async () => {
  const opened: unknown[][] = [];
  const moved: string[] = [];
  let closed = false;
  const win = {
    open: (...args: unknown[]) => {
      opened.push(args);
      return null;
    },
    close: () => {
      closed = true;
    },
    location: { assign: (url: string) => moved.push(url) } as unknown as Location,
  };
  act({ action: "open", url: "/help/troubleshooting.html#x", name: "help" }, win);
  act({ action: "open", url: "https://github.com/o/r/issues/1", name: null }, win);
  act({ action: "navigate", url: "/choose-hive.html" }, win);
  act({ action: "close" }, win);
  assert.deepEqual(opened, [
    ["/help/troubleshooting.html#x", "help"],
    ["https://github.com/o/r/issues/1", "_blank", "noopener,noreferrer"],
  ]);
  assert.deepEqual(moved, ["/choose-hive.html"]);
  assert.ok(closed);

  // The page itself gets nothing back, as from the window.
  serve(200, { action: "navigate", url: "/consent.html?from=welcome" });
  const navigated: string[] = [];
  Object.assign(globalThis.window, { location: { assign: (url: string) => navigated.push(url) } });
  assert.equal(await invoke("proceed_to_consent"), undefined);
  assert.deepEqual(navigated, ["/consent.html?from=welcome"]);
});

test("browser: opening a session opens a tab on the session origin", async () => {
  serve(200, {
    action: "open",
    url: "http://127.0.0.2:47838/open?ticket=abc",
    name: "session",
  });
  // After `serve`, which puts its own `window` in place.
  const opened: unknown[][] = [];
  Object.assign(globalThis, {
    window: {
      open: (...args: unknown[]) => {
        opened.push(args);
        return null;
      },
    },
  });
  // The page itself gets nothing back, as from the window.
  assert.equal(await invoke("open_session", { relay: "bees" }), undefined);
  assert.deepEqual(opened, [
    ["http://127.0.0.2:47838/open?ticket=abc", "_blank", "noopener,noreferrer"],
  ]);
});

test("browser: each channel has an id of its own, which is all the server is sent", () => {
  const a = new Channel(() => {});
  const b = new Channel(() => {});
  assert.notEqual(a.__channel, b.__channel);
  assert.deepEqual(JSON.parse(JSON.stringify({ found: a })), { found: { __channel: a.__channel } });
});

test("browser: a tab hears the service disconnect while the server answers", async () => {
  // The server sends `forager://disconnected` on the stream of events when
  // the background service is gone but the server itself still answers:
  // the tab must hear it there, not only when the server is gone.
  const listeners = new Map<string, (event: { data: string }) => void>();
  Object.assign(globalThis, {
    EventSource: class {
      addEventListener(name: string, fn: (event: { data: string }) => void) {
        listeners.set(name, fn);
      }
      close() {}
    },
  });
  const heard: unknown[] = [];
  const stop = await listen<null>("forager://disconnected", ({ payload }) => heard.push(payload));
  listeners.get("forager://disconnected")!({ data: "null" });
  assert.deepEqual(heard, [null]);
  stop();
});
