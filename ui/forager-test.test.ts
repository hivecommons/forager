import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";

// scripts/forager-test, which docs/testing.md gives to testers. It runs here
// with stand-ins for the programs it calls, in an empty home folder.

const file = (path: string) => fileURLToPath(new URL(`../${path}`, import.meta.url));
const SCRIPT = file("scripts/forager-test");
const APP = "io.github.hivecommons.Forager";
const NEW = "e193e9d94064980e80e74b5415f178b954989b46";

const folders: string[] = [];
after(() => folders.forEach((folder) => rmSync(folder, { recursive: true, force: true })));

// A computer with nothing installed. `run` calls the script and gives what it
// printed; `has` says whether a file is there; `put` writes one.
function computer({
  signedIn = true,
  arch = "x86_64",
  osRelease,
}: { signedIn?: boolean; arch?: string; osRelease?: string } = {}) {
  const home = mkdtempSync(join(tmpdir(), "forager-test-"));
  folders.push(home);
  const put = (name: string, text = "") => writeFileSync(join(home, name), text);
  if (osRelease !== undefined) put("os-release", osRelease);
  const program = (name: string, script: string) => {
    put(name, `#!/bin/bash\ncd "${home}"\n${script}\n`);
    chmodSync(join(home, name), 0o755);
  };
  program("uname", `echo ${arch}`);
  program("setsid", `shift; exec "$@"`);
  program(
    "flatpak",
    `echo "$*" >> calls
case "$1" in
  info) [ -f installed ] ;;
  install) touch installed ;;
  ps) [ ! -f running ] || echo ${APP} ;;
  kill) rm running ;;
esac`,
  );
  program(
    "gh",
    `case "$*" in
  "auth status"*) exit ${signedIn ? 0 : 1} ;;
  *actions/artifacts*) echo "51 ${NEW} 2026-12-26T10:56:56Z" ;;
  *commits/main*) echo ${NEW} ;;
  *compare/*) echo "  feat: something new" ;;
  "run download"*) folder="\${@: -1}"
    echo bundle > "$folder/Forager-x86_64.flatpak"
    (cd "$folder" && sha256sum Forager-x86_64.flatpak > Forager-x86_64.flatpak.sha256)
    [ ! -f damaged ] || echo other > "$folder/Forager-x86_64.flatpak" ;;
esac`,
  );
  program(
    "hivectl",
    `case "$*" in
  "hives list -o json") echo '{"hives":[{"name":"bees"},{"name":"wasps"}]}' ;;
  "relay status wasps -o json") echo "{\\"state\\":\\"$(cat relay)\\"}" ;;
  *) exit 1 ;;
esac`,
  );
  put("relay", "stopped");
  return {
    put,
    has: (name: string) => existsSync(join(home, name)),
    calls: () => (existsSync(join(home, "calls")) ? readFileSync(join(home, "calls"), "utf8") : ""),
    run(...args: string[]) {
      const env = {
        PATH: `${home}:${process.env.PATH}`,
        HOME: home,
        ...(osRelease === undefined ? {} : { OS_RELEASE: join(home, "os-release") }),
      };
      const { status, stdout, stderr } = spawnSync(SCRIPT, args, { env, encoding: "utf8" });
      return { status, text: stdout + stderr };
    },
  };
}

test("forager-test: update installs the newest build once and starts it", () => {
  const pc = computer();
  const first = pc.run("update");
  assert.match(first.text, /Installed Forager e193e9d9\./);
  assert.equal(first.status, 0);
  assert.match(pc.calls(), new RegExp(`^run ${APP}$`, "m"));

  const again = pc.run("update");
  assert.match(again.text, /Already on the newest bundle: e193e9d9/);
  assert.equal(pc.calls().match(/^install /gm)?.length, 1);
  assert.match(pc.run("status").text, /^Installed: +e193e9d9 /m);
  assert.match(pc.run("info").text, new RegExp(`^Forager: commit ${NEW} `, "m"));
});

test("forager-test: a damaged download is not installed", () => {
  const pc = computer();
  pc.put("damaged");
  const { status, text } = pc.run("update");
  assert.equal(status, 1);
  assert.match(text, /Forager-x86_64\.flatpak: FAILED/);
  assert.equal(pc.has("installed"), false);
});

test("forager-test: Forager is not stopped while a relay runs", () => {
  const pc = computer();
  pc.put("running");
  pc.put("relay", "working");
  const refused = pc.run("stop");
  assert.equal(refused.status, 1);
  assert.match(refused.text, /a relay is still running.*\nwasps working\nChoose Quit Forager/);
  assert.equal(pc.has("running"), true);

  pc.put("relay", "stopped");
  assert.equal(pc.run("stop").status, 0);
  assert.equal(pc.has("running"), false);

  pc.put("running");
  pc.put("relay", "working");
  assert.equal(pc.run("stop", "--force").status, 0);
  assert.equal(pc.has("running"), false);
});

test("forager-test: it says what is missing", () => {
  assert.match(computer({ signedIn: false }).run("update").text, /Run: gh auth login/);
  assert.match(computer({ arch: "aarch64" }).run("update").text, /x86_64 computers only/);
});

test("forager-test: info names the OS when os-release has no VERSION", () => {
  const pc = computer({ osRelease: 'NAME="Stub Linux"\nBUILD_ID=7\n' });
  const { status, text } = pc.run("info");
  assert.equal(status, 0);
  assert.match(text, /^OS: Stub Linux,/m);
});

test("forager-test: info prefers PRETTY_NAME over NAME and VERSION", () => {
  const pc = computer({
    osRelease: 'NAME="Stub Linux"\nVERSION="9"\nPRETTY_NAME="Stub Linux 9 rolling"\n',
  });
  assert.match(pc.run("info").text, /^OS: Stub Linux 9 rolling,/m);
});

test("forager-test: the guide for testers has every command and gets the script from main", () => {
  const guide = readFileSync(file("docs/testing.md"), "utf8");
  const help = computer().run().text;
  const commands = [...help.matchAll(/^ +(forager-test [a-z]+)/gm)].map((match) => match[1]);
  assert.equal(commands.length, 6);
  for (const command of commands) assert.ok(guide.includes(`| \`${command}\` |`), command);
  assert.ok(
    guide.includes(
      "https://raw.githubusercontent.com/hivecommons/forager/main/scripts/forager-test ",
    ),
  );
});

test("the testers' guide sends reports to the Feedback page first", () => {
  const guide = readFileSync(file("docs/testing.md"), "utf8");
  const report = guide.slice(guide.indexOf("## Report what you find"));
  const page = report.indexOf("**Feedback** page");
  assert.ok(page > 0, "docs/testing.md does not name the Feedback page");
  assert.ok(page < report.indexOf("issues/new/choose"), "the Feedback page comes after GitHub");
});
