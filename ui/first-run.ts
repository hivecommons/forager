// First-run screen logic

interface CheckResult {
  Ok?: true;
  Missing?: { fix: string };
}

interface SetupChecks {
  container_runtime: CheckResult;
  hivectl: CheckResult;
  github_signin: CheckResult;
  claude_signin: CheckResult;
  consent: CheckResult;
}

interface TauriInvoke {
  (cmd: "run_setup_checks_cmd"): Promise<SetupChecks>;
  (cmd: "sign_in_github"): Promise<{ success: boolean; error?: string }>;
  (cmd: "sign_in_claude_code"): Promise<{ success: boolean; error?: string }>;
  (cmd: "open_permissions"): Promise<void>;
  (cmd: "proceed_to_consent"): Promise<void>;
}

declare const invoke: TauriInvoke;

const CHECK_ORDER: Array<keyof SetupChecks> = [
  "container_runtime",
  "hivectl",
  "github_signin",
  "claude_code_signin",
];

const CHECK_LABELS: Record<string, string> = {
  container_runtime: "Container Runtime",
  hivectl: "hivectl",
  github_signin: "GitHub Sign-In",
  claude_code_signin: "Claude Code Sign-In",
};

function getCheckElement(name: string): HTMLElement {
  const el = document.getElementById(`check-${name.replace("_", "-")}`);
  if (!el) throw new Error(`Check element not found: ${name}`);
  return el;
}

function isCheckOk(result: CheckResult): boolean {
  return "Ok" in result;
}

function getFixHint(result: CheckResult): string | undefined {
  if ("Missing" in result) {
    return result.Missing.fix;
  }
  return undefined;
}

function updateCheckDisplay(name: string, result: CheckResult): void {
  const el = getCheckElement(name);
  const icon = el.querySelector(".check-icon") as HTMLElement;
  const fix = el.querySelector(".check-fix") as HTMLElement;
  const action = el.querySelector(".check-action") as HTMLButtonElement;
  const status = el.querySelector(".check-status") as HTMLElement;

  icon.classList.remove("pass", "fail", "checking");
  fix.hidden = true;
  if (action) action.hidden = true;
  status.textContent = "";
  status.classList.remove("pass", "fail", "checking");

  if (isCheckOk(result)) {
    icon.classList.add("pass");
    status.textContent = "Ready";
    status.classList.add("pass");
  } else {
    icon.classList.add("fail");
    status.textContent = "Missing";
    status.classList.add("fail");
    fix.hidden = false;
    fix.textContent = getFixHint(result) || "See details";
    if (action && (name === "github_signin" || name === "claude_code_signin")) {
      action.hidden = false;
    }
  }
}

function updateContinueButton(checks: SetupChecks): void {
  const btn = document.getElementById("btn-continue") as HTMLButtonElement;
  const hint = document.getElementById("continue-hint") as HTMLElement;

  // Check the four main setup items (consent is handled separately)
  const mainChecks = ["container_runtime", "hivectl", "github_signin", "claude_code_signin"];
  const allPass = mainChecks.every((name) => isCheckOk(checks[name as keyof SetupChecks]));

  if (allPass) {
    btn.disabled = false;
    btn.textContent = "Continue";
    hint.textContent = "All checks passed. Click Continue to proceed.";
    hint.style.color = "";
  } else {
    btn.disabled = true;
    btn.textContent = "Continue";
    const failing = mainChecks
      .filter((name) => !isCheckOk(checks[name as keyof SetupChecks]))
      .map((n) => CHECK_LABELS[n]);
    hint.textContent = `Fix the following to continue: ${failing.join(", ")}`;
    hint.style.color = "var(--error-color, #ef4444)";
  }
}

async function runChecks(): Promise<void> {
  for (const name of CHECK_ORDER) {
    const el = getCheckElement(name);
    const icon = el.querySelector(".check-icon") as HTMLElement;
    const status = el.querySelector(".check-status") as HTMLElement;
    icon.classList.add("checking");
    status.textContent = "Checking…";
    status.classList.add("checking");
  }

  try {
    const checks = await invoke("run_setup_checks_cmd");
    for (const name of CHECK_ORDER) {
      updateCheckDisplay(name, checks[name as keyof SetupChecks]);
    }
    updateContinueButton(checks);
  } catch (err) {
    console.error("Failed to run setup checks:", err);
    const hint = document.getElementById("continue-hint") as HTMLElement;
    hint.textContent = "Failed to run checks. See console for details.";
    hint.style.color = "var(--error-color, #ef4444)";
  }
}

async function handleGitHubSignIn(): Promise<void> {
  const btn = document.getElementById("btn-github-signin") as HTMLButtonElement;
  const originalText = btn.textContent;
  btn.disabled = true;
  btn.textContent = "Opening browser…";

  try {
    const result = await invoke("sign_in_github");
    if (result.success) {
      await runChecks();
    } else {
      alert(`GitHub sign-in failed: ${result.error || "Unknown error"}`);
    }
  } catch (err) {
    console.error("GitHub sign-in error:", err);
    alert("GitHub sign-in failed. See console for details.");
  } finally {
    btn.disabled = false;
    btn.textContent = originalText;
  }
}

async function handleClaudeSignIn(): Promise<void> {
  const btn = document.getElementById("btn-claude-signin") as HTMLButtonElement;
  const originalText = btn.textContent;
  btn.disabled = true;
  btn.textContent = "Starting sign-in…";

  try {
    const result = await invoke("sign_in_claude_code");
    if (result.success) {
      await runChecks();
    } else {
      alert(`Claude Code sign-in failed: ${result.error || "Unknown error"}`);
    }
  } catch (err) {
    console.error("Claude Code sign-in error:", err);
    alert("Claude Code sign-in failed. See console for details.");
  } finally {
    btn.disabled = false;
    btn.textContent = originalText;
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

document.addEventListener("DOMContentLoaded", () => {
  document.getElementById("btn-github-signin")?.addEventListener("click", handleGitHubSignIn);
  document.getElementById("btn-claude-signin")?.addEventListener("click", handleClaudeSignIn);
  document.getElementById("btn-permissions")?.addEventListener("click", handlePermissions);
  document.getElementById("btn-continue")?.addEventListener("click", handleContinue);

  runChecks();
});

export { updateCheckDisplay, updateContinueButton, CHECK_ORDER, CHECK_LABELS };
