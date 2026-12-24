import type { Page } from "@playwright/test";

// Types a model that is not in the Model list on "Choose a hive", in the box
// that "Another model…" reveals, and leaves the box, which has the hive's
// rules checked.
export async function typeModel(page: Page, name: string): Promise<void> {
  await page.getByLabel("Model", { exact: true }).selectOption("Another model…");
  const box = page.getByLabel("Model name");
  await box.fill(name);
  await box.blur();
}
