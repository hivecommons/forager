import assert from "node:assert/strict";
import { test } from "node:test";
import {
  act,
  Channel,
  invoke as browserInvoke,
  listen,
  NOT_RUNNING,
  QUIT,
  clearEnded,
  showEnded,
  showQuit,
} from "./browser.ts";
import { ServiceError } from "./service-error.ts";
import { invoke } from "./commands.ts";

// These tests fake the stream of one tab that reads it itself, as in a
// browser without Web Locks. How the tabs share one stream is tested in
// event-stream.test.ts.
Object.defineProperty(globalThis, "navigator", { value: {}, configurable: true });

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

test("browser: a refusal is its words, with the service's code kept beside them", async () => {
  serve(422, "The relay could not be stopped (RELAY_STOP_FAILED)");
  await assert.rejects(
    invoke("quit", { finishFirst: false }),
    (e) =>
      e instanceof ServiceError &&
      String(e) === "The relay could not be stopped" &&
      e.code === "RELAY_STOP_FAILED",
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

/// A page faked for the notices of a tab Forager no longer answers: an
/// element the notices are put in, a dialog that may be open, and a body with
/// children that can be made unusable.
function fakePage() {
  const element = (id = ""): Record<string, unknown> => ({
    id,
    className: "",
    textContent: "",
    inert: false,
    setAttribute(name: string, value: string) {
      this[name] = value;
    },
    remove(this: Record<string, unknown>) {
      body.children = body.children.filter((child) => child !== this);
      if (made === this) made = null;
    },
  });
  let made: Record<string, unknown> | null = null;
  const dialogs = [
    {
      open: true,
      close() {
        this.open = false;
      },
    },
  ];
  const body = {
    children: [element("sidebar"), element("main")],
    prepend(el: Record<string, unknown>) {
      this.children = [el, ...this.children];
    },
  };
  const doc = {
    getElementById: (id: string) => (made?.id === id ? made : null),
    createElement: () => ((made = element()), made),
    querySelectorAll: (selector: string) => (selector === "dialog[open]" ? [dialogs[0]] : []),
    body,
  };
  return {
    doc,
    body,
    dialogs,
    notice: () => made,
  };
}

/// The stream of events, faked. It is opened once, so the first test that
/// listens owns the one source there is; the tests after it fire their events
/// through this map all the same.
const stream = new Map<string, (event: { data: string }) => void>();
const sources: { onerror: (() => void) | null }[] = [];
let streamClosed = false;

class FakeEventSource {
  onopen = () => {};
  onerror: (() => void) | null = null;
  constructor() {
    sources.push(this);
  }
  addEventListener(name: string, fn: (event: { data: string }) => void) {
    stream.set(name, fn);
  }
  close() {
    streamClosed = true;
  }
}

test("browser: an old session tab tells you to reopen it from the relay card", async () => {
  const page = fakePage();
  const scope = `/session/${"a".repeat(64)}`;
  const stub = (name: string, value: unknown) =>
    Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
  const globals = ["location", "document", "window", "fetch"] as const;
  const previous = globals.map((name) => Object.getOwnPropertyDescriptor(globalThis, name));
  try {
    stub("location", { pathname: `${scope}/session.html` });
    stub("document", page.doc);
    stub("fetch", async () => {
      throw new TypeError("Failed to fetch");
    });
    const advice = /start forager .* then choose open session on the relay's card/i;
    await assert.rejects(browserInvoke("session_view"), (error) => advice.test(String(error)));
    assert.match(String(page.notice()!.textContent), advice);

    const expired =
      "This session tab has expired. Start Forager from the app menu, then choose Open session on the relay's card.";
    const sent = serve(403, expired);
    await assert.rejects(browserInvoke("session_view"), (error) => error === expired);
    assert.equal(sent[0].url, `${scope}/api/invoke/session_view`);
    assert.equal(page.notice()!.textContent, expired);
  } finally {
    globals.forEach((name, index) => {
      const descriptor = previous[index];
      if (descriptor) Object.defineProperty(globalThis, name, descriptor);
      else Reflect.deleteProperty(globalThis, name);
    });
  }
});

// This test ends Forager on purpose, after which this module answers nothing
// any more, so it runs before the tests that listen for less final events.
test("browser: when Forager has quit the tab says only that, and hears no more", async () => {
  const page = fakePage();
  Object.assign(globalThis, { document: page.doc, EventSource: FakeEventSource });
  // A quit is not a lost connection: the pages are not told the service is
  // gone, which would offer a restart that cannot work.
  let losses = 0;
  await listen<null>("forager://disconnected", () => {
    losses++;
  });
  stream.get("forager://exited")!({ data: "null" });

  assert.ok(streamClosed, "the stream of events is closed");
  assert.equal(losses, 0);
  assert.equal(page.dialogs[0].open, false);
  const notice = page.notice()!;
  assert.equal(notice.textContent, QUIT);
  assert.equal(notice.className, "forager-quit");

  // The connection dropping afterwards, and a command that cannot run, tell
  // the tab nothing new: it keeps saying that Forager has quit.
  sources[0].onerror?.();
  Object.assign(globalThis, {
    fetch: async () => {
      throw new TypeError("Failed to fetch");
    },
  });
  await assert.rejects(browserInvoke("get_state"), (e) => e === NOT_RUNNING);
  assert.equal(notice.textContent, QUIT);
  assert.equal(notice.className, "forager-quit");
  assert.equal(losses, 0);
});

test("browser: a tab hears the service disconnect while the server answers", async () => {
  // The server sends `forager://disconnected` on the stream of events when
  // the background service is gone but the server itself still answers:
  // the tab must hear it there, not only when the server is gone.
  Object.assign(globalThis, { EventSource: FakeEventSource });
  const heard: unknown[] = [];
  const stop = await listen<null>("forager://disconnected", ({ payload }) => heard.push(payload));
  stream.get("forager://disconnected")!({ data: "null" });
  assert.deepEqual(heard, [null]);
  stop();
});

test("browser: a channel that ended hears nothing the server still sends it", () => {
  // A command whose page is done with it closes its channel: what the server
  // still sends it — an opener's answer that comes after its deadline — must
  // not change the page that no longer waits for it.
  const heard: unknown[] = [];
  const channel = new Channel<unknown>((message) => heard.push(message));
  // What the server sends a channel, by the id it was given.
  const sent = (message: unknown) =>
    stream.get("forager://channel")!({ data: JSON.stringify({ id: channel.__channel, message }) });
  sent("while the page waited");
  channel.close();
  sent("after the page was done");
  assert.deepEqual(heard, ["while the page waited"]);
});

test("browser: a Forager that is not running is said so at the top, once, as an error", () => {
  const page = fakePage();
  showEnded(NOT_RUNNING, page.doc as unknown as Document);
  showEnded(NOT_RUNNING, page.doc as unknown as Document);
  const notice = page.notice()!;
  // One notice, first in the page, that says why as an error.
  assert.equal(page.body.children[0], notice);
  assert.equal(page.body.children.length, 3);
  assert.equal(notice.textContent, NOT_RUNNING);
  assert.equal(notice.className, "page-alert text-danger");
  assert.equal(notice.role, "alert");
});

test("browser: the notice that Forager is not running goes when the stream is open again", () => {
  const page = fakePage();
  showEnded(NOT_RUNNING, page.doc as unknown as Document);
  clearEnded(page.doc as unknown as Document);
  assert.equal(page.notice(), null);
  assert.equal(page.body.children.length, 2);
  // A quit stays said.
  showQuit(QUIT, page.doc as unknown as Document);
  clearEnded(page.doc as unknown as Document);
  assert.equal(page.notice()!.textContent, QUIT);
});

test("browser: a quit that worked closes the dialogs and covers the page", () => {
  const page = fakePage();
  showQuit(QUIT, page.doc as unknown as Document);
  // An open dialog does not stay over the message.
  assert.equal(page.dialogs[0].open, false);
  const notice = page.notice()!;
  assert.equal(notice.textContent, QUIT);
  // Not an error, and nothing on the page can be used.
  assert.equal(notice.className, "forager-quit");
  for (const child of page.body.children)
    assert.equal(child.inert, child !== notice, `the ${child.id} can still be used`);
});
