import { readFileSync } from "node:fs";
import { test as base } from "@playwright/test";

export { expect } from "@playwright/test";

declare global {
  interface Window {
    foragerTest: {
      core: {
        invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
      };
    };
  }
}

// Use the policy shipped by the server, including for the session origin.
const server = readFileSync(
  new URL("../../crates/forager-web/src/server.rs", import.meta.url),
  "utf8",
);
const policy = /const CONTENT_SECURITY_POLICY: &str = "([^"]+)";/.exec(server);
if (!policy) throw new Error("Forager's content security policy is missing");
export const contentSecurityPolicy = policy[1]
  .split("\\")
  .map((part) => part.trim())
  .join(" ");

// Page tests supply command answers and push state in the page. Intercept
// the command client only in those tests, so the built UI has one transport.
export const test = base.extend<{ scriptedService: void }>({
  scriptedService: [
    async ({ context }, use) => {
      await context.route(
        (url) => url.pathname === "/commands.js" && !url.search,
        (route) =>
          route.fulfill({
            contentType: "text/javascript",
            body: `
            import * as actual from "./commands.js?actual";
            import { refusal } from "./service-error.js";
            export async function invoke(command, args) {
              if (!window.foragerTest) return actual.invoke(command, args);
              try {
                return await window.foragerTest.core.invoke(command, args);
              } catch (error) {
                throw typeof error === "string" ? refusal(error) : error;
              }
            }
            export function channel(handler) {
              if (!window.foragerTest) return actual.channel(handler);
              return new window.foragerTest.core.Channel(handler);
            }
            export function listen(event, handler) {
              if (!window.foragerTest) return actual.listen(event, handler);
              return window.foragerTest.event.listen(event, ({ payload }) => handler(payload));
            }
          `,
          }),
      );
      await use();
    },
    { auto: true },
  ],
});
