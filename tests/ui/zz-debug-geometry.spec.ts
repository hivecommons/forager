// TEMPORARY diagnostic for hivecommons/forager#405: dumps the geometry of the
// consent page as the CI runner's WebKitGTK renders it, to calibrate a fix for
// the 600 x 500 fit. Deleted by the fix commit; do not extend.
import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";

const [, SECTION] = readFileSync("docs/getting-started.md", "utf8").split(/^## 3\. .+$/m);
const POINTS = [...SECTION.split(/^## /m)[0].matchAll(/^\d\. (.+)$/gm)].map((m) => m[1]);
const CONFIRMATION = SECTION.match(/^\*"(.+)"\*$/m)![1];
const STATEMENT = { points: POINTS, confirmation: CONFIRMATION, tool: "claude" };
const NOT_AGREED = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: { hub_url: "https://hub.example", hive_name: "Alpha" },
  setup: { consent: { Missing: { fix: "Agree to the statement." } } },
};

const FAMILIES = [
  "system-ui",
  "sans-serif",
  "DejaVu Sans",
  "Liberation Sans",
  "FreeSans",
  "Ubuntu",
  "Cantarell",
  "Noto Sans",
  "Unifont",
];

test("debug: consent page geometry", async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 500 });
  await page.addInitScript(
    ({ answers }) => {
      Object.assign(window, {
        __TAURI__: {
          core: {
            async invoke(command: string) {
              if (command in answers) return answers[command];
              throw `No answer for ${command}`;
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { answers: { consent_statement: STATEMENT, get_state: NOT_AGREED } },
  );
  await page.goto("/consent");
  await expect(page.locator("#agree")).toBeVisible();

  const data = await page.evaluate((families) => {
    const rect = (el: Element) => {
      const r = el.getBoundingClientRect();
      return {
        top: +r.top.toFixed(2),
        bottom: +r.bottom.toFixed(2),
        height: +r.height.toFixed(2),
        width: +r.width.toFixed(2),
        left: +r.left.toFixed(2),
      };
    };
    const box = (el: Element) => ({
      ...rect(el),
      clientWidth: el.clientWidth,
      clientHeight: el.clientHeight,
      scrollWidth: el.scrollWidth,
      scrollHeight: el.scrollHeight,
    });
    const lineRects = (el: Element) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      return [...range.getClientRects()].map((r) => +r.height.toFixed(2));
    };
    const probe = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    const widths: Record<string, number> = {};
    for (const family of families) {
      const canvas = document.createElement("canvas");
      const ctx = canvas.getContext("2d")!;
      ctx.font = `14px ${family}`;
      widths[family] = +ctx.measureText(probe).width.toFixed(2);
    }
    const li = [...document.querySelectorAll(".consent-points li")];
    return {
      viewport: {
        innerWidth,
        innerHeight,
        devicePixelRatio,
        rootFontSize: getComputedStyle(document.documentElement).fontSize,
        scrollbarWidth: window.innerWidth - document.documentElement.clientWidth,
      },
      bodyFont: getComputedStyle(document.body).fontFamily,
      measuredWidths: widths,
      boxes: Object.fromEntries(
        [
          "main.window",
          ".window-body",
          ".page-header",
          ".page-heading",
          ".page-title",
          ".page-subtitle",
          ".page-tools .btn",
          ".card",
          ".consent-points",
          "#consent-form",
          "#agree",
          "#agree-label",
          ".action-bar",
        ].map((sel) => [sel, box(document.querySelector(sel)!)!]),
      ),
      points: li.map((el) => ({
        height: +el.getBoundingClientRect().height.toFixed(2),
        lineRects: lineRects(el),
      })),
      labelLineRects: lineRects(document.querySelector("#agree-label")!),
      liLineHeight: getComputedStyle(li[0]).lineHeight,
      labelLineHeight: getComputedStyle(document.querySelector("#agree-label")!).lineHeight,
    };
  }, FAMILIES);

  throw new Error(`DEBUG-GEOMETRY-600x500 ${JSON.stringify(data)}`);
});

test("debug: consent page geometry at 800x600", async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 600 });
  await page.addInitScript(
    ({ answers }) => {
      Object.assign(window, {
        __TAURI__: {
          core: {
            async invoke(command: string) {
              if (command in answers) return answers[command];
              throw `No answer for ${command}`;
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { answers: { consent_statement: STATEMENT, get_state: NOT_AGREED } },
  );
  await page.goto("/consent");
  await expect(page.locator("#agree")).toBeVisible();

  const data = await page.evaluate(() => {
    const li = [...document.querySelectorAll(".consent-points li")];
    const rect = (el: Element) => {
      const r = el.getBoundingClientRect();
      return { top: +r.top.toFixed(2), height: +r.height.toFixed(2) };
    };
    return {
      innerWidth,
      innerHeight,
      windowBody: rect(document.querySelector(".window-body")!),
      card: rect(document.querySelector(".card")!),
      points: li.map((el) => rect(el)),
      form: rect(document.querySelector("#consent-form")!),
      input: rect(document.querySelector("#agree")!),
      label: rect(document.querySelector("#agree-label")!),
      actionBar: rect(document.querySelector(".action-bar")!),
    };
  });

  throw new Error(`DEBUG-GEOMETRY-800x600 ${JSON.stringify(data)}`);
});
