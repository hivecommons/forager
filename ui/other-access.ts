// Which AI tools Preferences has an address and a key for beside those of the
// default tool and of the chosen hive's own, and what each is for. Kept free of
// the DOM for tests.

import { TOOLS, keySaved, toolInfo, toolOf } from "./ai-tool.ts";
import type { AccessState } from "./ai-tool.ts";
import type { JoinedHive } from "./hive-choice.ts";
import { savedTool } from "./relays-model.ts";

/// What this reads of the service's state, whose `tool` is the default one.
export interface OtherAccessState extends AccessState {
  hive_tool?: string;
  /// The AI tool of each hive that has its own, by the hive's name.
  hive_tools?: Record<string, string>;
  /// The AI tool of a relay, where hivectl's own record does not say it.
  relay_tools?: Record<string, string>;
}

export interface OtherAccess {
  tool: string;
  /// Whose it is, in a sentence for each hive.
  uses: string;
}

const listed = (names: string[]): string =>
  names.length === 1
    ? `relay ${names[0]}`
    : `relays ${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;

/// The tools of the joined `hives` and of the relays added beside them, then
/// `asked`, the one a link to the page is for, whose relay may not be there yet,
/// then those with a saved key and those already `shown` that nothing uses.
/// `hives` is null while hivectl has not said which there are.
export function otherAccess(
  state: OtherAccessState,
  hives: JoinedHive[] | null,
  asked: string,
  shown: string[],
): OtherAccess[] {
  const uses = new Map<string, string[]>();
  const add = (tool: string, text: string) => uses.set(tool, [...(uses.get(tool) ?? []), text]);
  for (const hive of hives ?? []) {
    const own = state.hive_tools?.[hive.name];
    if (own !== undefined) add(own, `For the AI tool of the hive ${hive.name}.`);
    const relays = new Map<string, string[]>();
    for (const relay of hive.relays ?? []) {
      const tool = savedTool(relay, hive, state.relay_tools);
      if (tool !== undefined) relays.set(tool, [...(relays.get(tool) ?? []), relay]);
    }
    for (const [tool, names] of relays)
      add(tool, `For the ${listed(names)} of the hive ${hive.name}.`);
  }
  if (!uses.has(asked)) uses.set(asked, []);
  if (hives !== null)
    for (const { name: tool } of TOOLS)
      if (!uses.has(tool) && (shown.includes(tool) || keySaved({ ...state, tool })))
        add(tool, "No relay uses this now.");
  return [...uses]
    .filter(([tool]) => toolInfo(tool).access && ![toolOf(state), state.hive_tool].includes(tool))
    .map(([tool, texts]) => ({ tool, uses: texts.join(" ") }));
}
