// What a page says of settings that were saved on another one, which then led
// here. It is said once.

const KEY = "forager-saved";

export function keepSaved(text: string): void {
  sessionStorage.setItem(KEY, text);
}

/// What there is to say, or "".
export function takeSaved(): string {
  const text = sessionStorage.getItem(KEY) ?? "";
  sessionStorage.removeItem(KEY);
  return text;
}
