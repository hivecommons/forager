import * as browser from "./browser.ts";
import { refusal } from "./service-error.ts";

/// Run the app's command `command`. The error of a command that failed is
/// passed on as its words, so no page shows a code, and the words carry the
/// service's code for a page that has to tell two refusals apart.
export function invoke<T = void>(command: string, args?: Record<string, unknown>): Promise<T> {
  return browser.invoke<T>(command, args).catch((error: unknown) => {
    throw typeof error === "string" ? refusal(error) : error;
  });
}

export function channel<T>(onmessage: (message: T) => void): browser.Channel<T> {
  return new browser.Channel<T>(onmessage);
}

/// Call `handler` with each payload of the app event `event`.
export function listen<T>(event: string, handler: (payload: T) => void): Promise<() => void> {
  return browser.listen<T>(event, ({ payload }) => handler(payload));
}
