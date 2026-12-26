// What the Feedback page writes down and asks.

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

// A stand-in that builds and does nothing, to see the tests fail.
export const similar = (_title: string, _issues: { number: number; title: string }[]) =>
  [] as { number: number; title: string }[];
