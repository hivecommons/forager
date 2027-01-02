// A command is a POST to `/api/invoke/<command>`, or from a session tab to
// `/session/<id>/api/invoke/<command>`; events and the messages of
// channels come from one stream of server-sent events, `/api/events`, which
// the tabs of this browser share (`./event-stream.ts`). The browser sends the
// cookie with Forager's secret itself: no page can read it.

import { openStream, type Stream } from "./event-stream.ts";

/// Events the server sends besides those of the pages.
const CHANNEL_EVENT = "forager://channel";
const EXITED_EVENT = "forager://exited";

/// Commands that return an action for the tab to take.
const ACTIONS = new Set([
  "open_on_github",
  "open_hive_list",
  "open_permissions",
  "open_help",
  "proceed_to_consent",
  "show_settings",
  "close_permissions_window",
  "open_session",
]);

/// What the tab does for a command of [`ACTIONS`].
export type Action =
  | { action: "open"; url: string; name: string | null }
  | { action: "navigate"; url: string }
  | { action: "close" };

type Handler = (payload: unknown) => void;

const handlers = new Map<string, Set<Handler>>();
const channels = new Map<string, (message: unknown) => void>();
let source: Stream | null = null;
let opened: Promise<void> | null = null;
let ended = false;

/// The words a tab shows when Forager no longer answers it.
export const NOT_RUNNING =
  "Forager is not running. Start Forager again from the app menu, then reload this tab.";
const SESSION_NOT_RUNNING =
  "Forager is not running. Start Forager again from the app menu, then choose Open session on the relay's card.";
export const QUIT =
  "Forager has quit. Start Forager again from the app menu, then reload this tab.";

function deliver(event: string, payload: unknown): void {
  for (const handler of handlers.get(event) ?? []) handler(payload);
}

/// The element that says Forager no longer answers this tab, made once and
/// kept as the first thing in the page. It is taken out of the page's layout
/// (see `#forager-ended` in app.css), so the page keeps its shape.
function endedNotice(doc: Document): HTMLElement {
  let notice = doc.getElementById("forager-ended");
  if (!notice) {
    notice = doc.createElement("p");
    notice.id = "forager-ended";
    notice.setAttribute("role", "alert");
    doc.body.prepend(notice);
  }
  return notice;
}

/// Show `text` at the top of the page, once, for a tab whose Forager is not
/// running: an error, while the page keeps its shape.
export function showEnded(text: string, doc: Document | undefined = globalThis.document): void {
  if (!doc) return;
  const notice = endedNotice(doc);
  notice.className = "page-alert text-danger";
  notice.textContent = text;
}

/// The stream is open again: a notice that Forager is not running goes. One
/// that says Forager has quit stays.
export function clearEnded(doc: Document | undefined = globalThis.document): void {
  const notice = doc?.getElementById("forager-ended");
  if (notice && notice.className !== "forager-quit") notice.remove();
}

/// Forager has quit: close what is open, cover the page and make nothing on
/// it usable, so the tab says one thing — Forager has quit, and how to start
/// it again — and no control looks usable. A quit that worked is no error,
/// and no lost connection.
export function showQuit(text = QUIT, doc: Document | undefined = globalThis.document): void {
  if (!doc) return;
  for (const dialog of doc.querySelectorAll<HTMLDialogElement>("dialog[open]")) dialog.close();
  const notice = endedNotice(doc);
  for (const child of [...doc.body.children])
    if (child !== notice) (child as HTMLElement).inert = true;
  notice.className = "forager-quit";
  notice.textContent = text;
}

/// Open the stream of events, once, and resolve when it is open.
function connect(): Promise<void> {
  if (opened) return opened;
  opened = new Promise<void>((resolve) => {
    source = openStream({
      open: () => {
        if (!ended) clearEnded();
        resolve();
      },
      error: () => {
        // The server is gone, or answers no more: the pages say the service
        // does not answer, and the tab says why. The stream tries again.
        // After Forager has quit there is nothing left to say or to hear.
        if (ended) return;
        deliver("forager://disconnected", null);
        showEnded(NOT_RUNNING);
        resolve();
      },
      event: (name, data) => {
        if (name === CHANNEL_EVENT) {
          const { id, message } = JSON.parse(data);
          channels.get(id)?.(message);
        } else if (name === EXITED_EVENT) {
          // A quit that worked. The tab says only that, over the whole page:
          // it is not a lost connection, so the pages are not told the
          // service is gone, which would show a restart they cannot use.
          ended = true;
          source?.close();
          showQuit();
        } else if (handlers.has(name)) {
          // The server's own `forager://disconnected` — the service is gone
          // while the server still answers — is heard here too; `error`
          // covers only the server itself being gone.
          deliver(name, JSON.parse(data));
        }
      },
    });
    for (const event of handlers.keys()) source.listen(event);
  });
  return opened;
}

/// Whether `args` gives a command a channel, whose messages come by the
/// stream of events: it has to be open before the command runs.
function hasChannel(args?: Record<string, unknown>): boolean {
  return Object.values(args ?? {}).some(
    (value) => typeof value === "object" && value !== null && "__channel" in value,
  );
}

/// Carry out a navigation action from the server.
export function act(
  answer: Action,
  win: Pick<Window, "open" | "close" | "location"> = window,
): void {
  if (answer.action === "open") {
    // Forager's own pages reuse their named tabs. An external page gets no
    // way back here.
    if (answer.url.startsWith("/")) win.open(answer.url, answer.name ?? "_blank");
    else win.open(answer.url, "_blank", "noopener,noreferrer");
  } else if (answer.action === "navigate") {
    win.location.assign(answer.url);
  } else {
    win.close();
  }
}

/// Run the command `command` on the Forager that serves this tab. A refusal
/// is returned as the error's text.
export async function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (hasChannel(args)) await connect();
  const sessionScope = globalThis.location?.pathname.match(/^\/session\/[0-9a-f]{64}(?=\/)/)?.[0];
  let response: Response;
  try {
    response = await fetch(`${sessionScope ?? ""}/api/invoke/${encodeURIComponent(command)}`, {
      method: "POST",
      headers: { "content-type": "application/json", "x-forager-request": "1" },
      body: JSON.stringify(args ?? {}),
      credentials: "same-origin",
    });
  } catch {
    // After a quit that worked the tab already says so: that stays.
    const message = sessionScope ? SESSION_NOT_RUNNING : NOT_RUNNING;
    if (!ended) showEnded(message);
    throw message;
  }
  const answer = await response.json().catch(() => null);
  if (!response.ok) {
    if (sessionScope && response.status === 403 && typeof answer === "string") showEnded(answer);
    throw typeof answer === "string" ? answer : `Forager could not do ${command}.`;
  }
  if (ACTIONS.has(command) && answer && typeof answer === "object" && "action" in answer) {
    act(answer as Action);
    return undefined as T;
  }
  return answer as T;
}

/// A channel for a command's progress: sent as its id, which the server
/// names in each message.
export class Channel<T> {
  readonly __channel = crypto.randomUUID();
  constructor(onmessage: (message: T) => void) {
    channels.set(this.__channel, onmessage as (message: unknown) => void);
  }
  /// Hear nothing this channel is sent from now on. A command whose page is
  /// done with it is closed when it ends, so what the server still sends it
  /// — an opener's answer that comes after its deadline — cannot change the
  /// page that no longer waits for it.
  close(): void {
    channels.delete(this.__channel);
  }
}

/// Call `handler` with each event `event` of this Forager.
export async function listen<T>(
  event: string,
  handler: (event: { payload: T }) => void,
): Promise<() => void> {
  const wrapped: Handler = (payload) => handler({ payload: payload as T });
  if (!handlers.has(event)) {
    handlers.set(event, new Set());
    void connect();
    // Before the stream opens: the server sends the last state first.
    source?.listen(event);
  }
  handlers.get(event)!.add(wrapped);
  return () => handlers.get(event)?.delete(wrapped);
}
