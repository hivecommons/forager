// Calls into the Tauri app. `withGlobalTauri` puts the API on window.

declare global {
  interface Window {
    __TAURI__: { core: { invoke<T>(command: string): Promise<T> } };
  }
}

export function invoke<T = void>(command: string): Promise<T> {
  return window.__TAURI__.core.invoke<T>(command);
}
