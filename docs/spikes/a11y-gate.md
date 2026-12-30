# Accessibility Gate Prototype Spike

**Date**: 2026-12-16
**Status**: Prototype and CI gate done; gate extended to the app's own pages (#806); manual Orca pass over the browser version pending
**Related Issue**: #4

## Prototype Delivered

**File**: `ui/prototype/a11y-gate.html`

### Controls Implemented

1. **Buttons** (5):
   - Start Contribution (primary)
   - Pause / Resume (toggle)
   - Stop (danger)
   - Settings
   - Open Confirmation Dialog

2. **Status Line** with `aria-live="polite"` and `aria-atomic="true"`:
   - Announces state changes: "Ready", "Contribution running...", "Paused..."
   - Role: `status`

3. **Assertive Announcer** (hidden, `aria-live="assertive"`):
   - Immediate announcements for actions: "Contribution started", "Dialog opened", etc.

4. **Modal Dialog** with focus trap:
   - `role="dialog"`, `aria-modal="true"`, `aria-labelledby="dialog-title"`
   - Focus trap cycles within dialog only (Cancel, Confirm)
   - Escape closes dialog, focus returns to trigger
   - Click overlay closes dialog

### Keyboard Operability

- `Tab` / `Shift+Tab` — navigate all controls
- `Enter` / `Space` — activate buttons
- `Escape` — close dialog
- Focus trap in dialog: `Tab` cycles Cancel → Confirm → Cancel

## Automated Accessibility Check

**Files**: `tests/ui/a11y.spec.ts` (the prototype) and `tests/ui/a11y-pages.spec.ts`
(the app's own pages, added by #806)
**Runner**: Playwright with WebKit (WebKitGTK on Linux)
**Engine**: axe-core via `@axe-core/playwright`

### Test Coverage

| Test | Purpose |
|------|---------|
| `has no accessibility violations on initial load` | Baseline scan |
| `has no accessibility violations after starting contribution` | State change scan |
| `has no accessibility violations after pausing` | Toggle state scan |
| `has no accessibility violations with dialog open` | Modal scan |
| `has no accessibility violations after stopping` | Return to idle scan |
| `fails on unlabelled control` | **Gate test** — verifies CI fails on missing label |
| `keyboard navigation works` | Tab order verification |
| `dialog focus trap works` | Focus trap verification |
| `dialog closes on Escape` | Keyboard dismissal |
| `status line is a live region` | ARIA attribute verification |
| `buttons have accessible names` | Label verification |
| `dialog has proper ARIA attributes` | Modal ARIA verification |

### The App's Own Pages

`tests/ui/a11y-pages.spec.ts` runs the same gate over every page of the
running app — Welcome, Consent, Permissions, Choose a hive, Status (with and
without its stop dialog open), Activity, Your relays, Relay settings,
Preferences, the four help articles (each as the app window's Help page and
as the Help window's own page of it), Feedback, the Session window, and the
page a browser tab gets when Forager is not running — with the scripted-app
pattern (`__TAURI__` stub plus `page.goto`) that the contrast specs use.
Per page, in both colour schemes:

- the full axe scan, with colour contrast measured apart from it exactly as
  `light-contrast.spec.ts` and `dark-contrast.spec.ts` measure it (buttons
  left out of that one rule, because the browser paints them with its own
  face and axe reads their `background-color` instead);
- the Status page's announcements are live regions (`role="status"`,
  `aria-live`), and its open dialog scans clean.

The keyboard order — every control the page shows is reached by Tab, in the
order the DOM gives — is checked once per page, in the light scheme: the
scheme changes the colours, not where the keyboard goes. The help articles
are scanned by `help-page.spec.ts` as well, which checks the design of the
Help windows apart from this gate.

Every dialog of the app — stop, Quit Forager, remove a relay, take control of
a session, and the Claude Code sign-in code — is checked in the spec of what
it asks about (`stop`, `quit`, `relays`, `session-control` and
`claude-sign-in`): Tab and Shift+Tab reach each of its controls and never the
page behind, and Escape closes it and returns to the button that opened it.
`tests/ui/dialog-keyboard.ts` holds the check they share. The gate test
(`fails on an unlabelled control on a real page`) proves the extended gate
catches what the prototype gate catches.

### CI Integration

**Job**: `a11y` in `.github/workflows/ci.yml`
- Installs WebKitGTK dependencies
- Builds UI
- Installs Playwright WebKit with system deps
- Serves `dist/` on port 5173 via the `webServer` in `playwright.config.ts` (started and torn down by Playwright itself)
- Runs `npm run test:a11y`

**Gate Behavior**: The `fails on unlabelled control` test injects an unlabelled button and expects axe-core to report a `button-name` violation. This proves the CI gate catches unlabelled controls.

## Manual Orca Pass (Pending)

The pass now runs over the app's own pages as the browser version serves them
(#801), not over the prototype: what a contributor actually works with is
what a screen reader should be checked on, and the first general release
(#798) is the deadline. It needs a person with Orca on a desktop; what a
machine can check — names, roles, landmarks, live regions, keyboard order and
the dialog focus trap — is already gated in CI (see above).

**Test Plan**:
1. Use Fedora Workstation 41 (Orca default) with Orca running.
2. Build and serve the pages: `npm run build && npx serve dist -l 5173`. The
   app's own windows show these same pages and are WebKitGTK as well, so
   walking the app instead of the served copy is as good; the addresses
   below are the served copy's, which the app's built-in server for browser
   tabs does not use — it serves the pages as files, at a one-time address.
3. Open the pages one by one in a WebKitGTK browser (e.g. GNOME Web /
   Epiphany) at `http://localhost:5173/first-run`, `/consent`,
   `/permissions`, `/choose-hive`, `/simple-view`, `/activity`, `/relays`,
   `/relay-settings`, `/preferences`, `/help` (and its other articles,
   `/help-troubleshooting`, `/help-permissions` and
   `/help-what-you-agreed-to`), `/feedback` and `/session`.
4. Navigate each page entirely by keyboard.
5. Verify Orca announces:
   - Each page by its title and headings, and the sidebar's sections;
   - Each button name and state (enabled, disabled, pressed);
   - The Status page's announcements as it changes ("Working", "Paused");
   - The stop dialog opening with its title, and closing back to the page;
   - The focus trap boundaries while the stop dialog is open;
   - The Session window's "Watching" line and the terminal summary.
6. Record the results per page in this document.

**Decision Point**: If WebKitGTK fails the Orca pass (e.g., live regions not
announced, focus trap not tracked), STOP and ask — toolkit switch required
per spec constraint.

## Acceptance Criteria Verification

- [x] Prototype fully operable by keyboard
- [x] State changes announced through live region (`aria-live="polite"` on status line, `aria-live="assertive"` for immediate actions)
- [x] Automated accessibility check runs in CI (job `a11y`)
- [x] Automated check fails on unlabelled control (`fails on unlabelled control` test)
- [x] The gate covers the app's own pages, in both colour schemes (#806)

## Next Steps

1. Conduct the manual Orca pass over the browser version's pages, before the
   first general release (#798)
2. Record Orca results in this document
3. If Orca pass fails: STOP and ask for toolkit decision
