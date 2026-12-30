import { expect } from "@playwright/test";
import type { Locator, Page } from "@playwright/test";

// Checks that an open modal dialog keeps the keyboard inside it: Tab, and
// Shift+Tab after it, reach every control the dialog shows and never one of
// the page behind (#806).
export async function keepsTheKeyboard(page: Page, dialog: Locator): Promise<void> {
  const controls = dialog.locator("button:visible:enabled, input:visible:enabled");
  const count = await controls.count();
  expect(count, "how many controls the dialog shows").toBeGreaterThan(0);

  for (const key of ["Tab", "Shift+Tab"]) {
    const reached = new Set<number>();
    // Twice round, and the stop the browser may make between two rounds.
    for (let i = 0; i < 2 * (count + 1); i++) {
      await page.keyboard.press(key);
      const outside = await page.evaluate(() => {
        const el = document.activeElement;
        // Between two rounds the keyboard can be on no control at all.
        if (!el || el === document.body || el.closest("dialog[open]")) return null;
        return el.id || el.tagName;
      });
      expect(outside, `what ${key} reached outside the dialog`).toBeNull();
      reached.add(
        await controls.evaluateAll((all) => all.indexOf(document.activeElement as HTMLElement)),
      );
    }
    reached.delete(-1);
    expect(reached.size, `how many of the dialog's controls ${key} reached`).toBe(count);
  }
}
