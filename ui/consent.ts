// Consent screen: the statement, confirmed by an explicit action, recorded
// by the service for every hive and AI tool.

import type { CheckResult } from "./hive-choice.js";
import { invoke } from "./tauri.js";

interface ConsentStatement {
  points: string[];
  confirmation: string;
  /// Which statement it is. The service refuses the agreement to another one.
  statement: number;
}

interface ForagerState {
  hive: { hive_name: string } | null;
  setup: { consent: CheckResult };
}

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

document.addEventListener("DOMContentLoaded", async () => {
  const status = byId("status");
  const agree = byId<HTMLInputElement>("agree");
  const button = byId<HTMLButtonElement>("btn-agree");
  byId("btn-back").addEventListener("click", () => {
    window.location.href = "choose-hive.html";
  });

  // An error has the colour of one; its words say what failed.
  const fail = (text: string) => {
    status.textContent = text;
    status.classList.add("text-danger");
  };

  let statement: ConsentStatement;
  let state: ForagerState;
  try {
    [statement, state] = await Promise.all([
      invoke<ConsentStatement>("consent_statement"),
      invoke<ForagerState>("get_state"),
    ]);
  } catch (err) {
    fail(`Could not load the statement: ${err}`);
    return;
  }

  byId("points").replaceChildren(
    ...statement.points.map((point) =>
      Object.assign(document.createElement("li"), { textContent: point }),
    ),
  );
  byId("agree-label").textContent = statement.confirmation;
  // Until now there was nothing to read and nothing to agree to.
  byId("statement").hidden = false;
  byId("consent-form").hidden = false;

  const hive = state.hive?.hive_name;
  if (!hive) {
    status.textContent = "Join a hive first.";
    agree.disabled = true;
    return;
  }
  byId("for-hive").textContent = "Read this before any task runs.";
  if (state.setup.consent === "Ok") {
    status.textContent = "You have already agreed.";
  }

  // Agreeing takes an explicit action: the box is never ticked for you.
  agree.addEventListener("change", () => {
    button.disabled = !agree.checked;
  });

  byId("consent-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!agree.checked) return;
    button.disabled = true;
    try {
      const after = await invoke<ForagerState>("give_consent", { statement: statement.statement });
      if (after.setup.consent === "Ok") {
        window.location.href = "choose-hive.html";
        return;
      }
      fail("Forager did not record your agreement. Try again.");
    } catch (err) {
      fail(`Could not record your agreement: ${err}`);
    }
    button.disabled = !agree.checked;
  });
});
