export const PAGES: ReadonlyArray<{ readonly name: string; readonly label: string }>;

export function renderMarkdown(markdown: string, page: string): { title: string; html: string };

export function renderHelpPage(markdown: string, page: string): string;
