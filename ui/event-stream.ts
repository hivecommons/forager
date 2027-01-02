// One stream of Forager's events for every tab of this browser.
//
// The server speaks HTTP/1, and a browser keeps at most six connections open
// to one address, counted over all its tabs. A stream of server-sent events
// holds one of them for as long as its tab lives, so with a stream in every
// tab the seventh tab, and every command of the tabs already open, waited for
// ever (#976). Here one tab, the one that holds the lock `LOCK`, reads the
// stream and passes on what it hears to the other tabs of the same Forager
// over a `BroadcastChannel`. When that tab closes, the browser gives the lock
// to another, which opens the stream for them all.
//
// A browser without Web Locks or `BroadcastChannel` gets a stream in each tab,
// as before.

/// What a tab hears from the stream.
export interface Hears {
  /// The stream is open.
  open(): void;
  /// The server is gone, or answers no more. The stream tries again.
  error(): void;
  /// The event `name` with its data, as the server wrote it.
  event(name: string, data: string): void;
}

/// The stream of one tab.
export interface Stream {
  /// Hear the events named `name` too.
  listen(name: string): void;
  /// Hear nothing more.
  close(): void;
}

/// The events the server sends (`crates/forager-web/src/server.rs`). The tab
/// that reads the stream always hears them, so no tab misses the state the
/// server sends first while it is telling that tab what it listens for.
export const SERVER_EVENTS = [
  "forager://state",
  "forager://disconnected",
  "forager://channel",
  "forager://exited",
];

const STATE = "forager://state";

/// The lock held by the tab that reads the stream, and the channel it passes
/// the events on by. Both are of this origin only: another Forager has
/// another port, so another origin.
export const LOCK = "forager-events";
export const CHANNEL = "forager-events";

/// What the tabs tell each other.
export type Message =
  /// A tab starts, or has a new reader: it asks to be told how things stand.
  | { kind: "hello"; from: string; names: string[] }
  /// A tab hears the events `name` too.
  | { kind: "listen"; name: string }
  /// The answer to `hello`: whether the stream is open, and the last state.
  | { kind: "welcome"; to: string; open: boolean | null; state: string | null }
  /// Another tab reads the stream now.
  | { kind: "reader" }
  | { kind: "open" }
  | { kind: "error" }
  | { kind: "event"; name: string; data: string };

/// What the tabs share: the browser's locks, and a channel between the tabs.
export interface Sharing {
  locks: Pick<LockManager, "request">;
  channel(name: string): Pick<BroadcastChannel, "postMessage" | "close"> & {
    onmessage: ((event: MessageEvent) => void) | null;
  };
}

/// What is used of an `EventSource`.
export interface Source {
  onopen: ((event: Event) => void) | null;
  onerror: ((event: Event) => void) | null;
  addEventListener(name: string, listener: (event: MessageEvent<string>) => void): void;
  close(): void;
}

/// Open the stream in this tab itself, for the events named `names`.
function read(
  hears: Hears,
  names: Iterable<string>,
  eventSource: new (url: string) => Source,
): Stream {
  const source = new eventSource("/api/events");
  const heard = new Set<string>();
  source.onopen = () => hears.open();
  source.onerror = () => hears.error();
  const stream: Stream = {
    listen(name) {
      if (heard.has(name)) return;
      heard.add(name);
      source.addEventListener(name, (event) => hears.event(name, event.data));
    },
    close: () => source.close(),
  };
  for (const name of names) stream.listen(name);
  return stream;
}

/// The browser's own means to share the stream, when it has them.
function browserSharing(): Sharing | null {
  const locks = globalThis.navigator?.locks;
  if (!locks || typeof BroadcastChannel !== "function") return null;
  return { locks, channel: (name) => new BroadcastChannel(name) };
}

/// Open the stream for this tab, shared with the other tabs of this Forager
/// when `sharing` is given.
export function openStream(
  hears: Hears,
  sharing: Sharing | null = browserSharing(),
  eventSource: new (url: string) => Source = EventSource as new (url: string) => Source,
): Stream {
  if (!sharing) return read(hears, SERVER_EVENTS, eventSource);

  const me = crypto.randomUUID();
  const names = new Set(SERVER_EVENTS);
  const channel = sharing.channel(CHANNEL);
  const post = (message: Message) => channel.postMessage(message);
  let closed = false;

  // Set while this tab reads the stream for every tab.
  let reading: Stream | null = null;
  let open: boolean | null = null;
  let state: string | null = null;
  let stopReading: (() => void) | null = null;

  const reader: Hears = {
    open() {
      open = true;
      hears.open();
      post({ kind: "open" });
    },
    error() {
      open = false;
      hears.error();
      post({ kind: "error" });
    },
    event(name, data) {
      // The other tabs are told before this tab's own handler hears the
      // event: that handler may close this stream (Forager has quit), and a
      // message sent on a closed channel reaches no one.
      post({ kind: "event", name, data });
      // The state a tab that starts now is given, as the server gives it.
      if (name === STATE) state = data;
      else if (name === "forager://disconnected" || name === "forager://exited") state = null;
      hears.event(name, data);
    },
  };

  channel.onmessage = ({ data }: MessageEvent<Message>) => {
    if (closed) return;
    if (reading) {
      if (data.kind === "hello") {
        for (const name of data.names) reading.listen(name);
        post({ kind: "welcome", to: data.from, open, state });
      } else if (data.kind === "listen") {
        reading.listen(data.name);
      }
      return;
    }
    switch (data.kind) {
      case "reader":
        post({ kind: "hello", from: me, names: [...names] });
        break;
      case "welcome":
        if (data.to !== me) break;
        if (data.open === true) hears.open();
        else if (data.open === false) hears.error();
        if (data.state !== null) hears.event(STATE, data.state);
        break;
      case "open":
        hears.open();
        break;
      case "error":
        hears.error();
        break;
      case "event":
        if (names.has(data.name)) hears.event(data.name, data.data);
        break;
    }
  };

  // The lock is held until this tab closes, or hears nothing more: then the
  // next tab that waits for it reads the stream.
  void sharing.locks
    .request(
      LOCK,
      () =>
        new Promise<void>((release) => {
          if (closed) return release();
          stopReading = release;
          reading = read(reader, names, eventSource);
          post({ kind: "reader" });
        }),
    )
    // Without the lock, this tab reads the stream itself.
    .catch(() => {
      if (!closed && !reading) reading = read(reader, names, eventSource);
    });
  post({ kind: "hello", from: me, names: [...names] });

  return {
    listen(name) {
      if (names.has(name)) return;
      names.add(name);
      if (reading) reading.listen(name);
      else post({ kind: "listen", name });
    },
    close() {
      closed = true;
      reading?.close();
      reading = null;
      // The lock is given up one turn later: the events this tab has told
      // the others of are still on their way to them, and a tab handed the
      // reading role at once would ignore them, hearing only the server.
      const giveUp = stopReading as (() => void) | null;
      if (giveUp) setTimeout(giveUp);
      channel.close();
    },
  };
}
