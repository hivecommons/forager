// Calls into the Tauri app. `withGlobalTauri` puts the API on window.

declare global {
  interface Window {
    __TAURI__: {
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

// The service's code for a command it refused, in brackets at the end of the
// error the window process gives the page: capitals ("JOIN_FAILED") or
// lower-case words joined by "_" ("command_failed"). Any other words in
// brackets, such as "(os error 2)", are the error's own.
const CODE = / \((?:[A-Z][A-Z_]*|[a-z]+(?:_[a-z]+)+)\)$/;

/// Run the app's command `command`. The error of a command that failed is
/// passed on without the service's code, so no page shows one.
export function invoke<T = void>(command: string, args?: Record<string, unknown>): Promise<T> {
  return window.__TAURI__.core.invoke<T>(command, args).catch((error: unknown) => {
    throw typeof error === "string" ? error.replace(CODE, "") : error;
  });
}

export function channel<T>(onmessage: (message: T) => void): object {
  return new window.__TAURI__.core.Channel(onmessage);
}

/// Call `handler` with each payload of the app event `event`.
export function listen<T>(event: string, handler: (payload: T) => void): Promise<() => void> {
  return window.__TAURI__.event.listen<T>(event, ({ payload }) => handler(payload));
}
