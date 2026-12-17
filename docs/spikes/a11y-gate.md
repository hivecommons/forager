# Accessibility Gate Prototype Spike

**Date**: 2026-12-16
**Status**: Prototype and CI gate done; manual Orca pass pending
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

**File**: `tests/ui/a11y.spec.ts`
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

### CI Integration

**Job**: `a11y` in `.github/workflows/ci.yml`
- Installs WebKitGTK dependencies
- Builds UI
- Installs Playwright WebKit with system deps
- Serves `dist/` on port 5173 via the `webServer` in `playwright.config.ts` (started and torn down by Playwright itself)
- Runs `npm run test:a11y`

**Gate Behavior**: The `fails on unlabelled control` test injects an unlabelled button and expects axe-core to report a `button-name` violation. This proves the CI gate catches unlabelled controls.

## Manual Orca Pass (Pending)

**Test Plan**:
1. Use Fedora Workstation 41 (Orca default) with Orca running
2. Build and serve the prototype: `npm run build && npx serve dist -l 5173`
3. Open `http://localhost:5173/prototype/a11y-gate.html` in a WebKitGTK browser (e.g. GNOME Web / Epiphany). The prototype is a static page — there is no `--prototype` launch flag in the app
4. Navigate entirely by keyboard
5. Verify Orca announces:
   - Each button name and state
   - Status line changes ("Contribution running", "Paused")
   - Dialog open/close with title
   - Focus trap boundaries

**Decision Point**: If WebKitGTK fails the Orca pass (e.g., live regions not announced, focus trap not tracked), STOP and ask — toolkit switch required per spec constraint.

## Acceptance Criteria Verification

- [x] Prototype fully operable by keyboard
- [x] State changes announced through live region (`aria-live="polite"` on status line, `aria-live="assertive"` for immediate actions)
- [x] Automated accessibility check runs in CI (job `a11y`)
- [x] Automated check fails on unlabelled control (`fails on unlabelled control` test)

## Next Steps

1. Conduct manual Orca pass on reference desktops (Fedora 41, Ubuntu 24.04, Bluefin)
2. Record Orca results in this document
3. If Orca pass fails: STOP and ask for toolkit decision
