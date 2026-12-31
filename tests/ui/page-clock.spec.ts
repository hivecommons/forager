import { expect, test } from "@playwright/test";

// The time and the date on the pages that have no menu, which has them at its
// foot. The session tab has them in its top line, beside Take control.

test.use({ locale: "en-US", timezoneId: "America/New_York" });

for (const url of ["/first-run", "/consent", "/permissions", "/session"])
  test(`${url} shows the time and date of this computer`, async ({ page }) => {
    await page.clock.install({ time: new Date("2026-12-31T20:04:30Z") });
    await page.setViewportSize({ width: 800, height: 600 });
    await page.goto(url);
    const clock = page.locator(".page-clock");
    await expect(clock).toHaveCount(1);
    await expect(clock).toHaveText(/^3:04\s?PM\s*Thu, Dec 31, 2026$/);
    await page.clock.runFor(60_000);
    await expect(clock).toHaveText(/^3:05\s?PM/);
    // No live region: a screen reader does not read each change out.
    expect(await clock.evaluate((el) => el.closest("[aria-live], [role=status]"))).toBeNull();
    const box = (await clock.boundingBox())!;
    expect(box.y).toBeLessThan(80);
    expect(box.x + box.width).toBeLessThanOrEqual(800);
    if (url !== "/session") return;
    const take = (await page.locator("#take").boundingBox())!;
    expect(take.x).toBeGreaterThanOrEqual(box.x + box.width);
    expect(take.x - box.x - box.width).toBeLessThan(24);
  });
