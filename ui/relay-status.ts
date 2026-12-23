// What the window says about the relay: why no task is running, where tasks
// run, and whether a newer Forager is out. Kept free of the DOM for tests.

/// A reason as the service sends it: `{ "<Code>": { "action": "…" } }`.
export type Reason = Record<string, { action: string; which?: "github" | "claude"; what?: string }>;

export interface RelayState {
  mode: "Working" | "Paused" | "Draining" | "Idle" | "NeedsAttention";
  reason: Reason | null;
  relay: { isolation: string } | null;
  update_available?: string | null;
}

// The same sentences as Reason::text in forager-core.
const REASON_TEXT: Record<string, string> = {
  Paused: "Paused by you",
  NoWork: "No work available from the hive",
  HandedBack: "Paused too long; the task was handed back to the hive",
  QuotaReserveReached: "Quota reserve reached; waiting for reset",
  QuotaUnmeasurable: "Cannot measure quota; not starting work",
  ModelNotAccepted: "Chosen model not accepted by this hive",
  HiveTooOld: "Hive version too old for Forager",
  FeatureMissing: "Hive is missing an optional feature",
  RuntimeMissing: "Container runtime (Podman or Docker) not found",
  ConsentNeeded: "Consent required before starting work",
  SetupIncomplete: "Setup incomplete; see checklist",
  HiveUnreachable: "Could not reach the hive",
  RelayStatusUnreadable: "Cannot read the relay's status; the display may be stale",
  RelayStopped: "The relay stopped",
  RelaySupervisionCrashed: "Checking the relay crashed; the display may be stale",
  RelayStartFailed: "The relay could not be started",
  UpdateAvailable: "A newer Forager version is available",
};

// FeatureMissing says which feature is missing: one sentence for each `what`,
// as in Reason::text. Any other `what` gets the FeatureMissing sentence above.
const FEATURE_TEXT: Record<string, string> = {
  relay_control: "This hivectl cannot start or control relays yet",
  relay_pause: "This hivectl cannot pause a running relay yet",
  paused_state: "Hive cannot hold paused tasks; long pauses will hand back early",
  hand_back: "Hive cannot hand back tasks immediately; will wait for lease expiry",
  login_hold: "Hive does not report expired logins; may not notify promptly",
  quota_hold: "Hive admits tools with unmeasurable quota; Forager will not use them",
  hub_descriptions: "Hub does not provide hive descriptions",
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
      : code === "FeatureMissing"
        ? (FEATURE_TEXT[detail?.what ?? ""] ?? REASON_TEXT.FeatureMissing)
        : (REASON_TEXT[code] ?? code);
  return detail?.action ? `${text}. ${detail.action}.` : `${text}.`;
}

/// The lines the window shows for the relay, most important first.
export function relayStatusLines(state: RelayState): string[] {
  const lines: string[] = [];
  // The service gives every Draining state the NoWork reason. That is not
  // why nothing new starts, so the Simple View's Draining line is shown.
  const noNewTasks = state.mode === "Draining" && (!state.reason || Object.keys(state.reason)[0] === "NoWork");
  if (noNewTasks) lines.push("Taking no new tasks; the current one will finish.");
  else if (state.reason) lines.push(reasonText(state.reason));
  else if (state.mode === "Working") lines.push("Working on a task.");
  if (state.relay?.isolation) lines.push(`Tasks run in a ${state.relay.isolation} container.`);
  if (state.update_available) {
    lines.push(`Forager ${state.update_available} is available. Update it from your package source.`);
  }
  return lines;
}
