// The warning before the first connection to a hive whose address is without
// encryption: on the Hives page, before Join and before Start.

export const HTTP_REMEMBERED = "Forager remembers this for this hive, until its address changes.";

// The warning, and the box that accepts it. `changed` is called when the box
// is ticked or cleared.
export function httpWarning(changed: () => void): { box: HTMLElement; tick: HTMLInputElement } {
  const box = document.createElement("div");
  box.className = "warning-box";
  const heading = document.createElement("h3");
  heading.textContent = "This connection is not encrypted";
  const text = document.createElement("p");
  const http = document.createElement("strong");
  http.textContent = "http://";
  text.append(
    "The address starts with ",
    http,
    ". Your sign-in for this hive, the tasks it sends and any temporary GitHub key for them can be read or changed by others on the way. That can be fine on your own network. On other networks, ask the hive's owner for an https:// address.",
  );
  const label = document.createElement("label");
  const tick = document.createElement("input");
  tick.type = "checkbox";
  tick.addEventListener("change", changed);
  label.append(tick, "I accept an unencrypted connection to this hive");
  box.append(heading, text, label);
  return { box, tick };
}
