// First-run screen logic

import {
  defaultToolLock,
  missingAccess,
  showTool,
  showToolNote,
  toolInfo,
  toolOf,
  withDefaults,
} from "./ai-tool.js";
import type { ToolState } from "./ai-tool.js";
import type { JoinedHive } from "./hive-choice.js";
import { CHECK_ORDER, claudeFor, claudeForOthers, failingChecks, fixHint } from "./setup-checks.js";
import type { CheckName, SetupChecks } from "./setup-checks.js";
import { claudeStep, continueNote, LINKS, linkText, setupSteps } from "./setup-steps.js";
import type { Help, SetupHelp, Step } from "./setup-steps.js";
import { linkedHive } from "./linked-hive.js";
import { errorText } from "./service-error.ts";
import { channel, invoke, listen } from "./commands.js";
import type { Channel } from "./browser.js";

interface SetupView extends Pick<SetupChecks, CheckName> {
  github_browser_signin: boolean;
  claude_browser_signin: boolean;
  hivectl_download: boolean;
  help?: SetupHelp;
}

type SignInEvent =
  | { event: "github_started"; attempt_id: number }
  | { event: "github_saving" }
  | { event: "device_code"; code: string }
  | { event: "device_opened"; opened: boolean }
  | { event: "need_code"; prompt_id: number; url: string };

let signingIn = false;
// The part of the service's state that says which AI tool is lent, null until
// the service has answered, and the last answer of the checks.
let toolState: ServiceSnapshot | null = null;
let lastChecks: SetupView | null = null;
// What hivectl says about each hive, asked for while Claude Code is signed out.
let hives: JoinedHive[] | null = null;
// What the rows were last drawn from. The service's state arrives often: rows
// that would stay the same are left alone, with the focus and the selection
// in them.
let drawn = "";

function getCheckElement(name: CheckName): HTMLElement {
  const el = document.querySelector<HTMLElement>(`[data-check="${name}"]`);
  if (!el) throw new Error(`Check element not found: ${name}`);
  return el;
}

// `text` with the button it names in bold.
function sentence(text: string): (string | Node)[] {
  const button = "Recheck setup";
  return text.split(button).flatMap((part, i) => {
    if (i === 0) return [part];
    const name = document.createElement("strong");
    name.textContent = button;
    return [name, part];
  });
}

function paragraph(...content: (string | Node)[]): HTMLElement {
  const line = document.createElement("p");
  line.className = "check-fix";
  line.append(...content);
  return line;
}

// Copy a command or a code, or select it where the clipboard cannot be written.
async function copy(source: HTMLElement): Promise<void> {
  try {
    await navigator.clipboard.writeText(source.textContent ?? "");
    signInStatus.textContent = "Copied.";
  } catch {
    window.getSelection()?.selectAllChildren(source);
    signInStatus.textContent = "The text is selected: press Ctrl+C to copy it.";
  }
}

function commandLine(command: string): HTMLElement {
  const line = document.createElement("div");
  line.className = "check-command";
  const code = document.createElement("code");
  code.textContent = command;
  const button = document.createElement("button");
  button.className = "btn";
  button.type = "button";
  const what = document.createElement("span");
  what.className = "visually-hidden";
  what.textContent = " the command";
  button.append("Copy", what);
  button.addEventListener("click", () => void copy(code));
  line.append(code, button);
  return line;
}

// What to do for a step: the sentence, the command, and where to read more.
function showHelp(box: HTMLElement, fix: string, help: Help | null): void {
  const link = document.createElement("a");
  if (help?.link) {
    link.href = LINKS[help.link].address;
    link.textContent = linkText(help);
  }
  const more = help?.link ? [link] : [];
  const todo = paragraph(...sentence(fix));
  todo.classList.add("check-todo");
  box.replaceChildren(todo);
  if (!help?.command && !help?.note) {
    todo.append(" ", ...more);
    return;
  }
  if (help.command) box.append(commandLine(help.command));
  if (help.note || help.link) box.append(paragraph(help.note ?? "", " ", ...more));
}

function showStep(name: CheckName, step: Step, checks: SetupView): void {
  const el = getCheckElement(name);
  // app.css draws the mark and the colours of the row from this attribute.
  el.dataset.state = step.state;
  el.querySelector(".check-status")!.textContent = step.status;
  const open = step.state === "failing";
  const box = el.querySelector<HTMLElement>(".check-help")!;
  // The row for a hive or a relay says enough with its button.
  const told =
    name === "claude_signin" && toolOf(toolState) !== "claude" && checks.claude_browser_signin;
  box.hidden = !open || told;
  if (open && !told) showHelp(box, fixHint(checks[name]) ?? "", checks.help?.[name] ?? null);
  else box.replaceChildren();

  const action = el.querySelector<HTMLButtonElement>(".check-action");
  if (!action) return;
  const canAct = {
    container_runtime: false,
    hivectl: checks.hivectl_download,
    github_signin: checks.github_browser_signin,
    claude_signin: checks.claude_browser_signin,
  }[name];
  const renew = name === "github_signin" && step.state === "ready";
  action.hidden = !canAct || !(open || renew);
  if (name === "github_signin") {
    action.textContent = renew ? "Renew GitHub sign-in" : "Sign in to GitHub";
  }
  // The way to do a step is large and filled; Renew is small.
  action.classList.toggle("btn-large", open);
  action.classList.toggle("btn-primary", open);
}

// The rows, Continue and the line beside it, for the tool that is chosen.
function showSteps(checks: SetupView): void {
  const tool = toolOf(toolState);
  const own = toolState?.hive_tool ?? tool;
  const missing = [own, tool].find((name) => missingAccess({ ...toolState, tool: name }) !== null);
  // Continue does not wait for Claude Code's sign-in when the chosen hive does not need it.
  const others = claudeForOthers(toolState, hives);
  const lent = others === null ? tool : own;
  const needed = claudeFor(toolState, hives)?.name ?? others;
  const from = JSON.stringify([checks, tool, own, missing, needed]);
  if (from === drawn) return;
  drawn = from;
  for (const [name, step] of Object.entries(setupSteps(checks, tool))) {
    showStep(name as CheckName, step, checks);
  }
  const claude = needed === null ? null : claudeStep(checks, lent);
  if (claude) showStep("claude_signin", claude, checks);
  continueButton.disabled = failingChecks(checks, lent).length > 0;
  continueButton.textContent = "Continue";
  const { short, access } = toolInfo(missing ?? tool);
  const whose = missing === tool ? "" : ` for ${toolState?.hive?.hive_name}`;
  note(
    missing && !continueButton.disabled
      ? `One step left${whose}: ${short} ${access?.address ? "address" : "API key"}. You can enter it in Preferences.`
      : claude?.state === "failing"
        ? `One step left for ${needed}: Claude Code sign-in.`
        : continueNote(checks, checks.help ?? {}, tool),
  );
}

function note(text: string, failed = false): void {
  const hint = document.getElementById("continue-hint")!;
  hint.textContent = text;
  hint.classList.toggle("text-danger", failed);
}

// Whether no control that can be used has the focus: the one that had it is
// gone or off. WebKit keeps such a control as the active element.
function focusIsLost(): boolean {
  const active = document.activeElement;
  return (
    active === null ||
    active === document.body ||
    active.matches(":disabled") ||
    active.getClientRects().length === 0
  );
}

// Put the focus where the contributor goes on, when the button that had it is
// gone or was off for a while: the open step, or else Continue.
function goOn(): void {
  if (!focusIsLost()) return;
  const next = [
    ...document.querySelectorAll<HTMLButtonElement>('.check[data-state="failing"] button'),
    continueButton,
    document.querySelector<HTMLButtonElement>("#btn-recheck")!,
  ].find((button) => !button.disabled && button.getClientRects().length > 0);
  next?.focus();
}

// The AI tool list, and the sign-in row of the tool in it. The list waits for
// a running sign-in, as the other controls of the checks do.
function renderTool(): void {
  const lock = defaultToolLock(toolState);
  showTool(
    document.querySelector<HTMLSelectElement>("#tool")!,
    toolState,
    signingIn || lock !== null,
  );
  const why = document.querySelector<HTMLElement>("#tool-lock")!;
  why.hidden = lock === null;
  why.textContent = lock;
  const tool = toolInfo(toolOf(toolState));
  const claude = tool.name === "claude";
  const needed = claudeFor(toolState, hives);
  document.querySelector<HTMLElement>("#check-claude-code")!.hidden = !claude && needed === null;
  document.querySelector("#claude-title")!.textContent =
    `${needed === null ? 4 : 5}. Claude Code sign-in`;
  document.querySelector("#claude-desc")!.textContent =
    needed === null ? CLAUDE_NEEDS : `The ${needed.kind} ${needed.name} uses Claude Code.`;
  document.querySelector<HTMLElement>("#check-tool")!.hidden = claude;
  const what = !tool.access ? "sign-in" : tool.access.address ? "address and key" : "API key";
  document.querySelector("#check-tool-title")!.textContent = `4. ${tool.short} ${what}`;
  const other = tool.withGitHub ? "Same as step 3" : "After Start";
  const where = tool.signIn === null ? other : "In a terminal";
  const given = missingAccess(toolState) === null ? "Saved" : "In Preferences";
  document.querySelector("#check-tool-status")!.textContent = tool.access ? given : where;
  showToolNote(document.querySelector<HTMLElement>("#tool-sign-in")!, toolState);
  if (lastChecks !== null && !signingIn) showSteps(lastChecks);
}

async function saveTool(tool: string): Promise<void> {
  const status = document.querySelector<HTMLElement>("#tool-status")!;
  status.textContent = "";
  try {
    toolState = withDefaults(await invoke<ServiceSnapshot>("set_tool", { tool }));
  } catch (err) {
    status.textContent = `Could not change the AI tool: ${err}`;
  }
  renderTool();
}

async function runChecks(): Promise<void> {
  lastChecks = null;
  drawn = "";
  continueButton.disabled = true;
  note("Checking your setup…");
  for (const name of CHECK_ORDER) {
    const el = getCheckElement(name);
    const status = el.querySelector(".check-status") as HTMLElement;
    el.dataset.state = "checking";
    status.textContent = "Checking…";
  }

  try {
    lastChecks = await invoke<SetupView>("run_setup_checks_cmd");
    showSteps(lastChecks);
    if (lastChecks.hivectl === "Ok" && lastChecks.claude_signin !== "Ok") {
      hives = await invoke<JoinedHive[]>("joined_hives").catch(() => hives);
      renderTool();
    }
  } catch (err) {
    console.error("Failed to run setup checks:", err);
    // Nothing is being checked any more, and nothing is known.
    for (const el of CHECK_ORDER.map(getCheckElement)) {
      delete el.dataset.state;
      el.querySelector(".check-status")!.textContent = "";
    }
    note(`Could not complete setup checks: ${err}`, true);
  }
}

// What the row of Claude Code's sign-in says while it is the chosen tool.
const CLAUDE_NEEDS = document.querySelector("#claude-desc")!.textContent!;
const continueButton = document.querySelector<HTMLButtonElement>("#btn-continue")!;
const signInStatus = document.querySelector<HTMLElement>("#signin-progress")!;
const githubDevice = document.querySelector<HTMLElement>("#github-device")!;
const githubInstructions = document.querySelector<HTMLElement>("#github-device-instructions")!;
const deviceCode = document.querySelector<HTMLElement>("#github-device-code")!;
const copyCodeButton = document.querySelector<HTMLButtonElement>("#btn-copy-code")!;
const claudeDialog = document.querySelector<HTMLDialogElement>("#claude-code-dialog")!;
const claudeInput = document.querySelector<HTMLInputElement>("#claude-code-input")!;
const claudePageLink = document.querySelector<HTMLAnchorElement>("#link-claude-page")!;
const cancelGitHubButton = document.querySelector<HTMLButtonElement>("#btn-cancel-github")!;
const linkGitHubDevice = document.querySelector<HTMLAnchorElement>("#link-github-device")!;
let githubAttemptId: number | undefined;
let claudePromptId: number | undefined;

// The GitHub sign-in's code, and whether a browser was opened for it. The
// code is shown the moment the server has it; whether a browser opened is
// the opener's answer, which follows as its own event, so the instructions
// say only what is known when they are drawn.
let githubCode = "";
let githubOpened: boolean | undefined;

// The part of the GitHub row that shows during a sign-in. Without a code there
// is only Cancel in it. `githubOpened` says whether Forager opened a browser
// itself, once the opener has answered; when it could not, the code and the
// link to GitHub's page are all there is to go on, and the sign-in goes on
// all the same.
function showGitHubSignIn(shown: boolean): void {
  githubDevice.hidden = !shown;
  githubInstructions.textContent = githubCode
    ? githubOpened === undefined
      ? "Type this code on the GitHub page and approve the request:"
      : githubOpened
        ? "Your browser has opened a GitHub page. Type this code there and approve the request:"
        : "Forager could not open your browser. Open the GitHub page and type this code there:"
    : "";
  deviceCode.textContent = githubCode;
  for (const el of [deviceCode, copyCodeButton, linkGitHubDevice]) {
    el.toggleAttribute("hidden", githubCode === "");
  }
  linkGitHubDevice.textContent = githubOpened ? "Open the page again" : "Open the page";
  // What the contributor does now takes the place of the sentence, and the code
  // that of the button.
  if (shown) getCheckElement("github_signin").querySelector(".check-todo")?.remove();
  if (githubCode) {
    document.querySelector<HTMLElement>("#btn-github-signin")!.hidden = true;
    if (focusIsLost()) copyCodeButton.focus();
  }
}

copyCodeButton.addEventListener("click", () => void copy(deviceCode));

cancelGitHubButton.addEventListener("click", async () => {
  const attemptId = githubAttemptId;
  if (attemptId === undefined) return;
  cancelGitHubButton.disabled = true;
  try {
    await invoke("cancel_github_sign_in", { attemptId });
  } catch {
    if (githubAttemptId === attemptId) {
      cancelGitHubButton.disabled = false;
      signInStatus.textContent = "Could not cancel GitHub sign-in. Try again.";
    }
  }
});

function submitClaudeCode(code: string | null): void {
  const promptId = claudePromptId;
  claudePromptId = undefined;
  claudeInput.value = "";
  if (promptId !== undefined) {
    void invoke("submit_claude_code", { promptId, code }).catch((error: unknown) => {
      signInStatus.textContent = errorText(error) ?? "Could not submit the code.";
    });
  }
}

claudeDialog.addEventListener("close", () => submitClaudeCode(null));
claudeDialog.querySelector("form")!.addEventListener("submit", (event) => {
  event.preventDefault();
  submitClaudeCode(claudeInput.value.trim());
  claudeDialog.close();
});
document.querySelector("#btn-cancel-claude")?.addEventListener("click", () => claudeDialog.close());

async function handleSignIn(provider: "github" | "claude"): Promise<void> {
  if (signingIn) return;
  signingIn = true;
  const continueWasDisabled = continueButton.disabled;
  continueButton.disabled = true;
  const buttons = document.querySelectorAll<HTMLButtonElement>(".check-action, #btn-recheck");
  for (const button of buttons) button.disabled = true;
  renderTool();
  signInStatus.textContent = "Starting sign-in…";
  // The sign-in's channel, closed when the sign-in ends: an opener's answer
  // can arrive after that — an opener that keeps the browser running itself
  // is waited for in the background — and what the page no longer waits for
  // must not change it.
  let progress: Channel<SignInEvent> | undefined;

  try {
    progress = channel<SignInEvent>((message) => {
      if (message.event === "github_started") {
        githubAttemptId = message.attempt_id;
        githubCode = "";
        githubOpened = undefined;
        showGitHubSignIn(true);
      } else if (message.event === "github_saving") {
        githubAttemptId = undefined;
        githubCode = "";
        showGitHubSignIn(false);
        signInStatus.textContent = "Saving GitHub sign-in…";
      } else if (message.event === "device_code") {
        githubCode = message.code;
        githubOpened = undefined;
        showGitHubSignIn(true);
        signInStatus.textContent = "";
        if (lastChecks !== null && lastChecks.github_signin !== "Ok") {
          const doing = "waiting for you to approve in the browser";
          note(continueNote(lastChecks, {}, toolOf(toolState), doing));
        }
      } else if (message.event === "device_opened") {
        // Only while the code it was asked for is shown: once the sign-in is
        // saved or taken back, its opener's answer has nothing left to say.
        if (githubCode !== "") {
          githubOpened = message.opened;
          showGitHubSignIn(true);
        }
      } else {
        claudePromptId = message.prompt_id;
        claudePageLink.href = message.url;
        claudeDialog.showModal();
      }
    });
    if (provider === "github") {
      const completed = await invoke<boolean>("sign_in_github", { progress });
      if (!completed) {
        continueButton.disabled = continueWasDisabled;
        signInStatus.textContent = "GitHub sign-in cancelled.";
        return;
      }
    } else {
      await invoke("sign_in_claude_code", { progress });
    }
    signInStatus.textContent = "";
    await runChecks();
  } catch (error) {
    continueButton.disabled = continueWasDisabled;
    signInStatus.textContent = errorText(error) ?? "Sign-in failed. Try again.";
    if (provider === "claude") {
      // It can have worked all the same, when only its answer did not come.
      claudePromptId = undefined;
      claudeDialog.close();
      await runChecks();
      if (lastChecks?.claude_signin === "Ok") signInStatus.textContent = "";
    }
  } finally {
    progress?.close();
    githubAttemptId = undefined;
    githubCode = "";
    githubOpened = undefined;
    showGitHubSignIn(false);
    cancelGitHubButton.disabled = false;
    claudePromptId = undefined;
    claudeInput.value = "";
    claudeDialog.close();
    for (const button of buttons) button.disabled = false;
    signingIn = false;
    // The rows as they are without a sign-in, for the tool that is chosen now.
    drawn = "";
    renderTool();
    goOn();
  }
}

async function handleInstallHivectl(): Promise<void> {
  if (signingIn) return;
  // Nothing else on the page starts while the download runs, as in a sign-in.
  signingIn = true;
  const buttons = document.querySelectorAll<HTMLButtonElement>(".check-action, #btn-recheck");
  for (const button of buttons) button.disabled = true;
  renderTool();
  signInStatus.textContent = "Downloading and verifying hivectl…";
  try {
    await invoke("install_hivectl");
    signInStatus.textContent = "";
    await runChecks();
  } catch (error) {
    signInStatus.textContent = errorText(error) ?? "Could not install hivectl. Try again.";
  } finally {
    for (const button of buttons) button.disabled = false;
    signingIn = false;
    renderTool();
    goOn();
  }
}

async function handlePermissions(): Promise<void> {
  try {
    await invoke("open_permissions");
  } catch (err) {
    console.error("Failed to open permissions:", err);
  }
}

async function handleContinue(): Promise<void> {
  const btn = document.getElementById("btn-continue") as HTMLButtonElement;
  btn.disabled = true;
  btn.textContent = "Loading…";

  // A link that named a hive is passed on, so that the hive is still named
  // on the page that comes after the statement.
  const hive = linkedHive(window.location.search);
  try {
    await invoke("proceed_to_consent", hive === null ? undefined : { hive });
  } catch (err) {
    console.error("Failed to proceed:", err);
    btn.disabled = false;
    btn.textContent = "Continue";
  }
}

// The part of the service's state this screen reads to place its link.
interface ServiceSnapshot extends ToolState {
  mode: string;
  reason: Record<string, unknown> | null;
  // The added relays that ended by themselves: the Status page says why.
  ended?: unknown[];
}

// A window opened again while a relay runs: the way to what Forager is
// doing, and to Pause, does not wait for the checks or for Continue. The
// same link leads to the resume prompt when a restart paused lending, so a
// rebooted setup is not walked through first-run as if it were new.
async function showSimpleViewLink(): Promise<void> {
  const link = document.getElementById("simple-view-link") as HTMLElement;
  const leadsToSimpleView = (state: ServiceSnapshot): boolean =>
    state.relay !== null ||
    Boolean(state.relays?.length || state.ended?.length) ||
    (state.mode === "NeedsAttention" &&
      state.reason !== null &&
      "LendingPausedAfterRestart" in state.reason);
  // A relay that starts, or a service that comes back without one, while
  // the checklist is open. A state the service sent is newer than the
  // answer below, so the answer does not replace it. The restore of a
  // restarted service may still be reading the joined hives; the state it
  // then sends updates the link.
  let heard = false;
  void listen<ServiceSnapshot>("forager://state", (state) => {
    heard = true;
    link.hidden = !leadsToSimpleView(state);
    toolState = withDefaults(state);
    renderTool();
  });
  try {
    const state = await invoke<ServiceSnapshot>("get_state");
    if (heard) return;
    link.hidden = !leadsToSimpleView(state);
    toolState = withDefaults(state);
    renderTool();
  } catch {
    // The service did not answer: the link stays hidden until a state arrives.
  }
}

document.addEventListener("DOMContentLoaded", () => {
  document.getElementById("btn-install-hivectl")?.addEventListener("click", handleInstallHivectl);
  document
    .getElementById("btn-github-signin")
    ?.addEventListener("click", () => handleSignIn("github"));
  document
    .getElementById("btn-claude-signin")
    ?.addEventListener("click", () => handleSignIn("claude"));
  document.getElementById("btn-recheck")?.addEventListener("click", async (event) => {
    const button = event.currentTarget as HTMLButtonElement;
    button.disabled = true;
    try {
      await runChecks();
    } finally {
      button.disabled = signingIn;
      if (!signingIn && focusIsLost()) button.focus();
    }
  });
  const tool = document.querySelector<HTMLSelectElement>("#tool")!;
  tool.addEventListener("change", () => void saveTool(tool.value));
  renderTool();
  document.getElementById("btn-permissions")?.addEventListener("click", handlePermissions);
  document.getElementById("btn-continue")?.addEventListener("click", handleContinue);

  void showSimpleViewLink();
  runChecks();
});
