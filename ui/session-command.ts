// The commands that open a relay's session in a terminal on this computer.
// The container is named the way hivectl names it. `isolation` is the runtime
// the relay reports. Kept free of the DOM for tests.

/// The container of the relay `relay`.
const container = (relay: string): string => `hive-contributor-${relay.toLowerCase()}`;

const inContainer = (relay: string, isolation: string): string =>
  `${isolation === "docker" ? "docker" : "podman"} exec -it ${container(relay)}`;

/// The command to take control: what is typed goes to the AI.
export function controlCommand(relay: string, isolation: string): string {
  return `${inContainer(relay, isolation)} tmux attach -t contributor`;
}

/// The command to watch: keys do nothing. A terminal that attaches makes the
/// AI's screen its own size, also with -r, and the relay reads that screen. So
/// the size is held while somebody watches, and let go after the last one.
export function watchCommand(relay: string, isolation: string): string {
  const steps = [
    "tmux set -w -t contributor window-size manual",
    "tmux attach -r -t contributor",
    "tmux list-clients -t contributor | grep -q . || tmux set -wu -t contributor window-size",
  ];
  return `${inContainer(relay, isolation)} sh -c '${steps.join("; ")}'`;
}

/// The command that shows what a relay does whose AI tool works without a screen.
export function logsCommand(relay: string): string {
  return `hivectl relay logs ${relay}`;
}

/// The command for a relay in a krun microVM, which has no other way in than
/// its console.
export function consoleCommand(relay: string): string {
  return `podman attach ${container(relay)}`;
}
