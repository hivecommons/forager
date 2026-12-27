import assert from "node:assert/strict";
import { test } from "node:test";

import { consoleCommand, controlCommand, logsCommand, watchCommand } from "./session-command.ts";

test("the commands name the container hivectl gives the relay, and its runtime", () => {
  assert.equal(
    controlCommand("Bees", "podman"),
    "podman exec -it hive-contributor-bees tmux attach -t contributor",
  );
  assert.equal(
    controlCommand("bees.2", "docker"),
    "docker exec -it hive-contributor-bees.2 tmux attach -t contributor",
  );
  assert.match(watchCommand("Bees", "docker"), /^docker exec -it hive-contributor-bees sh -c '/);
  assert.equal(consoleCommand("Bees"), "podman attach hive-contributor-bees");
  assert.equal(logsCommand("Bees"), "hivectl relay logs Bees");
});

test("the command to watch takes no keys and leaves the AI's screen its size", () => {
  const command = watchCommand("bees", "podman");
  const steps = /^podman exec -it hive-contributor-bees sh -c '([^']*)'$/.exec(command)?.[1];
  assert.deepEqual(steps?.split("; "), [
    "tmux set -w -t contributor window-size manual",
    "tmux attach -r -t contributor",
    "tmux list-clients -t contributor | grep -q . || tmux set -wu -t contributor window-size",
  ]);
});
