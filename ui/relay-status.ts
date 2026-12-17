// What the window says about the relay: why no task is running, where tasks
// run, and whether a newer Forager is out. Kept free of the DOM for tests.

/// A reason as the service sends it: `{ "<Code>": { "action": "…" } }`.
export type Reason = Record<string, { action: string; which?: "github" | "claude"; what?: string }>;

export interface RelayState {
  mode: "Working" | "Paused" | "Draining" | "Idle" | "NeedsAttention";
  reason: Reason | null;
  relay: { isolation: string; status?: string | Record<string, string> } | null;
  update_available?: string | null;
}

// The same sentences as Reason::text in forager-core.
const REASON_TEXT: Record<string, string> = {
  Paused: "Paused by you",
  PauseHandedBack: "Your paused task was handed back to the hive",
  NoNewTasks: "Taking no new tasks",
  FinishingBeforeQuit: "Finishing the current task before quitting",
  QuitComplete: "Relay stopped; no task held",
  StopUnconfirmed: "Hive has not confirmed that the task was released or the relay stopped",
  NoWork: "No work available from the hive",
  QuotaReserveReached: "Quota reserve reached; waiting for reset",
  QuotaUnmeasurable: "Cannot measure quota; not starting work",
  ModelNotAccepted: "Chosen model not accepted by this hive",
  HiveTooOld: "Hive version too old for Forager",
  FeatureMissing: "Hive is missing an optional feature",
  RuntimeMissing: "Container runtime (Podman or Docker) not found",
  ConsentNeeded: "Consent required before starting work",
  SetupIncomplete: "Setup incomplete; see checklist",
  UpdateAvailable: "A newer Forager version is available",
};

/// The reason's sentence and suggested action, as one line.
export function reasonText(reason: Reason): string {
  const [code, detail] = Object.entries(reason)[0] ?? [];
  if (code === undefined) return "";
  const text =
    code === "LoginExpired"
      ? detail?.which === "github"
        ? "GitHub login expired"
        : "Claude Code login expired"
      : (REASON_TEXT[code] ?? code);
  return detail?.action ? `${text}. ${detail.action}.` : `${text}.`;
}

/// The lines the window shows for the relay, most important first.
export function relayStatusLines(state: RelayState): string[] {
  const lines: string[] = [];
  if (state.reason) lines.push(reasonText(state.reason));
  else if (state.mode === "Working") lines.push("Working on a task.");
  if (state.relay?.isolation) lines.push(`Tasks run in a ${state.relay.isolation} container.`);
  if (state.update_available) {
    lines.push(`Forager ${state.update_available} is available. Update it from your package source.`);
  }
  return lines;
}
