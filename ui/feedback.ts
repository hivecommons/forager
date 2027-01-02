// The Feedback page: questions, then Review, which shows exactly what is sent,
// then what became of it. What is written is kept by the app while another
// page is open. Nothing typed leaves the computer before Send.

import { blank, draftOf, kindOf, QUESTIONS, similar } from "./feedback-model.js";
import type { OpenIssue, Written } from "./feedback-model.js";
import { KIND_ICON, sidebarKind, sidebarLabel, sidebarName } from "./simple-view-model.js";
import type { Mode } from "./simple-view-model.js";
import { works } from "./relay-status.js";
import type { SlowStart } from "./relay-status.js";
import { errorText } from "./service-error.ts";
import { invoke, listen } from "./commands.js";

interface AppState {
  mode: Mode;
  hive: { hive_name: string } | null;
  // The running task, if there is one. This page only asks whether there is.
  task?: object | null;
  starting?: SlowStart | null;
}

type Account =
  { state: "signed_in"; login: string } | { state: "signed_out" } | { state: "unverified" };

type Outcome =
  | { state: "sent"; number: number; held: boolean }
  | { state: "not_sent"; why: string }
  | { state: "uncertain"; looked: boolean }
  | { state: "sending" };

const ISSUES = "https://github.com/hivecommons/forager/issues";
const FORM_SUBTITLE =
  "Report a problem or suggest something. It goes to Forager's public issue list on GitHub.";
const REVIEW_SUBTITLE = "This is everything that will be sent. Change or remove anything you like.";
const FORM_HINT = "Nothing is sent yet. You see all of it first.";
// The pages that are not in the sidebar.
const OTHER_PAGES = ["Your relays", "Welcome", "What Forager will do", "Permissions"];
const ELSEWHERE = "Somewhere else";

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};
const input = (id: string) => byId<HTMLInputElement>(id);
const area = (id: string) => byId<HTMLTextAreaElement>(id);
const button = (id: string) => byId<HTMLButtonElement>(id);

let written: Written = blank();
let issues: OpenIssue[] = [];
let account: Account | null = null;
let outcome: Outcome | null = null;
// A press that the app is still answering. Every button waits for it.
let busy = false;

const keep = (): void => void invoke("keep_feedback", { page: written }).catch(() => {});

function renderSidebar(state: AppState | null): void {
  const kind = state ? sidebarKind(state, works(state)) : "disconnected";
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = state ? sidebarLabel(state) : "Not connected";
  byId("sidebar-hive").textContent = state ? sidebarName(state) : "";
}

function renderSimilar(): void {
  const found = similar(written.title, issues);
  const hint = found.length ? "Is it one of these? Then add to it instead." : "";
  // Set only when it changes: it is read out each time.
  if (byId("similar-hint").textContent !== hint) byId("similar-hint").textContent = hint;
  byId("similar-list").replaceChildren(
    ...found.map((issue) => {
      const link = document.createElement("a");
      link.href = `${ISSUES}/${issue.number}`;
      link.textContent = issue.title;
      const item = document.createElement("li");
      item.append(link, " · open");
      return item;
    }),
  );
}

function renderForm(): void {
  const kind = kindOf(written);
  for (const choice of document.querySelectorAll<HTMLElement>("[data-kind].btn")) {
    choice.setAttribute("aria-pressed", String(choice.dataset.kind === written.kind));
  }
  input("report-title").value = written.title;
  byId("design-row").hidden = written.kind !== "idea";
  input("design").checked = written.design;
  byId("page-row").hidden = kind !== "design";
  byId<HTMLSelectElement>("page").value = written.page;
  byId("first-label").textContent = QUESTIONS[kind][0];
  byId("second-label").textContent = QUESTIONS[kind][1];
  area("first").value = written.answers[kind][0];
  area("second").value = written.answers[kind][1];
  input("diagnostics").checked = written.diagnostics[written.kind];
  byId("names-row").hidden = !written.diagnostics[written.kind];
  input("names").checked = written.names;
  renderSimilar();
}

interface Banner {
  kind: "idle" | "paused" | "attention";
  title: string;
  detail: string;
  note?: string;
  link?: [string, string];
  browser?: boolean;
}

// What stands above the report, or in its place once it is sent.
function banner(): Banner | null {
  const design = kindOf(written) === "design";
  if (outcome?.state === "sent") {
    return {
      kind: "idle",
      title: "Sent. Thank you.",
      detail: `Your report is issue #${outcome.number}. GitHub tells you when someone answers.`,
      note: design
        ? "Have a sketch or a screenshot? Open the issue and drag it in."
        : "Have a picture? Open the issue and drag it in.",
      link: ["Open on GitHub", `${ISSUES}/${outcome.number}`],
    };
  }
  if (outcome?.state === "uncertain") {
    return {
      kind: "paused",
      title: "It may have been sent",
      detail: outcome.looked
        ? "GitHub's answer never came. The report is not in the issue list, so you can send it again."
        : "GitHub's answer never came, and the issue list cannot be read now. Check again before you send it a second time.",
      note: "Your text is still here.",
      link: ["Open the issue list", ISSUES],
    };
  }
  if (outcome?.state === "not_sent") {
    return {
      kind: "attention",
      title: "Not sent",
      detail: `${outcome.why} Your text is still here.`,
      browser: true,
    };
  }
  if (account && account.state !== "signed_in") {
    const out = account.state === "signed_out";
    return {
      kind: "attention",
      title: out ? "Forager is not signed in to GitHub" : "GitHub did not confirm the sign-in",
      detail: "Finish in the browser, where you are asked to sign in, or copy the report.",
      link: out ? ["Open setup checklist", "first-run.html"] : undefined,
      browser: true,
    };
  }
  return null;
}

// What the first button of Review does now.
function sendAction(): "check" | "look" | "send" {
  if (outcome?.state === "uncertain" && !outcome.looked) return "look";
  return account?.state === "signed_in" ? "send" : "check";
}

function render(): void {
  const sent = outcome?.state === "sent";
  const review = written.reviewing && !sent;
  byId("form").hidden = review || sent;
  byId("review").hidden = !review;
  byId("sent").hidden = !sent;
  byId("subtitle").textContent = review ? REVIEW_SUBTITLE : FORM_SUBTITLE;
  const shown = review || sent ? banner() : null;
  byId("outcome").hidden = shown === null;
  if (shown) {
    byId("outcome").dataset.kind = shown.kind;
    byId("outcome-icon").hidden = shown.kind !== "idle";
    byId("outcome-title").textContent = shown.title;
    byId("outcome-detail").textContent = shown.detail;
    byId("outcome-note").textContent = shown.note ?? "";
    const link = byId<HTMLAnchorElement>("outcome-link");
    link.hidden = !shown.link;
    link.textContent = shown.link?.[0] ?? "";
    link.href = shown.link?.[1] ?? "";
    link.classList.toggle("btn-primary", sent);
    byId("btn-browser").hidden = !shown.browser;
  }
  if (!review) return renderForm();
  input("review-title").value = written.title;
  area("text").value = written.report?.text ?? "";
  const login = account?.state === "signed_in" ? account.login : "";
  byId("public-note").hidden = login === "";
  byId("account").textContent = login;
  byId("design-note").hidden = kindOf(written) !== "design";
  const action = sendAction();
  const failed = outcome !== null && outcome.state !== "sending";
  button("btn-send").textContent =
    action === "look"
      ? "Check again"
      : failed || (account && action === "check")
        ? "Try again"
        : "Send";
}

// Move the focus to what is new, so that a screen reader reads it.
function focusNew(): void {
  const main = document.querySelector(".main");
  if (main) main.scrollTop = 0;
  byId(byId("outcome").hidden ? "title" : "outcome-title").focus();
}

// Do `work` for a press of a button, one at a time. Meanwhile `status` says
// `doing` and nothing can be changed.
async function press(status: string, doing: string, work: () => Promise<string>): Promise<void> {
  if (busy) return;
  busy = true;
  const buttons = document.querySelectorAll(".main .actions .btn, #btn-browser, .kinds .btn");
  const fields = [input("review-title"), area("text"), area("first"), area("second")];
  for (const each of buttons) each.setAttribute("aria-disabled", "true");
  for (const field of fields) field.readOnly = true;
  byId(status).textContent = doing;
  // A link an earlier press left, to a page it could not open, is gone with
  // what it answered.
  byId<HTMLAnchorElement>("review-browser-page").hidden = true;
  let said = "";
  try {
    said = await work();
  } catch (error) {
    said = errorText(error) ?? "That did not work. Your text is still here.";
  } finally {
    busy = false;
    for (const each of buttons) each.removeAttribute("aria-disabled");
    for (const field of fields) field.readOnly = false;
    byId(status).textContent = said;
  }
}

// Say what is missing under its field and go to the first one.
function complete(): boolean {
  const missing: [string, string, boolean][] = [
    ["report-title", "title-error", written.title.trim() === ""],
    ["page", "page-error", kindOf(written) === "design" && written.page === ""],
    ["first", "first-error", written.answers[kindOf(written)][0].trim() === ""],
  ];
  for (const [field, error, wrong] of missing) {
    byId(error).hidden = !wrong;
    if (wrong) {
      byId(field).setAttribute("aria-invalid", "true");
      byId(field).setAttribute("aria-describedby", error);
    }
  }
  const first = missing.find(([, , wrong]) => wrong);
  if (first) byId(first[0]).focus();
  return !first;
}

function review(): void {
  if (busy || !complete()) return;
  void press("form-status", "Preparing the report…", async () => {
    const draft = draftOf(written);
    const from = JSON.stringify(draft);
    if (written.report?.from === from) {
      // The same answers: the report stays as it was changed in Review.
      account = await invoke<Account>("feedback_account");
    } else {
      const made = await invoke<{ title: string; text: string; account: Account }>(
        "feedback_report",
        { title: written.title, draft },
      );
      account = made.account;
      written.title = made.title;
      written.report = { text: made.text, from };
    }
    if (outcome?.state !== "uncertain") outcome = null;
    written.reviewing = true;
    keep();
    render();
    focusNew();
    return FORM_HINT;
  });
}

function show(result: Outcome): void {
  outcome = result;
  render();
  focusNew();
  if (result.state === "sending") return void waitForAnswer();
  if (result.state === "sent") {
    // It is done with: the page starts empty the next time.
    void invoke("keep_feedback", { page: null }).catch(() => {});
  }
}

// The report was sent before this page opened, and its answer is not there yet.
async function waitForAnswer(): Promise<void> {
  await press("review-status", "Sending…", async () => {
    account ??= await invoke<Account>("feedback_account");
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, 500));
      const { outcome } = await invoke<{ outcome: Outcome | null }>("kept_feedback");
      if (outcome?.state === "sending") continue;
      if (outcome) show(outcome);
      return "";
    }
  });
}

function send(): void {
  const action = sendAction();
  if (action === "check") {
    void press("review-status", "Asking GitHub…", async () => {
      account = await invoke<Account>("feedback_account");
      render();
      focusNew();
      return "";
    });
    return;
  }
  if (action === "look") {
    void press("review-status", "Looking for your report…", async () => {
      show(await invoke<Outcome>("look_for_feedback"));
      return "";
    });
    return;
  }
  if (written.title.trim() === "") {
    byId("review-status").textContent = "Give it a title.";
    return input("review-title").focus();
  }
  void press("review-status", "Sending…", async () => {
    const message = {
      kind: kindOf(written),
      title: written.title,
      text: written.report?.text ?? "",
      account: account?.state === "signed_in" ? account.login : "",
    };
    show(await invoke<Outcome>("send_feedback", { message }));
    return "";
  });
}

const wholeText = (): string => `${written.title}\n\n${written.report?.text ?? ""}`;

// Copy `text`, or select the report where the clipboard cannot be written.
async function copy(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    area("text").focus();
    area("text").select();
    return false;
  }
}

// What finishing a report in the browser came to, as the server answers it.
// Without a browser the address of the issue page is part of the answer, for
// the page to link.
type FinishedInBrowser =
  | { opened: true; whole: boolean; address: null }
  | { opened: false; whole: boolean; address: string };

function finishInBrowser(): void {
  void press("review-status", "Opening the browser…", async () => {
    // Copied before it is known to be needed: a browser lets a page do it only
    // right after a press.
    const copied = await copy(written.report?.text ?? "");
    const outcome = await invoke<FinishedInBrowser>("finish_in_browser", {
      title: written.title,
      text: written.report?.text ?? "",
    });
    if (outcome.opened) {
      if (outcome.whole) return "Opened. Send the report there.";
      return copied
        ? "Opened. The report is too long to be filled in, so it is copied: paste it there."
        : "Opened. The report is too long to be filled in. It is selected: press Ctrl+C, then paste it there.";
    }
    // No browser was opened: the issue page is linked instead, and the report
    // is finished there as it would have been.
    const page = byId<HTMLAnchorElement>("review-browser-page");
    page.href = outcome.address;
    page.hidden = false;
    if (outcome.whole)
      return "The browser could not be opened. Send the report from the linked page.";
    return copied
      ? "The browser could not be opened. The report is copied: open the linked page and paste it there."
      : "The browser could not be opened. The report is selected: press Ctrl+C, open the linked page and paste it there.";
  });
}

function choosePages(): void {
  const names = [...document.querySelectorAll(".nav-list .sidebar-text")].map(
    (entry) => entry.textContent ?? "",
  );
  const options = [...names, ...OTHER_PAGES, ELSEWHERE].map((name) => new Option(name, name));
  byId<HTMLSelectElement>("page").append(new Option("Choose a page", ""), ...options);
}

// Take away the error `complete` put at `field`.
function correct(field: Element): void {
  byId(field.getAttribute("aria-describedby") ?? "").hidden = true;
  field.removeAttribute("aria-invalid");
  field.removeAttribute("aria-describedby");
}

function onChange(id: string, change: (field: HTMLInputElement) => void, again = false): void {
  const field = input(id);
  field.addEventListener("input", () => {
    change(field);
    if (field.hasAttribute("aria-invalid")) correct(field);
    keep();
    if (again) renderForm();
  });
}

function connect(): void {
  for (const choice of document.querySelectorAll<HTMLElement>("[data-kind].btn")) {
    choice.addEventListener("click", () => {
      if (busy) return;
      written.kind = choice.dataset.kind === "idea" ? "idea" : "problem";
      document.querySelectorAll("[aria-invalid]").forEach(correct);
      keep();
      renderForm();
    });
  }
  onChange("report-title", (field) => {
    written.title = field.value;
    renderSimilar();
  });
  onChange("review-title", (field) => (written.title = field.value));
  onChange("design", (field) => (written.design = field.checked), true);
  onChange("page", (field) => (written.page = field.value));
  onChange("first", (field) => (written.answers[kindOf(written)][0] = field.value));
  onChange("second", (field) => (written.answers[kindOf(written)][1] = field.value));
  onChange("diagnostics", (field) => (written.diagnostics[written.kind] = field.checked), true);
  onChange("names", (field) => (written.names = field.checked));
  onChange("text", (field) => {
    if (written.report) written.report.text = field.value;
  });
  button("btn-review").addEventListener("click", review);
  button("btn-send").addEventListener("click", send);
  button("btn-browser").addEventListener("click", finishInBrowser);
  button("btn-back").addEventListener("click", () => {
    if (busy) return;
    written.reviewing = false;
    if (outcome?.state !== "uncertain") outcome = null;
    byId("review-status").textContent = "";
    keep();
    render();
    focusNew();
  });
  button("btn-copy").addEventListener("click", () => {
    void press("review-status", "", async () =>
      (await copy(wholeText())) ? "Copied." : "The report is selected: press Ctrl+C to copy it.",
    );
  });
  button("btn-another").addEventListener("click", () => {
    written = blank();
    outcome = null;
    account = null;
    render();
    focusNew();
  });
}

document.addEventListener("DOMContentLoaded", async () => {
  choosePages();
  let told = false;
  const receive = (state: AppState | null): void => {
    told = true;
    renderSidebar(state);
  };
  void listen<AppState>("forager://state", receive);
  void listen<null>("forager://disconnected", () => receive(null));
  // The answer is older than anything told in the meantime.
  void invoke<AppState>("get_state")
    .catch(() => null)
    .then((now) => told || renderSidebar(now));

  const before = await invoke<{ page: Written | null; outcome: Outcome | null }>(
    "kept_feedback",
  ).catch(() => null);
  if (before?.page) written = before.page;
  outcome = before?.outcome ?? null;
  connect();
  render();
  if (outcome?.state === "sending") void waitForAnswer();
  else if (outcome?.state === "sent") show(outcome);
  if (written.reviewing && outcome?.state !== "sent") {
    await press("review-status", "Asking GitHub…", async () => {
      account = await invoke<Account>("feedback_account").catch((): Account => ({
        state: "unverified",
      }));
      render();
      return "";
    });
  }

  // Compared with the title here. Nothing typed is sent for it.
  issues = await invoke<OpenIssue[]>("open_issues").catch(() => []);
  renderSimilar();
});
