// Calls into the Tauri app. `withGlobalTauri` puts the API on window. In a
// browser tab, served by `forager-web`, there is none: `browser.ts` makes
// the same calls to the server instead.

import * as browser from "./browser.ts";
import { serviceError } from "./service-error.ts";

declare global {
  interface Window {
    __TAURI__?: {
      core: {
        invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
        Channel: new <T>(onmessage: (message: T) => void) => object;
      };
      event: {
        listen<T>(event: string, handler: (event: { payload: T }) => void): Promise<() => void>;
      };
    };
  }
}

/// The app's calls: the window's, or the browser version's.
function app(): NonNullable<Window["__TAURI__"]> {
  return (
    window.__TAURI__ ?? {
      core: { invoke: browser.invoke, Channel: browser.Channel },
      event: { listen: browser.listen },
    }
  );
}

/// Whether this page runs in a browser tab served by Forager's program for
/// the browser, not in Forager's own window: there is a tab, and no window
/// or status icon, and closing it stops nothing.
export function inBrowser(): boolean {
  return !window.__TAURI__;
}

/// Run the app's command `command`. The error of a command that failed keeps
/// the service's code beside its words: it says only the words, as before, so
/// no page shows a code, and a page that decides on a refusal matches the
/// code, which stays the same when the words change.
export function invoke<T = void>(command: string, args?: Record<string, unknown>): Promise<T> {
  return app()
    .core.invoke<T>(command, args)
    .catch((error: unknown) => {
      throw typeof error === "string" ? serviceError(error) : error;
    });
}

export function channel<T>(onmessage: (message: T) => void): object {
  return new (app().core.Channel)(onmessage);
}

/// Call `handler` with each payload of the app event `event`.
export function listen<T>(event: string, handler: (payload: T) => void): Promise<() => void> {
  return app().event.listen<T>(event, ({ payload }) => handler(payload));
}
