// The card of the Status page for the relays that ran until a restart and have
// not started again, while another relay runs. Without one that runs the page
// says it in its banner.

import { knownNames, shownName } from "./relay-copies.ts";
import type { AllState } from "./several-relays.ts";

const list = (names: string[]): string =>
  names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;

/// The words of the card, or null when there is nothing to offer.
export function notStartedText(state: AllState | null): { title: string; detail: string } | null {
  const known = knownNames(state?.hive?.hive_name);
  const missing = (state?.not_started_again ?? []).map((name) => shownName(name, known));
  if (missing.length === 0) return null;
  const run = (state?.relays ?? []).filter((row) => row.relay && row.relay.status !== "stopped");
  const goOn =
    run.length === 0
      ? ""
      : run.length === 1
        ? ` ${shownName(run[0]!.name, known)} keeps going either way.`
        : " The other relays keep going either way.";
  return missing.length === 1
    ? { title: `${missing[0]} has not started again`, detail: `It ran until the restart.${goOn}` }
    : {
        title: `${missing.length} relays have not started again`,
        detail: `${list(missing)} ran until the restart.${goOn}`,
      };
}

/// Put the card in `place`. Returns what shows `state` in it; null takes it away.
/// `wait` says that a relay starts now, and the service starts one at a time.
/// `after` gets the keyboard focus when the card goes while it has the focus.
export function notStartedCard(
  place: HTMLElement,
  startAgain: () => void,
  dismiss: () => void,
  after: () => HTMLElement,
): (state: AllState | null, wait: boolean) => void {
  const card = document.createElement("section");
  card.className = "card status-banner";
  card.setAttribute("aria-labelledby", "not-started-title");
  card.innerHTML = `
    <div class="status-banner-text">
      <h2 class="status-banner-title" id="not-started-title"></h2>
      <p class="status-banner-detail"></p>
    </div>
    <div class="status-banner-actions">
      <button class="btn btn-medium btn-primary" type="button">Start again</button>
      <button class="btn btn-medium" type="button">Dismiss</button>
    </div>`;
  const title = card.querySelector("h2")!;
  const detail = card.querySelector("p")!;
  const [again, away] = card.querySelectorAll("button");
  // Says once, for screen readers, what the card is about.
  const said = document.createElement("p");
  said.className = "visually-hidden";
  said.setAttribute("aria-live", "polite");
  place.replaceChildren(said);
  again!.addEventListener("click", () => {
    if (again!.getAttribute("aria-disabled") !== "true") startAgain();
  });
  away!.addEventListener("click", dismiss);

  return (state, wait) => {
    const text = notStartedText(state);
    // Not `disabled`, which would lose the keyboard focus.
    again!.setAttribute("aria-disabled", String(wait));
    const next = text ? `${text.title}. ${text.detail}` : "";
    if (said.textContent !== next) said.textContent = next;
    if (text) {
      title.textContent = text.title;
      detail.textContent = text.detail;
      if (!card.isConnected) place.prepend(card);
      return;
    }
    const focused = card.contains(document.activeElement);
    card.remove();
    if (focused) after().focus();
  };
}
