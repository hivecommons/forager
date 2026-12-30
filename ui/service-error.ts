// The error of a command the service refused, as the page receives it.
//
// The service answers a command it refuses with `Event::Error { code, text }`
// (crates/forager-core/src/protocol.rs): "a stable `code` plus human-readable
// `text`", says the table of events in docs/architecture.md. The code is the
// part a page may match on when it has to tell two refusals apart; the words
// are presentation and may change in any release.

// The service's code for a command it refused, in brackets at the end of the
// error the window process gives the page. The grammar is not this file's
// own: it is the one crates/forager-core/src/service/client.rs owns as
// `refusal_code` and docs/architecture.md documents — capitals
// ("JOIN_FAILED"), or lower-case words joined by "_" ("command_failed"), at
// least two of them. Any other words in brackets, such as "(os error 2)",
// are the error's own. The tests beside this one keep the two parsers in
// agreement.
const CODE = / \((?:[A-Z][A-Z_]*|[a-z]+(?:_[a-z]+)+)\)$/;

/// The error of a command the service refused, with the service's stable
/// `code` kept beside its words. `String` of it is the words alone, without
/// the code, so a page that shows it shows no code.
export class ServiceError extends Error {
  readonly code: string | null;

  constructor(text: string, code: string | null) {
    super(text);
    this.code = code;
  }

  /// The words alone, as before the code was kept beside them.
  toString(): string {
    return this.message;
  }
}

/// The error of a command that failed, as the page receives it: the words the
/// window process hands over, with the service's code taken out of them and
/// kept beside them.
export function refusal(error: string): ServiceError {
  const end = error.match(CODE);
  return new ServiceError(
    end === null ? error : error.slice(0, error.length - end[0].length),
    end === null ? null : end[0].slice(2, -1),
  );
}

/// The service's stable code for the error a command failed with, or null
/// when it carries none.
export function errorCode(error: unknown): string | null {
  return error instanceof ServiceError ? error.code : null;
}

/// The words of `error` when they are for the page — a refusal's words, or
/// the window's own — or null for anything else.
export function errorText(error: unknown): string | null {
  if (error instanceof ServiceError) return error.toString();
  return typeof error === "string" ? error : null;
}
