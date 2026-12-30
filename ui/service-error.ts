// The service's refusal of a command, as a page sees it. The service answers
// a command it refuses with `Event::Error { code, text }`: the code is the
// stable part, the text is presentation and may change in any release
// (docs/architecture.md, "Reason codes and their stability guarantee").
// `ui/tauri.ts` turns every command's error into one of these, so a page can
// decide on the code while showing the words.

/// The service's code for a command it refused, in brackets at the end of the
/// error the window process gives the page: capitals ("JOIN_FAILED") or
/// lower-case words joined by "_" ("command_failed"). Any other words in
/// brackets, such as "(os error 2)", are the error's own.
const CODE = / \(([A-Z][A-Z_]*|[a-z]+(?:_[a-z]+)+)\)$/;

/// A command the service refused: its words, and its code beside them. Says
/// only the words, as the error it takes the place of did, so a page that
/// shows the error is unaffected by the code it now also carries.
export class ServiceError extends Error {
  /// The service's code for the refusal, or null when the error's words
  /// carry none.
  readonly code: string | null;

  constructor(text: string, code: string | null = null) {
    super(text);
    this.name = "ServiceError";
    this.code = code;
  }

  /// The error's words, without the code, as the page shows them.
  override toString(): string {
    return this.message;
  }
}

/// The error the window process hands the page for a refused command, with
/// the service's code taken out of its words and kept beside them.
export function serviceError(text: string): ServiceError {
  const code = CODE.exec(text);
  return new ServiceError(code === null ? text : text.replace(CODE, ""), code?.[1] ?? null);
}

/// The service's code for the error a command failed with, or null when the
/// error's words carry none.
export function errorCode(error: unknown): string | null {
  return error instanceof ServiceError ? error.code : null;
}

/// The error's words for a page that shows them, or null when it has none: a
/// ServiceError says them without its code, as the string it takes the place
/// of did, and so does a plain string. Anything else is not the service
/// talking, and the page says its own fallback.
export function errorText(error: unknown): string | null {
  if (typeof error === "string") return error;
  return error instanceof ServiceError ? error.toString() : null;
}
