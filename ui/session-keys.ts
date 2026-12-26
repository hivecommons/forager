// Nothing here works yet.
export interface Key {
  key: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
  altGraph: boolean;
}
export const keyText = (_key: Key): string | null => null;
export const pasteText = (text: string): string => text;
