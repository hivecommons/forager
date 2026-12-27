import { test, expect } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

test.describe("Accessibility Gate Prototype", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/prototype/a11y-gate.html");
    // While a colour or the dialog fades, axe measures text blended with what is
    // behind it and reports bogus color-contrast ratios. So nothing fades here.
    await page.addStyleTag({ content: "* { transition: none !important; }" });
  });

  test("has no accessibility violations on initial load", async ({ page }) => {
    const accessibilityScanResults = await new AxeBuilder({ page }).analyze();
    expect(accessibilityScanResults.violations).toEqual([]);
  });

  test("has no accessibility violations after starting contribution", async ({ page }) => {
    await page.click("#start-btn");
    await expect(page.locator("#status-line")).toHaveText(/running/i);
    const accessibilityScanResults = await new AxeBuilder({ page }).analyze();
    expect(accessibilityScanResults.violations).toEqual([]);
  });

  test("has no accessibility violations after pausing", async ({ page }) => {
    await page.click("#start-btn");
    await page.click("#pause-btn");
    await expect(page.locator("#status-line")).toHaveText(/paused/i);
    const accessibilityScanResults = await new AxeBuilder({ page }).analyze();
    expect(accessibilityScanResults.violations).toEqual([]);
  });

  test("has no accessibility violations with dialog open", async ({ page }) => {
    await page.click("#open-dialog-btn");
    await expect(page.locator(".dialog-overlay")).toBeVisible();
    // The open dialog is shown in full, not half faded, before axe measures it.
    await expect(page.locator(".dialog-overlay")).toHaveCSS("opacity", "1");
    const accessibilityScanResults = await new AxeBuilder({ page }).analyze();
    expect(accessibilityScanResults.violations).toEqual([]);
  });

  test("has no accessibility violations after stopping", async ({ page }) => {
    await page.click("#start-btn");
    await page.click("#stop-btn");
    await expect(page.locator("#status-line")).toHaveText(/ready/i);
    const accessibilityScanResults = await new AxeBuilder({ page }).analyze();
    expect(accessibilityScanResults.violations).toEqual([]);
  });

  test("fails on unlabelled control", async ({ page }) => {
    // Inject an unlabelled button (no accessible name) to verify the test catches it
    await page.evaluate(() => {
      const btn = document.createElement("button");
      btn.id = "unlabelled-btn";
      // No text content, no aria-label, no aria-labelledby - this should trigger button-name violation
      document.body.appendChild(btn);
    });

    const accessibilityScanResults = await new AxeBuilder({ page }).analyze();
    const unlabelledViolations = accessibilityScanResults.violations.filter(
      (v) => v.id === "button-name",
    );
    expect(unlabelledViolations.length).toBeGreaterThan(0);
  });

  test("keyboard navigation works", async ({ page }) => {
    // Tab through all controls (pause-btn is disabled initially, so it's skipped)
    await page.keyboard.press("Tab");
    await expect(page.locator("#start-btn")).toBeFocused();

    await page.keyboard.press("Tab");
    await expect(page.locator("#settings-btn")).toBeFocused();

    await page.keyboard.press("Tab");
    await expect(page.locator("#open-dialog-btn")).toBeFocused();

    // Start contribution to enable pause/stop
    await page.click("#start-btn");

    // Now tab from start (which is now disabled)
    await page.keyboard.press("Tab");
    await expect(page.locator("#pause-btn")).toBeFocused();

    await page.keyboard.press("Tab");
    await expect(page.locator("#stop-btn")).toBeFocused();

    await page.keyboard.press("Tab");
    await expect(page.locator("#settings-btn")).toBeFocused();

    await page.keyboard.press("Tab");
    await expect(page.locator("#open-dialog-btn")).toBeFocused();
  });

  test("dialog focus trap works", async ({ page }) => {
    await page.click("#open-dialog-btn");
    await expect(page.locator(".dialog-overlay")).toBeVisible();

    // Focus may land on either button; verify trap cycles between them
    // Tab forward from wherever focus is
    await page.keyboard.press("Tab");
    const firstAfterTab = await page.locator(":focus").getAttribute("id");

    await page.keyboard.press("Tab");
    const secondAfterTab = await page.locator(":focus").getAttribute("id");

    // Should have cycled between the two buttons
    expect(["dialog-cancel", "dialog-confirm"]).toContain(firstAfterTab);
    expect(["dialog-cancel", "dialog-confirm"]).toContain(secondAfterTab);
    expect(firstAfterTab).not.toBe(secondAfterTab);

    // Tab forward again should wrap to first
    await page.keyboard.press("Tab");
    const thirdAfterTab = await page.locator(":focus").getAttribute("id");
    expect(thirdAfterTab).toBe(firstAfterTab);

    // Shift+Tab should wrap to last
    await page.keyboard.press("Shift+Tab");
    const afterShiftTab = await page.locator(":focus").getAttribute("id");
    expect(afterShiftTab).toBe(secondAfterTab);
  });

  test("dialog closes on Escape", async ({ page }) => {
    await page.click("#open-dialog-btn");
    await expect(page.locator(".dialog-overlay")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.locator(".dialog-overlay")).toBeHidden();
    // Focus should return to the trigger button
    await expect(page.locator("#open-dialog-btn")).toBeFocused();
  });

  test("status line is a live region", async ({ page }) => {
    const statusLine = page.locator("#status-line");
    await expect(statusLine).toHaveAttribute("role", "status");
    await expect(statusLine).toHaveAttribute("aria-live", "polite");
    await expect(statusLine).toHaveAttribute("aria-atomic", "true");
  });

  test("buttons have accessible names", async ({ page }) => {
    await expect(page.locator("#start-btn")).toHaveAccessibleName("Start Contribution");
    await expect(page.locator("#pause-btn")).toHaveAccessibleName("Pause");
    await expect(page.locator("#stop-btn")).toHaveAccessibleName("Stop");
    await expect(page.locator("#settings-btn")).toHaveAccessibleName("Settings");
    await expect(page.locator("#open-dialog-btn")).toHaveAccessibleName("Open Confirmation Dialog");
  });

  test("dialog has proper ARIA attributes", async ({ page }) => {
    await page.click("#open-dialog-btn");
    const overlay = page.locator(".dialog-overlay");
    await expect(overlay).toHaveAttribute("role", "dialog");
    await expect(overlay).toHaveAttribute("aria-modal", "true");
    await expect(overlay).toHaveAttribute("aria-labelledby", "dialog-title");
  });
});
