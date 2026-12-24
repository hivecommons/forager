// The one-time Google sign-in of agy. Kept free of the DOM for tests.

/// The command that opens the running relay of `hive` in a terminal, where agy
/// asks for the Google sign-in. `isolation` is the runtime the relay reports.
export function signInCommand(hive: string, isolation: string): string {
  const runtime = isolation === "docker" ? "docker" : "podman";
  return `${runtime} exec -it hive-contributor-${hive.toLowerCase()} tmux attach -t contributor`;
}
