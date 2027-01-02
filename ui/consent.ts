// Consent screen: the statement, confirmed once by an explicit action, and
// recorded by the service for every hive and AI tool.

import type { CheckResult } from "./hive-choice.js";
import { carryingHive, linkedHive } from "./linked-hive.js";
import { invoke } from "./commands.js";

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
  const button = byId<HTMLButtonElement>("btn-continue");
  // Welcome leads here the first time; the other pages while it is missing.
  const fromWelcome = new URLSearchParams(window.location.search).get("from") === "welcome";
  // A link that named a hive is still named on the page that comes next,
  // so that the person the link brought lands on it.
  const hive = linkedHive(window.location.search);
  byId("btn-back").addEventListener("click", () => {
    window.location.href = fromWelcome
      ? carryingHive("first-run.html", hive)
      : carryingHive("choose-hive.html", hive);
  });

  // An error has the colour of one; its words say what failed.
  const say = (text: string, failed = false) => {
    status.textContent = text;
    status.classList.toggle("text-danger", failed);
  };

  let statement: ConsentStatement;
  let state: ForagerState;
  try {
    [statement, state] = await Promise.all([
      invoke<ConsentStatement>("consent_statement"),
      invoke<ForagerState>("get_state"),
    ]);
  } catch (err) {
    say(`Could not load the statement: ${err}`, true);
    return;
  }

  byId("points").replaceChildren(
    ...statement.points.map((point) =>
      Object.assign(document.createElement("li"), { textContent: point }),
    ),
  );
  byId("agree-label").textContent = statement.confirmation;
  if (!state.hive) byId("when").textContent = "Read this once, before you choose a hive.";
  // Until now there was nothing to read and nothing to agree to.
  byId("statement").hidden = false;

  if (state.setup.consent === "Ok") {
    // Nothing is left to agree to: the button only leads on.
    say("You have already agreed.");
    button.type = "button";
    button.disabled = false;
    button.addEventListener("click", () => {
      window.location.href = carryingHive("choose-hive.html", hive);
    });
    return;
  }
  byId("consent-form").hidden = false;

  // Agreeing takes an explicit action: the box is never ticked for you.
  const showStep = () => {
    button.disabled = !agree.checked;
    say(agree.checked ? "" : "Tick the box to continue.");
  };
  agree.addEventListener("change", showStep);
  showStep();

  byId("consent-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!agree.checked) return;
    button.disabled = true;
    try {
      const after = await invoke<ForagerState>("give_consent", { statement: statement.statement });
      if (after.setup.consent === "Ok") {
        window.location.href = carryingHive("choose-hive.html", hive);
        return;
      }
      say("Forager did not record your agreement. Try again.", true);
    } catch (err) {
      say(`Could not record your agreement: ${err}`, true);
    }
    button.disabled = !agree.checked;
  });
});
