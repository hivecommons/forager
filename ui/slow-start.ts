// The card a page shows while a relay start takes longer than usual: what it
// waits for, for how long, and Cancel. A relay runs in a container, whose
// image is downloaded first. The card has a bar when hivectl says how much of
// it is done; an older hivectl does not.

import { knownNames, shownName } from "./relay-copies.ts";
import type { SlowStart } from "./relay-status.ts";
import { formatElapsed, ownRelayStarts } from "./simple-view-model.ts";
import { invoke } from "./commands.ts";

const DOWNLOADING =
  "Each task runs in a container, and its files are being downloaded. The first time that is about 2 GB, which can take many minutes. Later starts only download what changed.";
const UNPACKING = "Everything is downloaded. It is now being unpacked, which can take a minute.";
const STARTING = "The relay is still starting. This can take a minute or more.";

const timeText = (start: SlowStart): string => {
  const time = `Time so far: ${formatElapsed(Date.now() / 1000 - start.since)}.`;
  return start.downloading && !start.pull ? `${time} How much is left is not known.` : time;
};

const detailText = (start: SlowStart): string => {
  if (!start.downloading) return STARTING;
  return start.pull && start.pull.done >= start.pull.total ? UNPACKING : DOWNLOADING;
};

/// How much is downloaded, such as "0.9 of 2.1 GB".
export const pullText = ({ done, total }: { done: number; total: number }): string => {
  const [unit, size, digits] = total >= 1e9 ? ["GB", 1e9, 1] : ["MB", 1e6, 0];
  // Rounded down, so that it never says all of it too early.
  const all = (total / size).toFixed(digits);
  const part = Math.floor((done / size) * 10 ** digits) / 10 ** digits;
  return `${done >= total ? all : part.toFixed(digits)} of ${all} ${unit}`;
};

/// The part of the service's state the card reads.
interface StartingState {
  hive?: { hive_name: string } | null;
  starting?: SlowStart | null;
}

// The hive's own relay needs no name; another one has it.
const titleText = (state: StartingState, start: SlowStart): string => {
  const known = knownNames(state.hive?.hive_name);
  const relay = ownRelayStarts(state) ? "the relay" : `the relay ${shownName(start.relay, known)}`;
  return start.downloading ? `Downloading what ${relay} needs` : `Starting ${relay}`;
};

/// Put the card in the element with the id "slow-start". Returns what shows a
/// state's relay start in it. `after` gets the keyboard focus when the card
/// goes while it has the focus.
export function slowStartCard(after: () => HTMLElement): (state: StartingState | null) => void {
  const place = document.getElementById("slow-start") as HTMLElement;
  const card = document.createElement("section");
  card.className = "card status-banner";
  card.dataset.kind = "working";
  card.setAttribute("aria-labelledby", "slow-start-title");
  card.innerHTML = `
    <span class="status-banner-icon" aria-hidden="true"><span class="busy-ring"></span></span>
    <div class="status-banner-text">
      <h2 class="status-banner-title" id="slow-start-title"></h2>
      <p class="status-banner-detail" id="slow-start-detail"></p>
      <div class="pull" id="slow-start-pull" hidden>
        <progress aria-label="Downloaded"></progress>
        <p class="pull-text"><span></span><span></span></p>
      </div>
      <p class="status-banner-note" id="slow-start-time"></p>
      <p class="hint text-danger" id="slow-start-error" role="alert"></p>
    </div>
    <div class="status-banner-actions">
      <button class="btn btn-medium" id="slow-start-cancel" type="button">Cancel</button>
    </div>`;
  // Says what is going on once, for screen readers; not the time.
  const said = document.createElement("p");
  said.className = "visually-hidden";
  said.setAttribute("aria-live", "polite");
  place.replaceChildren(said);

  const part = (name: string): HTMLElement =>
    card.querySelector(`#slow-start-${name}`) as HTMLElement;
  const cancel = part("cancel") as HTMLButtonElement;
  let shown: SlowStart | null = null;

  const setCancel = (cancelling: boolean): void => {
    cancel.textContent = cancelling ? "Cancelling…" : "Cancel";
    cancel.setAttribute("aria-disabled", String(cancelling));
  };
  const showTime = (): void => {
    if (shown) part("time").textContent = timeText(shown);
  };
  setInterval(showTime, 15_000);
  const showPull = (): void => {
    const pull = shown?.downloading ? shown.pull : null;
    part("pull").hidden = !pull;
    if (!pull) return;
    const bar = part("pull").querySelector("progress") as HTMLProgressElement;
    bar.max = pull.total;
    bar.value = pull.done;
    const [size, percent] = part("pull").querySelectorAll("span");
    size!.textContent = pullText(pull);
    percent!.textContent = `${Math.floor((100 * pull.done) / pull.total)}%`;
  };

  cancel.addEventListener("click", async () => {
    if (!shown || cancel.getAttribute("aria-disabled") === "true") return;
    setCancel(true);
    part("error").textContent = "";
    try {
      await invoke("quit", { finishFirst: false, relay: shown.relay });
    } catch (err) {
      // The start can be over before the answer comes: the page then says why the
      // relay did not stop, and the next card must not say it.
      if (card.isConnected) part("error").textContent = `Could not cancel: ${err}`;
    }
    setCancel(false);
  });

  return (state) => {
    const start = state?.starting ?? null;
    const title = state && start ? titleText(state, start) : "";
    const detail = start ? detailText(start) : "";
    if (start && !card.isConnected) place.prepend(card);
    if (!start) {
      const focused = card.contains(document.activeElement);
      card.remove();
      if (focused) after().focus();
      part("error").textContent = "";
    }
    shown = start;
    showTime();
    showPull();
    if (part("title").textContent === title && part("detail").textContent === detail) return;
    part("title").textContent = title;
    part("detail").textContent = detail;
    said.textContent = start ? `${title}. ${detail}` : "";
  };
}
