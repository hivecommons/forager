// What the window says about the relay: why no task is running, where tasks
// run, and whether a newer Forager is out. Kept free of the DOM for tests.

import { errorCode } from "./service-error.ts";

/// A reason as the service sends it: `{ "<Code>": { "action": "…" } }`.
export type Reason = Record<
  string,
  {
    action: string;
    which?: "github" | "claude";
    what?: string;
    role?: string;
    tasks?: number;
    several?: boolean;
  }
>;

/// A relay start that takes longer than usual, as the service sends it.
export interface SlowStart {
  relay: string;
  // Whether the relay's container image is being downloaded.
  downloading: boolean;
  // When the start began, as seconds since the Unix epoch.
  since: number;
  // How much of that image is downloaded, in bytes, when hivectl says so.
  pull?: { done: number; total: number } | null;
}

/// The new tasks of a relay that was started with a limit. `done`: it takes no
/// more.
export interface TaskCount {
  taken: number;
  limit: number;
  done: boolean;
}

/// What a relay does without its hive's task, or beside it: a repair of one of
/// the contributor's own pull requests, or a look at all of them for comments,
/// which names none.
export interface BesideView {
  kind: "Repair" | "Review";
  repository: string;
  issue_or_pr: string;
  elapsed_seconds: number;
}

/// What `work` is, without the pull request.
export const besideWords = (work: BesideView): string =>
  work.kind === "Repair"
    ? "repairing your pull request"
    : "checking your open pull requests for comments";

/// Whether a relay does anything: its hive's task, or something beside it.
export const works = (row: {
  task?: object | null;
  relay?: { beside?: BesideView[] } | null;
}): boolean => Boolean(row.task) || Boolean(row.relay?.beside?.length);

export const capital = (words: string): string => words[0].toUpperCase() + words.slice(1);

/// "1 new task", "3 new tasks".
export function newTasks(count: number): string {
  return `${count} new ${count === 1 ? "task" : "tasks"}`;
}

export interface RelayState {
  mode: "Working" | "Paused" | "Draining" | "Idle" | "NeedsAttention";
  reason: Reason | null;
  // `role` is the agent role the running relay asked its hive for, if any.
  // `status` is the relay's status as the service names it: "stopped" once
  // the relay has stopped. `model` is the model and effort Forager started
  // the running relay with, if it gave it any.
  relay: {
    isolation: string;
    role?: string | null;
    status?: unknown;
    model?: { model: string; effort: string } | null;
    tasks?: TaskCount;
    beside?: BesideView[];
  } | null;
  task?: object | null;
  // What Forager does by itself once the running task is done, when the
  // contributor asked for that. Missing after "No new tasks", which keeps the
  // relay.
  after_task?: "Stop" | "Quit" | null;
  // The relay start under way, once it takes longer than usual.
  starting?: SlowStart | null;
  // The role the relay asks for the next time it starts, if one is set.
  relay_role?: string | null;
  // The AI tool Forager lends. A state without it is Claude Code's.
  tool?: string;
  // After how many new tasks the next relay ends, 0 for no limit. Only there
  // for a tool that does not say how much is left.
  task_limit?: number;
  // The model and effort the joined hive's relay is given the next time it
  // starts, if a choice is saved for that hive.
  relay_model?: { model: string; effort: string } | null;
  update_available?: string | null;
  // The running version was withdrawn as faulty; `install` names the
  // version to install instead.
  known_bad?: { version: string; install: string } | null;
  update_check_failing?: boolean;
  // When a check for a newer release last got an answer, as seconds since
  // the Unix epoch, if one ever did.
  update_check_last_ok?: number | null;
}

/// One relay's row in the state's list of relays: the joined hive's own
/// relay first, then each named relay beside it.
export interface RelaySummary {
  name: string;
  mode: RelayState["mode"];
  relay: RelayState["relay"];
  task: { repository: string; issue_or_pr: string; elapsed_seconds?: number } | null;
  reason: Reason | null;
  quota: QuotaView | null;
  role?: string | null;
  // What Forager does once this relay's task is done.
  after_task?: "Stop" | "Quit" | null;
}

/// The state's list of relays, when the service sends one.
export interface RelaysState extends RelayState {
  hive?: { hive_name: string } | null;
  relays?: RelaySummary[];
  /// The named relays that ended by themselves.
  ended?: RelaySummary[];
}

// The same sentences as Reason::text in forager-core, pinned row by row by
// tests/fixtures/reason-text.json, which the Rust and TypeScript tests both
// read.
export const REASON_TEXT: Record<string, string> = {
  Paused: "Paused by you",
  NoWork: "No work available from the hive",
  HandedBack: "Paused too long; the task was handed back to the hive",
  AgyNotSignedIn: "agy is not signed in",
  FirstReadingAwaited: "Waiting for agy's first usage reading, which can take about six minutes",
  ModelUsageUnreadable:
    "Forager cannot read how much of this model's usage is left, so the relay takes no tasks",
  QuotaReserveReached: "Quota reserve reached; waiting for reset",
  SpendingCapReached: "The relay reached its monthly spending cap",
  QuotaUnmeasurable: "Cannot measure quota; not starting work",
  AgySignInNeeded: "Waiting for agy: its sign-in, or its first usage reading",
  ToolSignInNeeded: "The AI tool is not signed in",
  ToolKeyRefused: "The AI server refused the API key",
  KeyLimitReached: "The OpenRouter key has nothing left of its limit",
  ModelNotAccepted: "Chosen model not accepted by this hive",
  HiveTooOld: "Hive version too old for Forager",
  FeatureMissing: "Hive is missing an optional feature",
  RuntimeMissing: "Container runtime (Podman or Docker) not found",
  ConsentNeeded: "Consent required before starting work",
  SetupIncomplete: "Setup incomplete; see checklist",
  HiveUnreachable: "Could not reach the hive",
  RelayStatusUnreadable: "Cannot read the relay's status; the display may be stale",
  RelayStopped: "The relay stopped",
  RelayStopFailed: "The relay could not be stopped; it may still take work",
  RelaySupervisionCrashed: "Checking the relay crashed; the display may be stale",
  RelayStartFailed: "The relay could not be started",
  RoleRefused: "The hive refused this relay's agent role",
  LendingPausedAfterRestart: "Your relay has not started again",
  UpdateAvailable: "A newer Forager version is available",
};

// FeatureMissing says which feature is missing: one sentence for each `what`,
// as in Reason::text. Any other `what` gets the FeatureMissing sentence above.
// The shared fixture pins these too, one row per `what`.
export const FEATURE_TEXT: Record<string, string> = {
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
      : code === "TasksTaken"
        ? `Took its ${newTasks(detail?.tasks ?? 0)}`
        : code === "FeatureMissing"
          ? (FEATURE_TEXT[detail?.what ?? ""] ?? REASON_TEXT.FeatureMissing)
          : code === "LendingPausedAfterRestart" && detail?.several
            ? "Your relays have not started again"
            : (REASON_TEXT[code] ?? code);
  return detail?.action ? `${text}. ${detail.action}.` : `${text}.`;
}

/// Whether a relay waits for a sign-in to agy, whose steps are on its own page.
export const waitsForAgy = (reason: Reason | null | undefined): boolean =>
  Boolean(reason?.AgyNotSignedIn || reason?.AgySignInNeeded);

/// `reasonText` for a relay's row in a list. The steps to sign in to agy are not
/// on the page with the list: its button Sign in leads to them.
export function rowReasonText(reason: Reason): string {
  if (!waitsForAgy(reason)) return reasonText(reason);
  const [code] = Object.keys(reason);
  return reasonText({ [code]: { action: "Choose Sign in" } } as Reason);
}

/// What a page says about a command that failed with `error`: the error's
/// words, which `invoke` passes on without the service's code. Null when the
/// reason in `state` already says them, so the failure is not told twice.
export function failureText(error: unknown, state: RelayState | null): string | null {
  const text = String(error);
  if (state?.reason && reasonText(state.reason).startsWith(`${text}.`)) return null;
  return text;
}

/// Whether `error` says only that the contributor cancelled the start: that
/// is news, not a failure. The service's stable code says so; the words are
/// presentation and may change in any release.
export function startCancelled(error: unknown): boolean {
  return errorCode(error) === "START_CANCELLED";
}

/// What a page says when a start failed: `failed` and the error, or only that
/// the contributor cancelled it, in the service's words.
export function startFailure(failed: string, error: unknown): string {
  const text = String(error);
  return startCancelled(error) ? text : `${failed}: ${text}`;
}

/// Whether the relay in `state` has stopped: after a quit, after another
/// hive was chosen, after a paused task was handed back, or when it ended
/// by itself. A stopped relay takes no work until Start runs one again.
export function relayStopped(state: RelayState): boolean {
  return state.relay?.status === "stopped";
}

/// Whether the relay in `state` is being brought back: `hivectl` ended its
/// container — as an update it makes by itself does — and the relay's
/// supervisor starts a new one. The service reports such a relay as
/// starting, with nothing known of a task or a quota reading, and Forager
/// leaves it alone until it runs again or has not come back in time. A
/// relay that needs attention is not starting, even when `hivectl` cannot
/// yet say what it does.
export function relayStarting(state: {
  mode: RelayState["mode"];
  relay?: { status?: unknown } | null;
}): boolean {
  return state.mode === "Idle" && state.relay?.status === "starting";
}

/// What the window says in place of the NoWork sentence while the relay is
/// stopped, or null in any other state. The service keeps the NoWork reason
/// after a quit, and after another hive is chosen, and a stopped relay is
/// not waiting for work. The same words as `surface` in forager-core's
/// desktop notifications for the same conditions.
export function stoppedText(state: RelayState): string | null {
  const noWork = state.reason !== null && Object.keys(state.reason)[0] === "NoWork";
  return state.mode === "Idle" && noWork && relayStopped(state)
    ? "Not contributing; the relay is stopped"
    : null;
}

/// Whether the contributor quit Forager, the tasks are done, and a relay did
/// not stop: the hive's own, or a named one.
export function quitBlocked(state: RelaysState): boolean {
  const relays = [state, ...(state.relays ?? [])];
  return (
    state.after_task === "Quit" &&
    relays.some(
      (relay) =>
        relay.mode === "NeedsAttention" &&
        (relay.reason === null || "RelayStopFailed" in relay.reason),
    )
  );
}

/// What the window says while Forager finishes a task and then stops or quits,
/// or null when it does not wait for that. A reason that is about something
/// else, such as a status that cannot be read, follows it.
export function afterTaskText(state: RelaysState): string | null {
  if (!state.after_task) return null;
  const running = (state.relays ?? []).filter((row) => row.relay?.status !== "stopped");
  const some = running.filter((row) => row.after_task).length;
  if (state.after_task === "Stop" && some > 0 && some < running.length)
    return some === 1
      ? "One relay stops when its task is done. The others keep going."
      : `${some} relays stop when their tasks are done. The others keep going.`;
  const other = state.reason !== null && Object.keys(state.reason)[0] !== "NoWork";
  if (quitBlocked(state))
    return "Forager cannot quit: a relay did not stop, so it may still take tasks. Forager tries again every 15 seconds.";
  const text =
    state.after_task === "Quit"
      ? "Forager quits when the current task is done."
      : "Forager stops contributing when the current task is done.";
  return other && state.reason ? `${text} ${reasonText(state.reason)}` : text;
}

/// What the window says about the relay's agent role, or null when no role
/// is set and none was asked for. A running relay keeps the role it started
/// with, so a role chosen since then is named as the next start's.
export function roleLine(state: RelayState): string | null {
  const next = state.relay_role ?? null;
  if (!state.relay)
    return next ? `The relay will ask the hive for the role "${next}" when it starts.` : null;
  const running = state.relay.role ?? null;
  if (running === next)
    return running ? `This relay asked the hive for the role "${running}".` : null;
  const now = running
    ? `This relay asked the hive for the role "${running}".`
    : "This relay asked the hive for no role.";
  const later = next ? `The next start asks for "${next}".` : "The next start asks for no role.";
  return `${now} ${later}`;
}

/// The quota reading a relay's row may carry.
export interface QuotaView {
  tool: string;
  percent_remaining: number;
  reserve_percent: number;
  window_reset_seconds: number | null;
}

/// The mode's label, the same words forager-core's `status` module uses.
const MODE_LABEL: Record<RelayState["mode"], string> = {
  Working: "Working",
  Draining: "Finishing the current task",
  Paused: "Paused",
  Idle: "Idle",
  NeedsAttention: "Needs attention",
};

/// What the relay does while it has no task, or null.
function besideText(row: RelayState): string | null {
  const work = row.task ? undefined : row.relay?.beside?.[0];
  if (!work) return null;
  return [besideWords(work), work.repository, work.issue_or_pr].filter(Boolean).join(" ");
}

/// What one relay is doing, with its role and task, in one line.
/// Why a relay beside the hive's own ended, and what it means.
export function endedText(reason: Reason | null): string {
  if (reason === null) return "";
  return reason.RelayStopped
    ? "The relay stopped by itself or in a terminal. It takes no tasks until you start it again."
    : reasonText(reason);
}

export function relayLine(row: RelaySummary): string {
  let line = MODE_LABEL[row.mode];
  if (row.role) line += ` (role: ${row.role})`;
  const beside = besideText(row);
  if (row.task && (row.mode === "Working" || row.mode === "Draining")) {
    line += ` — ${row.task.repository} ${row.task.issue_or_pr}`;
  } else if (beside && (row.mode === "Working" || row.mode === "Draining")) {
    line += ` — ${beside}`;
  } else if (row.reason && !(row.mode === "Draining" && row.reason.NoWork)) {
    // That there is no work is not why a relay that finishes takes nothing new.
    line += ` — ${rowReasonText(row.reason)}`;
  }
  return line;
}

/// What the window says after "No new tasks".
export const noNewTasksText = (state: RelayState): string =>
  besideText(state) === null
    ? "Taking no new tasks; the current one will finish."
    : "Taking no new tasks.";

/// Forager's releases on GitHub, where every release is published. The
/// update lines name it as "Forager's releases page".
export const RELEASES_PAGE = "https://github.com/hivecommons/forager/releases";

/// The words of a line that open Forager's releases page in the browser.
export interface ReleasesLink {
  text: string;
  href: string;
}

/// `line` with the releases page it names as a link, for the window: the
/// words stay as `relayStatusLines` writes them, so the tests and every
/// surface that shows plain words read them alone.
export function withReleasesLink(line: string): (string | ReleasesLink)[] {
  const words = "Forager's releases page";
  const at = line.indexOf(words);
  if (at < 0) return [line];
  return [
    `${line.slice(0, at)}Forager's `,
    { text: "releases page", href: RELEASES_PAGE },
    line.slice(at + words.length),
  ];
}

/// The lines the window shows for the relay, most important first.
export function relayStatusLines(state: RelaysState): string[] {
  const lines: string[] = [];
  // The service gives every Draining state the NoWork reason. That is not
  // why nothing new starts, so the Simple View's Draining line is shown.
  const noNewTasks =
    state.mode === "Draining" && (!state.reason || Object.keys(state.reason)[0] === "NoWork");
  // This line is on the Choose a hive page, where Start is.
  const stopped = stoppedText(state);
  const after = afterTaskText(state);
  if (after !== null) lines.push(after);
  else if (noNewTasks) lines.push(noNewTasksText(state));
  else if (stopped !== null) lines.push(`${stopped}. To contribute again, choose Start.`);
  else if (relayStarting(state)) lines.push("The relay is starting again.");
  else if (state.reason) lines.push(reasonText(state.reason));
  else if (state.mode === "Working")
    lines.push(`${capital(besideText(state) ?? "working on a task")}.`);
  if (state.relay?.isolation) lines.push(`Tasks run in a ${state.relay.isolation} container.`);
  const role = roleLine(state);
  if (role !== null) lines.push(role);
  if (state.known_bad) {
    lines.push(
      `Forager ${state.known_bad.version} has a known problem; install ${state.known_bad.install} from Forager's releases page instead.`,
    );
  }
  if (state.update_available) {
    lines.push(
      `Forager ${state.update_available} is available. Download it from Forager's releases page and install it over this one.`,
    );
  }
  if (state.update_check_failing) {
    // With a release already shown, the line above already names the releases
    // page, so this line does not say it again. When a check ever got an
    // answer, the line says since when none did, so a contributor can tell
    // a channel dead for weeks from one quiet for an afternoon; without one
    // there is no date to name.
    const since = state.update_check_last_ok
      ? ` since ${lastAnswerDate(state.update_check_last_ok)}`
      : "";
    lines.push(
      state.update_available
        ? `Cannot check for Forager updates${since}.`
        : `Cannot check for Forager updates${since}. Look for a newer version on Forager's releases page.`,
    );
  }
  return lines;
}

/// The day a check for a newer release last got an answer, as "YYYY-MM-DD"
/// in UTC. The line needs to say which day it was, not the hour, and one
/// fixed form keeps the sentence the same on every machine.
function lastAnswerDate(seconds: number): string {
  return new Date(seconds * 1000).toISOString().slice(0, 10);
}
