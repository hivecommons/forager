// First-run screen logic

import { CHECK_LABELS, CHECK_ORDER, failingChecks, fixHint } from "./setup-checks.js";
import type { CheckName, CheckResult, SetupChecks } from "./setup-checks.js";
import { invoke } from "./tauri.js";

interface SignInResult {
  success: boolean;
  error?: string;
}

function getCheckElement(name: CheckName): HTMLElement {
  const el = document.querySelector<HTMLElement>(`[data-check="${name}"]`);
  if (!el) throw new Error(`Check element not found: ${name}`);
  return el;
}

function updateCheckDisplay(name: CheckName, result: CheckResult): void {
  const el = getCheckElement(name);
  const icon = el.querySelector(".check-icon") as HTMLElement;
  const fix = el.querySelector(".check-fix") as HTMLElement;
  const action = el.querySelector(".check-action") as HTMLButtonElement | null;
  const status = el.querySelector(".check-status") as HTMLElement;

  icon.classList.remove("pass", "fail", "checking");
  fix.hidden = true;
  if (action) action.hidden = true;
  status.textContent = "";
  status.classList.remove("pass", "fail", "checking");

  const hint = fixHint(result);
  if (hint === undefined) {
    icon.classList.add("pass");
    status.textContent = "Ready";
    status.classList.add("pass");
  } else {
    icon.classList.add("fail");
    status.textContent = "Missing";
    status.classList.add("fail");
    fix.hidden = false;
    fix.textContent = hint;
    if (action) action.hidden = false;
  }
}

function updateContinueButton(checks: SetupChecks): void {
  const btn = document.getElementById("btn-continue") as HTMLButtonElement;
  const hint = document.getElementById("continue-hint") as HTMLElement;

  const failing = failingChecks(checks);

  if (failing.length === 0) {
    btn.disabled = false;
    btn.textContent = "Continue";
    hint.textContent = "All checks passed. Click Continue to proceed.";
    hint.style.color = "";
  } else {
    btn.disabled = true;
    btn.textContent = "Continue";
    hint.textContent = `Fix the following to continue: ${failing.map((name) => CHECK_LABELS[name]).join(", ")}`;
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
    const checks = await invoke<SetupChecks>("run_setup_checks_cmd");
    for (const name of CHECK_ORDER) {
      updateCheckDisplay(name, checks[name]);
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
    const result = await invoke<SignInResult>("sign_in_github");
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
    const result = await invoke<SignInResult>("sign_in_claude_code");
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
