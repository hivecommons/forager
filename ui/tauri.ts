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

export function invoke<T = void>(command: string, args?: Record<string, unknown>): Promise<T> {
  return window.__TAURI__.core.invoke<T>(command, args);
}

export function channel<T>(onmessage: (message: T) => void): object {
  return new window.__TAURI__.core.Channel(onmessage);
}

/// Call `handler` with each payload of the app event `event`.
export function listen<T>(event: string, handler: (payload: T) => void): Promise<() => void> {
  return window.__TAURI__.event.listen<T>(event, ({ payload }) => handler(payload));
}
