// The top card for a hive opened from its page. Only its explicit actions
// can change the hive selection, agree to HTTP or start work.
//
// The choices on the card of a joined hive (AI tool, model, effort, limits and
// role) are kept in this page only, as a draft, until Start is pressed: then
// they are saved for that hive, once it is chosen, and the relay starts with
// them. "Back to ..." and leaving the page drop the draft, so that a link
// never saves anything by itself. The card asks the hive about the setup it
// shows, as the chosen hive's card does, and Start changes nothing while the
// hive does not accept it.
import {
  ASKING_RULES,
  cleanRole,
  EFFORT_LEVELS,
  foundNotes,
  hubOrigin,
  isWait,
  openWorkText,
  rulesSummary,
  savedToolText,
} from "./hive-choice.js";
import type { FoundHive, JoinedHive } from "./hive-choice.js";
import { linkedHive, linkedProfile } from "./linked-hive.js";
import { invoke } from "./commands.js";
import { onToolPick, showToolTiles, TILES } from "./tool-tiles.js";
import { effortInName, toolInfo } from "./ai-tool.js";
import { startsWith } from "./default-model.js";
import type { ModelEffort } from "./default-model.js";
import { fillList, HIVECTL_LIMITS, limitOptions, limitText } from "./limits.js";
import type { Limit, RelayLimits } from "./limits.js";
import {
  accessHub,
  byId,
  chip,
  isListed,
  joinParts,
  joinedHives,
  newTool,
  openHiveList,
  page,
  pushButton,
  render,
  renderSetup,
  say,
  showReason,
  start,
  textLine,
} from "./choose-hive.js";
import type { Answer } from "./choose-hive.js";

interface LinkedHiveSetup {
  tool: string;
  default_tool: string;
  model: { model: string; effort: string } | null;
  // The limits the hive has of its own. What is missing follows
  // `default_limits`, also when that changes later.
  limits: RelayLimits;
  // The defaults of Preferences, for what the hive has none of its own.
  // Missing from an older service.
  default_limits?: RelayLimits;
  role: string | null;
}

// What the card of a joined hive shows. `tool` is "" for the default tool;
// a limit is "" when the hive has none of its own, so it follows the default.
interface Choices {
  tool: string;
  model: string;
  effort: string;
  memory_gb: string;
  cpus: string;
  role: string;
}

let opened: FoundHive | null = null;
let linkedCardKey = "";
// The hive the card's choices are for, what was saved for it when the card
// was drawn, what the card shows now, and the hive's last answer about that.
let draft: {
  hive: string;
  setup: LinkedHiveSetup;
  saved: Choices;
  shown: Choices;
  rules: Answer | null;
  // The choice the hive was last asked about, so an answer for an earlier
  // one is dropped.
  asked: string;
  // Whether the hive's last answer is that it could not be asked, and a way
  // to ask it again.
  failed: boolean;
  retry: (() => void) | null;
  // Asks the hive now about what is typed, and the question being asked, if any.
  flush: (() => void) | null;
  pending: Promise<void> | null;
} | null = null;
// Counts the asks, so an answer for an earlier choice is dropped.
let rulesRequest = 0;
// The card's latest redraw, so an answer that arrives after a redraw still
// reaches the lines on the page.
let redraw: (() => void) | null = null;

export async function openLinkedHive(): Promise<void> {
  const hive = linkedHive(window.location.search);
  if (hive === null) return;
  try {
    opened = await invoke<FoundHive>("find_hive", { address: hive });
    renderSetup();
    const card = byId("linked-setup").hidden ? byId("setup") : byId("linked-setup");
    const title = card.querySelector<HTMLElement>("h2");
    if (title) {
      title.tabIndex = -1;
      title.focus();
    }
  } catch (err) {
    const note = byId("address-note");
    note.textContent = `The link did not lead to a hive: ${err}`;
    note.classList.add("text-danger");
    byId("address-note").scrollIntoView({ block: "center" });
  }
}

export function clearLinkedHive(): void {
  if (!opened) return;
  opened = null;
  linkedCardKey = "";
  draft = null;
  rulesRequest++;
  redraw = null;
  byId("linked-card").replaceChildren();
  byId("linked-note").textContent = "";
  const url = new URL(window.location.href);
  url.searchParams.delete("hive");
  history.replaceState(null, "", url);
}

function backToHives(): void {
  clearLinkedHive();
  renderSetup();
  const heading = byId(byId("setup").hidden ? "joined-heading" : "setup-heading");
  heading.tabIndex = -1;
  heading.focus();
}

const toolOfChoices = (choices: Choices, setup: LinkedHiveSetup): string =>
  choices.tool || setup.default_tool;

// What the card's choices still lack before Start, or null.
function missing(choices: Choices, setup: LinkedHiveSetup): string | null {
  const tool = toolOfChoices(choices, setup);
  if (toolInfo(tool).choosesModel || choices.model.trim() !== "") return null;
  return `Choose a model for ${TILES[tool]?.name ?? toolInfo(tool).label} first.`;
}

const NONE: ModelEffort = { model: "", effort: "" };

// What a start of the linked hive's own relay would use, from what the card
// shows: the model and effort the tool takes.
function startChoice(choices: Choices, setup: LinkedHiveSetup): ModelEffort {
  return startsWith(
    toolOfChoices(choices, setup),
    { model: choices.model, effort: choices.effort },
    NONE,
  );
}

// Why the hive's own relay cannot run the tool the card shows, or null when
// it can: hivectl has another tool saved for the hive, and that one wins. The
// tiles above offer the saved one.
const savedToolRefusal = (profile: JoinedHive | undefined, tool: string): string | null =>
  savedToolText(profile, tool);

// What stands between the choices on the card and Start, or null: what they
// lack, a saved tool that is not the one shown, or the hive's refusal of the
// setup they make. `rules` is null while the hive is being asked.
function refused(
  choices: Choices,
  setup: LinkedHiveSetup,
  profile: JoinedHive | undefined,
  rules: Answer | null,
): string | null {
  const lacks = missing(choices, setup);
  if (lacks !== null) return lacks;
  const another = savedToolRefusal(profile, toolOfChoices(choices, setup));
  if (another !== null) return another;
  if (rules === null) return ASKING_RULES;
  return rules.can_start ? null : (rules.why ?? "This hive does not accept this setup.");
}

function savedChoices(setup: LinkedHiveSetup): Choices {
  const limit = (value: number | undefined) => (value === undefined ? "" : String(value));
  return {
    tool: setup.tool === setup.default_tool ? "" : setup.tool,
    model: setup.model?.model ?? "",
    effort: setup.model?.effort ?? "",
    memory_gb: limit(setup.limits.memory_gb),
    cpus: limit(setup.limits.cpus),
    role: setup.role ?? "",
  };
}

// A labelled control for the card, with an id of its own.
function labelled(text: string, control: HTMLElement, select = false): HTMLElement {
  const field = document.createElement("div");
  field.className = "labelled";
  const label = Object.assign(document.createElement("label"), { textContent: text });
  label.htmlFor = control.id;
  let shown = control;
  if (select) {
    shown = Object.assign(document.createElement("span"), { className: "select" });
    shown.append(control);
  }
  field.append(label, shown);
  return field;
}

function textBox(id: string): HTMLInputElement {
  const box = Object.assign(document.createElement("input"), {
    className: "field",
    id,
    autocomplete: "off",
    spellcheck: false,
  });
  box.setAttribute("autocapitalize", "none");
  return box;
}

// What the choices mean, in the words of the chosen hive's card: copies of its
// texts, so that the two cards say the same. They stand under the buttons, so
// that Start stays in view in a low window.
function choicesHelp(): HTMLElement[] {
  const copy = (id: string): HTMLElement => {
    const made = byId(id).cloneNode(true) as HTMLElement;
    made.id = `linked-${id}`;
    return made;
  };
  const texts = document.createElement("div");
  texts.className = "choice";
  texts.append(copy("limits-hint"), copy("role-hint"));
  return [texts, copy("relays-hint")];
}

// The card's AI tool, model, effort, limits and role, ready to change, in
// `target`, and what the hive says to them in `answer`, beside the buttons.
// What is changed is kept in `draft` until Start.
async function showLinkedChoices(
  target: HTMLElement,
  answer: HTMLElement,
  name: string,
  profile: JoinedHive | undefined,
): Promise<void> {
  if (draft?.hive !== name) {
    const setup = await invoke<LinkedHiveSetup>("linked_hive_setup", { hive: name }).catch(
      () => null,
    );
    if (!setup || !target.isConnected) return;
    const choices = savedChoices(setup);
    draft = {
      hive: name,
      setup,
      saved: choices,
      shown: { ...choices },
      rules: null,
      asked: "",
      failed: false,
      retry: null,
      flush: null,
      pending: null,
    };
  }
  if (!target.isConnected) return;
  const card = draft;
  const { setup, shown } = card;
  const saved = profile?.own_tools;

  const toolLabel = Object.assign(document.createElement("span"), {
    className: "label",
    id: "linked-tool-label",
    textContent: "AI tool",
  });
  const tiles = document.createElement("div");
  tiles.className = "tool-tiles";
  tiles.id = "linked-tool";
  tiles.setAttribute("role", "radiogroup");
  tiles.setAttribute("aria-labelledby", "linked-tool-label");
  const toolField = document.createElement("div");
  toolField.className = "labelled tool-choice";
  toolField.append(toolLabel, tiles);

  const model = textBox("linked-model");
  const models = Object.assign(document.createElement("datalist"), { id: "linked-models" });
  model.setAttribute("list", models.id);
  model.setAttribute("aria-describedby", "linked-why");
  const effort = Object.assign(document.createElement("select"), { id: "linked-effort" });
  const memory = Object.assign(document.createElement("select"), { id: "linked-memory" });
  const cpus = Object.assign(document.createElement("select"), { id: "linked-cpus" });
  const role = textBox("linked-role");
  memory.setAttribute("aria-describedby", "linked-limits-hint");
  cpus.setAttribute("aria-describedby", "linked-limits-hint");
  role.setAttribute("aria-describedby", "linked-role-hint");
  const why = textLine("", "hint card-hint text-danger");
  why.id = "linked-why";
  const accepted = textLine("", "hint card-hint");
  accepted.id = "linked-rules";

  const fillLimit = (select: HTMLSelectElement, limit: Limit, value: string) => {
    const kept = value === "" ? [] : [Number(value)];
    fillList(select, [
      ["", `Default (${limitText(limit, setup.default_limits?.[limit] ?? HIVECTL_LIMITS[limit])})`],
      ...limitOptions(limit, null, kept).map((n): [string, string] => [
        String(n),
        limitText(limit, n),
      ]),
    ]);
    select.value = value;
  };
  fillLimit(memory, "memory_gb", shown.memory_gb);
  fillLimit(cpus, "cpus", shown.cpus);
  role.value = shown.role;

  // Ask the hive about the setup the card shows, as the chosen hive's card
  // does, so that Start changes nothing the hive does not accept. An answer
  // for an earlier choice, or for a card that has gone, is dropped.
  const askRules = (again = false) => {
    const choice = startChoice(shown, setup);
    const tool = toolOfChoices(shown, setup);
    const ask = JSON.stringify({ ...choice, tool });
    if (draft !== card || (!again && ask === card.asked)) return;
    card.asked = ask;
    card.rules = null;
    card.failed = false;
    const request = ++rulesRequest;
    let failed = false;
    const asking = invoke<Answer>("check_hive_rules", {
      hive: name,
      model: choice.model,
      effort: choice.effort,
      tool,
    })
      .catch((err): Answer => {
        failed = true;
        return {
          can_start: false,
          why: `Could not check the hive's rules: ${err}`,
          accepted_models: [],
          min_effort: null,
          again: "ready",
        };
      })
      .then((answer) => {
        if (request !== rulesRequest || draft !== card) return;
        card.rules = answer;
        card.failed = failed;
        if (card.pending === asking) card.pending = null;
        redraw?.();
      });
    card.pending = asking;
    if (again) redraw?.();
  };
  card.retry = () => askRules(true);
  // A typed model is asked about once the typing pauses or ends.
  let settle: ReturnType<typeof setTimeout> | undefined;
  const askNow = () => {
    clearTimeout(settle);
    settle = undefined;
    askRules();
    redraw?.();
  };
  card.flush = askNow;
  const tryAgain = Object.assign(document.createElement("button"), {
    type: "button",
    className: "btn",
    id: "linked-rules-again",
    textContent: "Try again",
    hidden: true,
  });
  tryAgain.addEventListener("click", () => {
    card.retry?.();
    tryAgain.focus();
  });

  // Draw what depends on the tool: its tile, its models and its effort.
  let modelsFor = "";
  const update = (ask = true) => {
    const tool = toolOfChoices(shown, setup);
    showToolTiles(tiles, {
      chosen: shown.tool,
      defaultTool: setup.default_tool,
      locked: false,
      saved,
    });
    const { choosesModel, ownEffort } = toolInfo(tool);
    model.disabled = Boolean(choosesModel);
    model.placeholder = choosesModel ? "Chosen by the AI tool" : "Choose a model";
    if (model.value !== shown.model) model.value = shown.model;
    if (modelsFor !== tool) {
      modelsFor = tool;
      models.replaceChildren();
      if (!choosesModel)
        void invoke<string[]>("tool_models", { tool })
          .catch(() => [] as string[])
          .then((names) => {
            if (modelsFor !== tool) return;
            models.replaceChildren(
              ...names.map((value) => Object.assign(document.createElement("option"), { value })),
            );
          });
    }
    const named = effortInName(tool, shown.model);
    const keeps = Boolean(choosesModel || ownEffort) || named !== null;
    fillList(
      effort,
      keeps
        ? [["", named ?? "Chosen by the AI tool"]]
        : [["", "Default"], ...EFFORT_LEVELS.map((level): [string, string] => [level, level])],
    );
    effort.disabled = keeps;
    effort.value = keeps ? "" : shown.effort;
    // The help names only what there is to choose for this tool.
    for (const part of document.querySelectorAll<HTMLElement>("#linked-limits-hint span"))
      part.hidden = Boolean(choosesModel || ("effort" in part.dataset && ownEffort));
    if (ask) askRules();
    tryAgain.hidden = !card.failed;
    const another = savedToolRefusal(profile, tool);
    showReason(why, refused(shown, setup, profile, card.rules) ?? "");
    // What the hive accepts is of no use for a tool that cannot run here.
    accepted.textContent =
      another === null && card.rules !== null ? rulesSummary(card.rules, false, tool) : "";
  };
  redraw = update;
  onToolPick(tiles, (tool) => {
    shown.tool = tool;
    // A model chosen for another tool is not one for this one.
    const back = tool === draft?.saved.tool;
    shown.model = back ? draft!.saved.model : "";
    shown.effort = back ? draft!.saved.effort : "";
    update();
  });
  model.addEventListener("input", () => {
    shown.model = model.value;
    // The answer for the name before this letter no longer stands.
    card.asked = "";
    card.rules = null;
    card.failed = false;
    clearTimeout(settle);
    settle = setTimeout(askNow, 400);
    update(false);
  });
  model.addEventListener("change", askNow);
  effort.addEventListener("change", () => {
    shown.effort = effort.value;
    update();
  });
  memory.addEventListener("change", () => (shown.memory_gb = memory.value));
  cpus.addEventListener("change", () => (shown.cpus = cpus.value));
  role.addEventListener("input", () => (shown.role = role.value));
  update();

  const row = document.createElement("div");
  row.className = "field-row";
  row.append(
    labelled("Model", model),
    models,
    labelled("Effort", effort, true),
    labelled("Memory limit", memory, true),
    labelled("CPU limit", cpus, true),
    labelled("Agent role (optional)", role),
  );
  const choice = document.createElement("div");
  choice.className = "choice";
  choice.append(toolField, row);
  target.replaceChildren(choice);
  const texts = document.createElement("div");
  texts.className = "foot-texts";
  texts.append(why, accepted);
  answer.replaceChildren(texts, tryAgain);
}

// Save what the card shows for `hive`, which is now the chosen hive, where it
// differs from what was saved. Says why it could not, or null.
async function keepChoices(hive: string, saved: Choices, shown: Choices): Promise<string | null> {
  const limit = (value: string) => (value === "" ? undefined : Number(value));
  try {
    if (shown.tool !== saved.tool)
      page.state = await invoke("set_tool", { hive, tool: shown.tool });
    if (shown.tool !== saved.tool || shown.model !== saved.model || shown.effort !== saved.effort)
      page.state = await invoke("set_relay_model", {
        hive,
        model: shown.model.trim(),
        effort: shown.effort,
      });
    if (shown.memory_gb !== saved.memory_gb || shown.cpus !== saved.cpus)
      page.state = await invoke("set_limits", {
        hive,
        limits: { memory_gb: limit(shown.memory_gb), cpus: limit(shown.cpus) },
      });
    if (cleanRole(shown.role) !== cleanRole(saved.role))
      page.state = await invoke("set_relay_role", { role: cleanRole(shown.role) });
  } catch (err) {
    return `Could not save your choices for ${hive}, so nothing was started: ${err}`;
  }
  render();
  await newTool();
  return null;
}

// The hive a running relay works for.
function workingFor(): string | null {
  const own = page.state?.relay && page.state.relay.status !== "stopped";
  const chosen = page.state?.hive?.hive_name ?? null;
  if (own || page.state?.starting || page.starting) return chosen;
  const named = page.state?.relays?.find(({ relay }) => relay && relay.status !== "stopped");
  const hive = joinedHives().find(({ relays }) => named && relays?.includes(named.name));
  return hive?.name ?? chosen;
}

// True when the linked hive needs its own card before the regular controls.
export function renderLinkedHive(): boolean {
  const section = byId("linked-setup");
  const chosen = page.state?.hive;
  const found = opened;
  const back = byId("linked-back");
  const badge = byId("chosen-badge");
  if (!found) {
    section.hidden = true;
    badge.textContent = "Chosen";
    if (back.firstChild) back.replaceChildren();
    return false;
  }

  const profile = linkedProfile(joinedHives(), found.address, chosen?.hive_name);
  const name = profile?.name ?? found.name;
  const backLabel = chosen ? `Back to ${chosen.hive_name}` : "Back to Hives";
  if (
    found.joined &&
    name === chosen?.hive_name &&
    hubOrigin(chosen.hub_url) === hubOrigin(found.address)
  ) {
    // Its own card has nothing to go back to.
    section.hidden = true;
    badge.textContent = "Opened from its page";
    if (back.firstChild) back.replaceChildren();
    return false;
  }

  section.hidden = false;
  const running = Boolean(
    page.state?.starting ||
    page.starting ||
    (page.state?.relay && page.state.relay.status !== "stopped") ||
    page.state?.relays?.some(({ relay }) => relay && relay.status !== "stopped"),
  );
  const request = found.joined ? null : accessHub(found.address);
  const key = JSON.stringify([found, name, backLabel, running, request]);
  if (key === linkedCardKey) return true;
  linkedCardKey = key;
  const card = document.createElement("div");
  card.className = "card";
  const header = document.createElement("div");
  header.className = "card-header";
  header.append(
    textLine(name, "card-title"),
    chip("Opened from its page"),
    textLine(openWorkText(found.open_work), "card-meta"),
  );
  card.append(header);
  // The hive's own words name one that is joined; any other is told by its
  // address too.
  if (!found.joined || !found.description) card.append(textLine(found.shown, "card-text"));
  const choices = document.createElement("div");
  const said = document.createElement("div");
  said.className = "foot-said";
  let showsChoices = false;
  if (found.description) card.append(textLine(found.description, "card-text"));
  if (running) {
    const status = Object.assign(document.createElement("a"), {
      className: "btn",
      href: "simple-view.html",
      textContent: "Go to Status",
    });
    const other = workingFor();
    const works = other ? `Forager is working for ${other}` : "a relay is working";
    const foot = document.createElement("div");
    foot.className = "card-foot";
    foot.append(pushButton(backLabel, "", backToHives), status);
    card.append(
      textLine(
        `You came from this hive's page, but ${works} and goes on with it. To work for ${name}, stop contributing first, on the Status page.`,
        "card-text",
      ),
      foot,
    );
  } else if (request) {
    card.append(
      textLine("This hive asks you to request access before joining.", "card-text"),
      pushButton("Request access in the browser", "btn-primary", () => void openHiveList(request)),
      pushButton(backLabel, "", backToHives),
    );
  } else {
    if (found.joined && chosen) {
      card.append(
        textLine(
          `You came from this hive's page. Forager works for it once you press Start. Until then, your chosen hive stays ${chosen.hive_name}.`,
          "card-text",
        ),
      );
    }
    showsChoices = found.joined;
    // What the card shows when Start is pressed, before the join redraws it.
    let pressed: { saved: Choices; shown: Choices } | null = null;
    let waiting = false;
    if (found.joined) card.append(choices);
    if (!found.joined) {
      card.append(
        ...foundNotes(found, isListed(found.address)).map((text) => textLine(text, "card-text")),
      );
    }
    const parts = joinParts({
      name,
      address: profile?.hub ?? found.address,
      asks: found.http && (!found.accepted || name !== found.name),
      label: found.joined ? "Start" : "Join",
      note: (text, failed = false) => {
        byId("linked-note").textContent = text;
        byId("linked-note").classList.toggle("text-danger", failed && !isWait(text));
      },
      cancel: backToHives,
      cancelLabel: backLabel,
      done: () => {},
      // Start says what the card still lacks or the hive refuses, and then
      // nothing is chosen, saved or started.
      check: found.joined
        ? async () => {
            const now = draft?.hive === name ? draft : null;
            pressed = null;
            if (!now) return null;
            const early =
              missing(now.shown, now.setup) ??
              savedToolRefusal(profile, toolOfChoices(now.shown, now.setup));
            if (early !== null) return early;
            if (waiting) return ASKING_RULES;
            const before = JSON.stringify(now.shown);
            // A press while the hive is being asked, or before the typed
            // model was asked about, waits for the answer, and a failed
            // answer is asked again. Then Start goes on or says why not.
            waiting = true;
            try {
              if (now.failed) now.retry?.();
              else now.flush?.();
              const note = byId("linked-note");
              while (draft === now && now.pending) {
                showReason(note, ASKING_RULES);
                await now.pending;
              }
            } finally {
              waiting = false;
            }
            if (draft !== now)
              return "The card changed while the hive was asked. Press Start again.";
            if (JSON.stringify(now.shown) !== before)
              return "Your choices changed while the hive was asked, so nothing was started. Press Start again.";
            pressed = { saved: now.saved, shown: { ...now.shown } };
            return refused(now.shown, now.setup, profile, now.rules);
          }
        : undefined,
      ready: found.joined
        ? async () => {
            const selected = page.state?.hive;
            if (
              selected?.hive_name !== name ||
              hubOrigin(selected.hub_url) !== hubOrigin(found.address)
            )
              return;
            if (pressed) {
              const failed = await keepChoices(name, pressed.saved, pressed.shown);
              if (failed !== null) return say(failed);
            }
            const go = byId<HTMLButtonElement>("btn-start");
            // The chosen hive's card says what is missing, as for any hive.
            if (go.disabled) byId("start-why").scrollIntoView({ block: "nearest" });
            else await start();
          }
        : undefined,
    });
    if (showsChoices) parts.at(-1)!.prepend(said);
    card.append(...parts);
  }
  if (showsChoices) card.append(...choicesHelp());
  byId("linked-card").replaceChildren(card);
  // Once the card is on the page: a draft that is kept is drawn at once.
  if (showsChoices) void showLinkedChoices(choices, said, name, profile);
  return true;
}
