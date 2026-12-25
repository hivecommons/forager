// First-run screen logic

import { showTool, toolLock, toolOf } from "./ai-tool.js";
import type { ToolState } from "./ai-tool.js";
import { CHECK_LABELS, CHECK_ORDER, failingChecks, fixHint } from "./setup-checks.js";
import type { CheckName, CheckResult, SetupChecks } from "./setup-checks.js";
import { channel, invoke, listen } from "./tauri.js";

interface SetupView extends Pick<SetupChecks, CheckName> {
  github_browser_signin: boolean;
  claude_browser_signin: boolean;
  hivectl_download: boolean;
}

type SignInEvent =
  | { event: "github_started"; attempt_id: number }
  | { event: "github_saving" }
  | { event: "device_code"; code: string }
  | { event: "need_code"; prompt_id: number };

let signingIn = false;
// The part of the service's state that says which AI tool is lent, null until
// the service has answered, and the last answer of the checks.
let toolState: ServiceSnapshot | null = null;
let lastChecks: SetupView | null = null;

function getCheckElement(name: CheckName): HTMLElement {
  const el = document.querySelector<HTMLElement>(`[data-check="${name}"]`);
  if (!el) throw new Error(`Check element not found: ${name}`);
  return el;
}

function updateCheckDisplay(name: CheckName, result: CheckResult, canAct: boolean): void {
  const el = getCheckElement(name);
  const fix = el.querySelector(".check-fix") as HTMLElement;
  const action = el.querySelector(".check-action") as HTMLButtonElement | null;
  const status = el.querySelector(".check-status") as HTMLElement;

  const hint = fixHint(result);
  // app.css draws the mark and the colours of the row from this attribute.
  el.dataset.state = hint === undefined ? "ready" : "failing";
  fix.hidden = true;
  status.textContent = "";

  if (action) {
    action.hidden = !canAct || (name !== "github_signin" && hint === undefined);
    if (name === "github_signin") {
      action.textContent = hint === undefined ? "Renew GitHub sign-in" : "Sign in to GitHub";
    }
    // The way to fix a failing check is large and filled; Renew is small.
    action.classList.toggle("btn-large", hint !== undefined);
    action.classList.toggle("btn-primary", hint !== undefined);
  }
  if (hint === undefined) {
    status.textContent = name.endsWith("_signin") ? "Signed in" : "Ready";
  } else {
    status.textContent = name.endsWith("_signin") ? "Signed out" : "Missing";
    fix.hidden = false;
    fix.textContent = hint;
  }
}

function updateContinueButton(checks: Pick<SetupChecks, CheckName>): void {
  const btn = document.getElementById("btn-continue") as HTMLButtonElement;
  const hint = document.getElementById("continue-hint") as HTMLElement;

  const failing = failingChecks(checks, toolOf(toolState));

  if (failing.length === 0) {
    btn.disabled = false;
    btn.textContent = "Continue";
    hint.textContent = "All checks passed. Click Continue to proceed.";
    hint.classList.remove("text-danger");
  } else {
    btn.disabled = true;
    btn.textContent = "Continue";
    hint.textContent = `Fix the following to continue: ${failing.map((name) => CHECK_LABELS[name]).join(", ")}`;
    hint.classList.add("text-danger");
  }
}

// The AI tool list, and the sign-in row of the tool in it. The list waits for
// a running sign-in, as the other controls of the checks do.
function renderTool(): void {
  const lock = toolLock(toolState);
  showTool(
    document.querySelector<HTMLSelectElement>("#tool")!,
    toolState,
    signingIn || lock !== null,
  );
  const why = document.querySelector<HTMLElement>("#tool-lock")!;
  why.hidden = lock === null;
  why.textContent = lock;
  const agy = toolOf(toolState) === "agy";
  document.querySelector<HTMLElement>("#check-claude-code")!.hidden = agy;
  document.querySelector<HTMLElement>("#check-agy")!.hidden = !agy;
  if (lastChecks !== null && !signingIn) updateContinueButton(lastChecks);
}

async function saveTool(tool: string): Promise<void> {
  const status = document.querySelector<HTMLElement>("#tool-status")!;
  status.textContent = "";
  try {
    toolState = await invoke<ServiceSnapshot>("set_tool", { tool });
  } catch (err) {
    status.textContent = `Could not change the AI tool: ${err}`;
  }
  renderTool();
}

async function runChecks(): Promise<void> {
  lastChecks = null;
  (document.getElementById("btn-continue") as HTMLButtonElement).disabled = true;
  for (const name of CHECK_ORDER) {
    const el = getCheckElement(name);
    const status = el.querySelector(".check-status") as HTMLElement;
    el.dataset.state = "checking";
    status.textContent = "Checking…";
  }

  try {
    const checks = await invoke<SetupView>("run_setup_checks_cmd");
    for (const name of CHECK_ORDER) {
      const canAct =
        (name === "hivectl" && checks.hivectl_download) ||
        (name === "github_signin" && checks.github_browser_signin) ||
        (name === "claude_signin" && checks.claude_browser_signin);
      updateCheckDisplay(name, checks[name], canAct);
    }
    lastChecks = checks;
    updateContinueButton(checks);
  } catch (err) {
    console.error("Failed to run setup checks:", err);
    const hint = document.getElementById("continue-hint") as HTMLElement;
    hint.textContent = `Could not complete setup checks: ${err}`;
    hint.classList.add("text-danger");
  }
}

const signInStatus = document.querySelector<HTMLElement>("#signin-progress")!;
const claudeDialog = document.querySelector<HTMLDialogElement>("#claude-code-dialog")!;
const claudeInput = document.querySelector<HTMLInputElement>("#claude-code-input")!;
const cancelGitHubButton = document.querySelector<HTMLButtonElement>("#btn-cancel-github")!;
let githubAttemptId: number | undefined;
let claudePromptId: number | undefined;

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
      signInStatus.textContent = typeof error === "string" ? error : "Could not submit the code.";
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
  const continueButton = document.querySelector<HTMLButtonElement>("#btn-continue")!;
  const continueWasDisabled = continueButton.disabled;
  continueButton.disabled = true;
  const deviceCode = document.querySelector<HTMLElement>("#github-device-code")!;
  const buttons = document.querySelectorAll<HTMLButtonElement>(".check-action, #btn-recheck");
  for (const button of buttons) button.disabled = true;
  renderTool();
  signInStatus.textContent = "Starting sign-in…";

  try {
    const progress = channel<SignInEvent>((message) => {
      if (message.event === "github_started") {
        githubAttemptId = message.attempt_id;
        cancelGitHubButton.hidden = false;
      } else if (message.event === "github_saving") {
        githubAttemptId = undefined;
        cancelGitHubButton.hidden = true;
        document.querySelector("#github-device-instructions")?.setAttribute("hidden", "");
        signInStatus.textContent = "Saving GitHub sign-in…";
      } else if (message.event === "device_code") {
        deviceCode.textContent = message.code;
        document.querySelector("#github-device-instructions")?.removeAttribute("hidden");
        signInStatus.textContent = "Enter the code in your browser to complete GitHub sign-in.";
      } else {
        claudePromptId = message.prompt_id;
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
    signInStatus.textContent = typeof error === "string" ? error : "Sign-in failed. Try again.";
  } finally {
    githubAttemptId = undefined;
    cancelGitHubButton.hidden = true;
    cancelGitHubButton.disabled = false;
    claudePromptId = undefined;
    claudeInput.value = "";
    claudeDialog.close();
    document.querySelector("#github-device-instructions")?.setAttribute("hidden", "");
    deviceCode.textContent = "";
    for (const button of buttons) button.disabled = false;
    signingIn = false;
    // Continue is for the tool that is chosen now.
    renderTool();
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
    signInStatus.textContent =
      typeof error === "string" ? error : "Could not install hivectl. Try again.";
  } finally {
    for (const button of buttons) button.disabled = false;
    signingIn = false;
    renderTool();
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

  try {
    await invoke("proceed_to_consent");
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
}

// A window opened again while a relay runs: the way to what Forager is
// doing, and to Pause, does not wait for the checks or for Continue. The
// same link leads to the resume prompt when a restart paused lending, so a
// rebooted setup is not walked through first-run as if it were new.
async function showSimpleViewLink(): Promise<void> {
  const link = document.getElementById("simple-view-link") as HTMLElement;
  const leadsToSimpleView = (state: ServiceSnapshot): boolean =>
    state.relay !== null ||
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
    toolState = state;
    renderTool();
  });
  try {
    const state = await invoke<ServiceSnapshot>("get_state");
    if (heard) return;
    link.hidden = !leadsToSimpleView(state);
    toolState = state;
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
