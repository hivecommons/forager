// Forager in a browser tab: what `ui/tauri.ts` calls when the page is not in
// Forager's window but served by `forager-web` (`crates/forager-web`).
//
// A command is a POST to `/api/invoke/<command>`; events and the messages of
// channels come from one stream of server-sent events, `/api/events`. The
// browser sends the cookie with Forager's secret itself: no page can read it.

/// Events the server sends besides those of the pages.
const CHANNEL_EVENT = "forager://channel";
const EXITED_EVENT = "forager://exited";

/// Commands that in the window open a window, open the browser or move the
/// main window. Their answer says what this tab does instead.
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
let source: EventSource | null = null;
let opened: Promise<void> | null = null;
let ended = false;

/// The words a tab shows when Forager no longer answers it.
export const NOT_RUNNING =
  "Forager is not running. Start Forager again from the app menu, then reload this tab.";
export const QUIT =
  "Forager has quit. Start Forager again from the app menu, then reload this tab.";

function deliver(event: string, payload: unknown): void {
  for (const handler of handlers.get(event) ?? []) handler(payload);
}

/// Show `text` at the top of the page, once, for a tab Forager no longer
/// answers.
export function showEnded(text: string, doc: Document | undefined = globalThis.document): void {
  if (!doc) return;
  let notice = doc.getElementById("forager-ended");
  if (!notice) {
    notice = doc.createElement("p");
    notice.id = "forager-ended";
    notice.className = "page-alert text-danger";
    notice.setAttribute("role", "alert");
    doc.body.prepend(notice);
  }
  notice.textContent = text;
}

/// Open the stream of events, once, and resolve when it is open.
function connect(): Promise<void> {
  if (opened) return opened;
  opened = new Promise<void>((resolve) => {
    source = new EventSource("/api/events");
    source.onopen = () => resolve();
    source.onerror = () => {
      // The server is gone, or answers no more: the pages say the service
      // does not answer, and the tab says why. `EventSource` tries again.
      deliver("forager://disconnected", null);
      if (!ended) showEnded(NOT_RUNNING);
      resolve();
    };
    source.addEventListener(CHANNEL_EVENT, (event) => {
      const { id, message } = JSON.parse((event as MessageEvent<string>).data);
      channels.get(id)?.(message);
    });
    source.addEventListener(EXITED_EVENT, () => {
      ended = true;
      source?.close();
      deliver("forager://disconnected", null);
      showEnded(QUIT);
    });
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

/// Do in this tab what the window did for `command`.
export function act(
  answer: Action,
  win: Pick<Window, "open" | "close" | "location"> = window,
): void {
  if (answer.action === "open") {
    // Forager's own pages are opened in a tab of their own name, as the
    // window had one Help window; a page on the web gets no way back here.
    if (answer.url.startsWith("/")) win.open(answer.url, answer.name ?? "_blank");
    else win.open(answer.url, "_blank", "noopener,noreferrer");
  } else if (answer.action === "navigate") {
    win.location.assign(answer.url);
  } else {
    win.close();
  }
}

/// Run the command `command` on the Forager that serves this tab. A refusal
/// is the error's text, as the window gives it.
export async function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (hasChannel(args)) await connect();
  let response: Response;
  try {
    response = await fetch(`/api/invoke/${encodeURIComponent(command)}`, {
      method: "POST",
      headers: { "content-type": "application/json", "x-forager-request": "1" },
      body: JSON.stringify(args ?? {}),
      credentials: "same-origin",
    });
  } catch {
    showEnded(NOT_RUNNING);
    throw NOT_RUNNING;
  }
  const answer = await response.json().catch(() => null);
  if (!response.ok) throw typeof answer === "string" ? answer : `Forager could not do ${command}.`;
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
    // Before the stream opens: the server sends the last state first. The
    // server's own `forager://disconnected` — the service is gone while the
    // server still answers — is heard here too; `onerror` covers only the
    // server itself being gone.
    source?.addEventListener(event, (message) =>
      deliver(event, JSON.parse((message as MessageEvent<string>).data)),
    );
  }
  handlers.get(event)!.add(wrapped);
  return () => handlers.get(event)?.delete(wrapped);
}
