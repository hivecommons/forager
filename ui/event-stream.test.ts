import assert from "node:assert/strict";
import { test } from "node:test";
import { openStream, type Hears, type Sharing, type Stream } from "./event-stream.ts";

/// The streams opened to the server, faked: each can be told an event.
class FakeSource {
  static opened: FakeSource[] = [];
  onopen: ((event: Event) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  listeners = new Map<string, (event: MessageEvent) => void>();
  closed = false;
  readyState = 0;
  readonly url: string;
  constructor(url: string) {
    this.url = url;
    FakeSource.opened.push(this);
  }
  addEventListener(name: string, fn: (event: MessageEvent) => void) {
    this.listeners.set(name, fn);
  }
  close() {
    this.closed = true;
  }
  /// The server refuses the stream, as a Forager started since refuses the
  /// tab of the one before it: the browser closes it, and tries no more.
  refuse() {
    this.readyState = 2;
    this.onerror?.(new Event("error"));
  }
  tell(name: string, data: unknown) {
    this.listeners.get(name)?.({ data: JSON.stringify(data) } as MessageEvent);
  }
}

/// One browser: its locks, which go to one tab at a time in the order asked,
/// and its channels between tabs, which carry a message to every other tab
/// later, as a browser does.
function browser(): Sharing {
  type Waiting = { run: () => Promise<void>; done: () => void };
  const queue: Waiting[] = [];
  let held = false;
  const next = () => {
    if (held || queue.length === 0) return;
    held = true;
    const { run, done } = queue.shift()!;
    void run().then(() => {
      held = false;
      done();
      next();
    });
  };
  type Port = { onmessage: ((event: MessageEvent) => void) | null; closed: boolean };
  const ports: Port[] = [];
  return {
    locks: {
      request: ((_name: string, run: () => Promise<void>) =>
        new Promise<void>((done) => {
          queue.push({ run, done });
          next();
        })) as unknown as LockManager["request"],
    },
    channel() {
      const port: Port & Pick<BroadcastChannel, "postMessage" | "close"> = {
        onmessage: null,
        closed: false,
        postMessage(data: unknown) {
          // As a browser: a message sent on a closed channel reaches no one.
          if (this.closed) return;
          const copy = structuredClone(data);
          for (const other of ports)
            if (other !== port)
              setTimeout(() => {
                if (!other.closed) other.onmessage?.({ data: copy } as MessageEvent);
              });
        },
        close() {
          this.closed = true;
        },
      };
      ports.push(port);
      return port;
    },
  };
}

/// A tab's stream, and what it heard.
function tab(sharing: Sharing | null) {
  const heard: string[] = [];
  const hears: Hears = {
    open: () => heard.push("open"),
    error: () => heard.push("error"),
    event: (name, data) => heard.push(`${name} ${data}`),
  };
  const stream = openStream(hears, sharing, FakeSource);
  return { heard, stream };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 5));

test("twenty tabs share one stream, and every tab hears its events", async () => {
  FakeSource.opened = [];
  const sharing = browser();
  const tabs = Array.from({ length: 20 }, () => tab(sharing));
  await settle();
  // One connection held, however many tabs: the browser keeps only six.
  assert.equal(FakeSource.opened.length, 1);
  const [source] = FakeSource.opened;
  assert.equal(source.url, "/api/events");
  source.onopen?.(new Event("open"));
  source.tell("forager://state", { mode: "Working" });
  source.tell("forager://channel", { id: "a", message: 1 });
  await settle();
  for (const { heard } of tabs)
    assert.deepEqual(heard, [
      "open",
      'forager://state {"mode":"Working"}',
      'forager://channel {"id":"a","message":1}',
    ]);
});

test("a tab opened later is told the stream is open and the last state", async () => {
  FakeSource.opened = [];
  const sharing = browser();
  tab(sharing);
  await settle();
  const [source] = FakeSource.opened;
  source.onopen?.(new Event("open"));
  source.tell("forager://state", { mode: "Idle" });
  await settle();
  const later = tab(sharing);
  await settle();
  assert.equal(FakeSource.opened.length, 1);
  assert.deepEqual(later.heard, ["open", 'forager://state {"mode":"Idle"}']);

  // A service that went takes the last state with it, as on the server.
  source.tell("forager://disconnected", null);
  await settle();
  const after = tab(sharing);
  await settle();
  assert.deepEqual(after.heard, ["open"]);
});

test("every tab hears that the server is gone", async () => {
  FakeSource.opened = [];
  const sharing = browser();
  const tabs = [tab(sharing), tab(sharing), tab(sharing)];
  await settle();
  FakeSource.opened[0].onerror?.(new Event("error"));
  await settle();
  for (const { heard } of tabs) assert.deepEqual(heard, ["error"]);
});

test("when the tab that reads the stream closes, another opens it for the rest", async () => {
  FakeSource.opened = [];
  const sharing = browser();
  const first = tab(sharing);
  const second = tab(sharing);
  const third = tab(sharing);
  await settle();
  assert.equal(FakeSource.opened.length, 1);
  first.stream.close();
  await settle();
  assert.ok(FakeSource.opened[0].closed);
  assert.equal(FakeSource.opened.length, 2);
  const now = FakeSource.opened[1];
  now.onopen?.(new Event("open"));
  now.tell("forager://state", { mode: "Paused" });
  await settle();
  for (const { heard } of [second, third])
    assert.deepEqual(heard, ["open", 'forager://state {"mode":"Paused"}']);
  assert.deepEqual(first.heard, []);
});

test("a tab that asked how things stand is not told again what it heard meanwhile", async () => {
  FakeSource.opened = [];
  const sharing = browser();
  const first = tab(sharing);
  const second = tab(sharing);
  const third = tab(sharing);
  await settle();
  first.stream.close();
  // One turn only, as a busy browser can be: the lock has passed on and the
  // next tab has opened its stream, but the `hello` of the waiting tab has
  // not reached the new reader yet. The reader opens and tells the state to
  // every tab before it answers that `hello`.
  await new Promise((resolve) => setTimeout(resolve));
  const now = FakeSource.opened[1];
  now.onopen?.(new Event("open"));
  now.tell("forager://state", { mode: "Paused" });
  await settle();
  // What the waiting tab heard from the reader is not told to it again by
  // the answer to its `hello`.
  for (const { heard } of [second, third])
    assert.deepEqual(heard, ["open", 'forager://state {"mode":"Paused"}']);
  assert.deepEqual(first.heard, []);
});

test("a tab that has closed its stream does not read it for the others", async () => {
  FakeSource.opened = [];
  const sharing = browser();
  const first = tab(sharing);
  const second = tab(sharing);
  const third = tab(sharing);
  await settle();
  // Forager has quit: every tab closes its stream.
  second.stream.close();
  first.stream.close();
  await settle();
  assert.equal(FakeSource.opened.length, 2);
  third.stream.close();
  await settle();
  assert.equal(FakeSource.opened.length, 2);
  assert.ok(FakeSource.opened.every((source) => source.closed));
});

test("an event another tab listens for is read for it too", async () => {
  FakeSource.opened = [];
  const sharing = browser();
  tab(sharing);
  const other = tab(sharing);
  await settle();
  other.stream.listen("forager://news");
  await settle();
  FakeSource.opened[0].tell("forager://news", "hello");
  await settle();
  assert.deepEqual(other.heard, ['forager://news "hello"']);
});

test("a browser that cannot share the stream gets one in each tab", async () => {
  FakeSource.opened = [];
  const one = tab(null);
  tab(null);
  assert.equal(FakeSource.opened.length, 2);
  FakeSource.opened[0].onopen?.(new Event("open"));
  FakeSource.opened[0].tell("forager://state", { mode: "Idle" });
  assert.deepEqual(one.heard, ["open", 'forager://state {"mode":"Idle"}']);
});

test("every tab hears that Forager has quit, also over the shared channel", async () => {
  FakeSource.opened = [];
  const sharing = browser();
  // As `ui/browser.ts` hears `forager://exited`: the tab closes its stream
  // at once, which closes the channel the tabs share.
  const quits = () => {
    const heard: string[] = [];
    let stream: Stream | null = null;
    const hears: Hears = {
      open: () => heard.push("open"),
      error: () => heard.push("error"),
      event: (name, data) => {
        heard.push(`${name} ${data}`);
        if (name === "forager://exited") stream?.close();
      },
    };
    stream = openStream(hears, sharing, FakeSource);
    return { heard };
  };
  const tabs = [quits(), quits()];
  await settle();
  const [source] = FakeSource.opened;
  source.onopen?.(new Event("open"));
  source.tell("forager://exited", null);
  await settle();
  for (const { heard } of tabs) assert.deepEqual(heard, ["open", "forager://exited null"]);
  // No tab takes the stream over: Forager has quit.
  assert.equal(FakeSource.opened.length, 1);
});

test("a tab of a Forager that no longer runs leaves the stream to a tab of the one that runs", async () => {
  FakeSource.opened = [];
  const sharing = browser();
  // The old tab reads the stream; its Forager ends without Quit.
  const old = tab(sharing);
  await settle();
  const [gone] = FakeSource.opened;
  gone.onopen?.(new Event("open"));
  gone.onerror?.(new Event("error"));
  await settle();
  // Forager starts again, and a tab is opened on it beside the old one,
  // before the old tab tries its stream again.
  const fresh = tab(sharing);
  await settle();
  // The old tab's stream is refused for good by the new Forager.
  gone.refuse();
  await settle();
  // The new tab reads the stream now, and was never told Forager is not
  // running.
  assert.equal(FakeSource.opened.length, 2);
  const now = FakeSource.opened[1];
  now.onopen?.(new Event("open"));
  now.tell("forager://state", { mode: "Working" });
  await settle();
  assert.deepEqual(fresh.heard, ["open", 'forager://state {"mode":"Working"}']);
  // The old tab goes on saying it must be opened again, and hears no more.
  assert.deepEqual(old.heard, ["open", "error", "error"]);
  // A tab opened after it is told how things stand by the new reader.
  const later = tab(sharing);
  await settle();
  assert.deepEqual(later.heard, ["open", 'forager://state {"mode":"Working"}']);
  assert.equal(FakeSource.opened.length, 2);
});

test("a tab whose own stream is refused for good says the server is gone", () => {
  FakeSource.opened = [];
  const one = tab(null);
  FakeSource.opened[0].refuse();
  assert.deepEqual(one.heard, ["error"]);
});
