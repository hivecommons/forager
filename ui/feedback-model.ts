// What the Feedback page writes down and how it compares titles. No page and
// no app is needed here, so `npm test` covers it.

export type Kind = "problem" | "idea" | "design";

// What is being written. The app keeps it while another page is open.
export interface Written {
  kind: "problem" | "idea";
  // Whether the idea is about how Forager looks.
  design: boolean;
  title: string;
  page: string;
  answers: Record<Kind, [string, string]>;
  diagnostics: { problem: boolean; idea: boolean };
  names: boolean;
  // The report in Review, once there is one, and the answers it was made of.
  report: { text: string; from: string } | null;
  reviewing: boolean;
}

export const blank = (): Written => ({
  kind: "problem",
  design: false,
  title: "",
  page: "",
  answers: { problem: ["", ""], idea: ["", ""], design: ["", ""] },
  diagnostics: { problem: true, idea: false },
  names: false,
  report: null,
  reviewing: false,
});

export const kindOf = (written: Written): Kind =>
  written.kind === "idea" && written.design ? "design" : written.kind;

export const QUESTIONS: Record<Kind, [string, string]> = {
  problem: ["What happened?", "What did you expect?"],
  idea: ["What would you like?", "What would it help you do?"],
  design: ["What is hard to see, find or use there?", "What would you like instead?"],
};

// The answers as `feedback_report` takes them.
export function draftOf(written: Written) {
  const kind = kindOf(written);
  const [first, second] = written.answers[kind];
  return {
    kind,
    first,
    second,
    page: kind === "design" ? written.page : "",
    diagnostics: written.diagnostics[written.kind],
    names: written.names,
  };
}

export interface OpenIssue {
  number: number;
  title: string;
}

// Words that say nothing about what a report is about.
const COMMON = new Set(
  (
    "the and for with that this from when then than not does doesn cannot can could should would " +
    "will was were are has have had its after before into still only also but forager show shows " +
    "feat fix bug docs chore test"
  ).split(" "),
);

// The words of a title, without the endings that make one word look like two.
function words(title: string): Set<string> {
  const found = title.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? [];
  return new Set(
    found
      .filter((word) => word.length > 2 && !COMMON.has(word))
      .map((word) =>
        word.length > 4 ? word.replace(/(?:ing|ed|es|s)$/, "").replace(/(.)\1$/, "$1") : word,
      ),
  );
}

/// The open issues whose titles are most like `title`, at most three: they
/// have two of its words, or the only one it has.
export function similar(title: string, issues: OpenIssue[]): OpenIssue[] {
  const typed = words(title);
  if (typed.size === 0) return [];
  return issues
    .map((issue) => {
      const theirs = words(issue.title);
      const shared = [...typed].filter((word) => theirs.has(word)).length;
      return { issue, shared, share: shared / (typed.size + theirs.size - shared) };
    })
    .filter(({ shared }) => shared >= Math.min(2, typed.size))
    .sort((a, b) => b.share - a.share || b.issue.number - a.issue.number)
    .slice(0, 3)
    .map(({ issue }) => issue);
}
