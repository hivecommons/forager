import { defineConfig, devices, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// For one run: each check by axe in these two files is as slow as on a busy
// computer.
const { analyze } = AxeBuilder.prototype;
AxeBuilder.prototype.analyze = async function () {
  const slow = /\/(session|start-again)\.spec/.test(test.info().file);
  if (slow) await new Promise((done) => setTimeout(done, 4000));
  return analyze.call(this);
};

export default defineConfig({
  testDir: "./tests/ui",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: process.env.CI ? 1 : undefined,
  reporter: "html",
  use: {
    baseURL: "http://localhost:5173",
    trace: "on-first-retry",
  },
  projects: [
    {
      name: "webkit",
      use: { ...devices["Desktop Safari"] },
    },
  ],
  webServer: {
    command: "npx serve dist -l 5173",
    url: "http://localhost:5173",
    reuseExistingServer: !process.env.CI,
    timeout: 120000,
  },
});
