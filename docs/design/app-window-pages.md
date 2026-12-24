# The app window design: pages and conversion

[The app window design](app-window.md) describes the look Forager's windows
are moving to: the window structure, the colour tokens and the component
classes of `ui/app.css`. This document is the other half. It says what each
page shows and which prototype file shows it, how today's pages become the
new ones, in what order, what has been decided, and what the design shows
that the app cannot do yet.

Nothing in the running app uses the design yet. The prototypes are static
pages in `ui/prototype/`, with no script and no data; every value on them
is a sample.

"The mock-up" below is the drawing the design started from. It is not in
the repository. Where it and the prototype pages differ, the prototype
pages and this document are right.

The issue and pull request numbers below are the ones that were open when
this was written. Check each one before you start a step.

## Pages

| Page        | Prototype                                           | Window                | Scrolls at 800 x 600 |
| ----------- | --------------------------------------------------- | --------------------- | -------------------- |
| Status      | `app-status.html`: waiting for work                 | app window, sidebar   | no                   |
| Status      | `app-status-working.html`: working on a task        | app window, sidebar   | no                   |
| Status      | `app-status-paused.html`: paused, Details open      | app window, sidebar   | no                   |
| Hives       | `app-hives.html`                                    | app window, sidebar   | yes, in main         |
| Preferences | `app-preferences.html`                              | app window, sidebar   | yes, in main         |
| Help        | `app-help.html`: opened at "Choosing a hive"        | app window, sidebar   | yes, in main         |
| Welcome     | `app-welcome.html`: all checks passed               | first run, no sidebar | no                   |
| Welcome     | `app-welcome-needs-sign-in.html`: one check failing | first run, no sidebar | no                   |
| Permissions | `app-permissions.html`                              | 700 x 600, no sidebar | yes, in the body     |

All prototypes are in `ui/prototype/`.

### Status

What Forager is doing now. From the top:

1. The status banner (the table of its kinds is under "Status banner" in
   [app-window.md](app-window.md)).
   - Waiting: "Waiting for work" and "The hive has nothing to hand out
     right now. Forager asks again by itself."
   - Working: the repository and the issue or pull request, then how long
     it has run and the last progress line.
   - Paused: "Forager takes no work until you resume."
2. The usage card: the AI tool's name with "usage", how much is left, the
   bar with the reserve marker, and the sentence that explains the reserve
   with a "Change" link to Preferences.
3. Two stats side by side: **Hive** (the hive's name and "Choose another",
   which goes to Hives) and **AI tool** (the tool, then the model and
   effort).
4. One row with a switch: "Stop after the current task", "Finish what is
   running, then take no more." It is disabled while paused, as the
   checkbox is today.
5. Details, closed until asked for: Relay, Isolation, Role, Logs.

### Hives

Where a hive is chosen and started. From the top:

1. A toolbar: the hub (a select) and a search field for the list below.
2. **Your hive**: one card for the chosen hive. Its name, the "Chosen"
   chip, its open work on the right, its description, then Model, Effort,
   Role and the primary **Start** in one row, then what the hive accepts
   and whether the choice passes.
3. **More hives on this hub**, with the count: a row list. Each row has the
   hive's name, one line of description, its open work, and one button:
   "Join", "Request access" when the hive asks for it first, or "Work for
   this hive" beside a "Joined" chip. An offline hive says "Offline." before
   its open work and its Join is disabled.

### Preferences

Four titled row lists:

- **General**: Start Forager when I sign in (switch); Show the status icon
  (switch).
- **Contributing**: Keep for myself (select, a percentage); Model (select);
  Effort (select); Role (text field); Run containers with (select).
- **Setup and privacy**: Setup checks (Check again); Permissions (View,
  opens the Permissions window); Logs (Open folder).
- **About**: Forager with its version (Check for updates).

### Help

The documentation that comes with the app, read inside it. The list of
topics on the left (Getting started, Choosing a hive, Troubleshooting,
Permissions, How Forager works), a note that the pages work offline, and
"Report a problem". On the right the chosen topic. When Help was opened
with "Help with this page", the document starts with a line that says from
where and offers the way back. The header's button is "Open in a separate
window".

### Welcome

The first-run setup checklist, alone in the window. The header, the check
list with the four checks (Container Runtime, hivectl, GitHub Sign-In,
Claude Code Sign-In), and the action bar: "Recheck setup" and "View
Permissions" on the left; on the right a note ("All checks passed" or "Fix
1 item to continue") and **Continue**, disabled until every check is ready.

### Permissions

What Forager can reach and why, in its own window. The header, then one
card per permission: its name, a chip for its kind, the reason in full, and
a Details list that starts closed (the prototype opens the fourth card's,
to show one). The action bar holds **Close**. The prototype shows all nine
cards of `ui/permissions.ts` with their real text, copied when the
prototype was made; the real page keeps building them from that file.

## From today's pages to the new ones

| Today              | Becomes                           | What moves where                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| ------------------ | --------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `first-run.html`   | Welcome                           | The four `.check` blocks become rows of one `.check-list`; the `pass`, `fail` and `checking` classes become `data-state`. "Recheck setup", "View Permissions", the hint and Continue move into the action bar. The device-code line, "Cancel GitHub sign-in", the sign-in progress line and the Claude Code dialog stay, inside the failing row and under the list; the mock-up does not draw them.                                                                                           |
| `choose-hive.html` | Hives                             | The hub form becomes the toolbar. "Hives on this hub" becomes the row list. "Your hives" and "Before you start" merge into the "Your hive" card: model, effort, role, the rules line, the reason Start is unavailable, and Start. The consent line and "Read what Forager will do" go into the same card, as "Decisions" says. The two status lines (`#status`, which has `role="status"`, and `#relay-status`, which has `aria-live="polite"`) stay as hints under the toolbar, as they are. |
| `consent.html`     | Consent, its own page, no sidebar | No prototype. Build it as a window without a sidebar: the `h1`, the sentence, the numbered points in one card, the checkbox and its label under the card, and an action bar with "Not now" on the left and **Agree** (primary) at the end.                                                                                                                                                                                                                                                    |
| `simple-view.html` | Status                            | The state mark and label become the banner. The "why" line becomes the banner's detail. Repository, task, running time and progress move into the banner while working. Hive and AI tool become the two stats. Quota becomes the usage card. Isolation and Role move into Details. Pause moves into the banner. "No new tasks" becomes the switch. "Choose a hive" becomes "Choose another" and the sidebar.                                                                                  |
| `permissions.html` | Permissions                       | The same cards from `permissions.ts`, with the card, chip and disclosure classes. Close moves into the action bar.                                                                                                                                                                                                                                                                                                                                                                            |
| none               | Preferences                       | New page. It takes the place of `settings.html`, which the `show_settings` command opens in a 600 x 500 window of its own but which was never written.                                                                                                                                                                                                                                                                                                                                        |
| none               | Help                              | New page.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |

Things on today's pages that the mock-up does not draw, and where they go:

- The screen-reader announcements of the Simple View (`#announce`) stay as
  they are: a visually hidden `role="status"` line.
- "Needs attention" and "Not connected" use the banner (kinds `attention`
  and `disconnected`). The link that fixes the problem ("Review consent",
  "Open setup checklist", "Resume lending") and "Restart service" become
  the banner's action button. The two error lines stay under the banner as
  `role="alert"` text in `.text-danger`.
- The lines about a newer version, a withdrawn version and a failing update
  check are on "Choose a hive" today, in `#relay-status`. They move to the
  About row of Preferences; until that page exists they stay on Hives.

## Order of conversion

One page per step, each a change of its own that leaves the app working.
Until step 8, pages in the old look and pages in the new look live side by
side; that is expected.

Every step: the page drops `styles.css` and loads `app.css`; its own
stylesheet keeps only the rules that `app.css` lacks, or goes; its
markup takes the classes of [app-window.md](app-window.md);
its script keeps its behaviour and its element ids, so the existing tests
in `tests/ui/` keep passing with only the changes the step names; the page
gets the same checks `tests/ui/app-prototype.spec.ts` makes of its
prototype (axe in both schemes, no sideways overflow at 800 x 600 and
600 x 500).

| Step | Page                                        | Files                                                                                             | Wait for                                                                                                                                                                                                                                                                                 |
| ---- | ------------------------------------------- | ------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1    | The shell, on the Status page               | `ui/simple-view.html`, `ui/simple-view.css`, `ui/simple-view.ts`, `ui/simple-view-model.ts`       | The open pull request #304 (named relays, for #294), which edits the same four files. #323, which edits `ui/simple-view.ts`. Not #316 or #322: they add to `ui/styles.css`, which this page stops loading.                                                                               |
| 2    | Welcome                                     | `ui/first-run.html`, `ui/first-run.css`, `ui/first-run.ts`                                        | Nothing. No open issue or pull request edits these files.                                                                                                                                                                                                                                |
| 3    | Permissions                                 | `ui/permissions.html`, `ui/permissions.css`, `ui/permissions.ts`                                  | Nothing.                                                                                                                                                                                                                                                                                 |
| 4    | Hives                                       | `ui/choose-hive.html`, `ui/choose-hive.css`, `ui/choose-hive.ts`, `ui/hive-choice.ts`             | #313 and #315 (`choose-hive.html`), and #314, #315, #318 and #323 (`choose-hive.ts`; #314 and #318 also `hive-choice.ts`). #356 fills the Model list; wait for that. #315 (the next step is hidden below the list) is answered by this layout, so it can be closed by this step instead. |
| 5    | Consent                                     | `ui/consent.html`, `ui/consent.ts`, the rest of `ui/choose-hive.css`                              | Step 4, which shares `choose-hive.css`.                                                                                                                                                                                                                                                  |
| 6    | Preferences, with the rows that exist today | new `ui/preferences.html` and `ui/preferences.ts`; the sidebar of every converted page            | Step 1. Each row marked "new" under "Later" is its own later change.                                                                                                                                                                                                                     |
| 7    | Help                                        | new `ui/help.html` and `ui/help.ts`; the build; the sidebar of every converted page               | Step 1, and #319, which builds the documentation into `dist/help/` (see "Later").                                                                                                                                                                                                        |
| 8    | Clean up                                    | remove `ui/styles.css`, the old stylesheets, `ui/index.html`'s link to them, the prototypes       | Steps 1 to 7. The dark-scheme block of #316 and the light-scheme block of #322 in `ui/styles.css` go with the file. The help pages #319 builds load `styles.css`; give them `app.css` and `.prose` here, or in step 7.                                                                   |
| 9    | "Waiting for work" in place of "Idle"       | `crates/forager-core/src/status.rs`, `ui/simple-view-model.ts`, and the tests that quote the word | Step 1, and #304, which edits `status.rs`.                                                                                                                                                                                                                                               |
| 10   | The page a new window opens on              | `src-tauri/tauri.conf.json`, `src-tauri/src/main.rs`, `src-tauri/src/tray.rs`                     | Steps 1 and 2.                                                                                                                                                                                                                                                                           |

Notes on the steps:

- **Step 1 brings the shell with its first page**, because a sidebar needs
  a page to stand on. The sidebar is plain HTML repeated in each page, so
  the layout needs no script; add a test to `ui/build.test.ts` that the
  sidebar markup of every app page is the same apart from `aria-current`.
  In step 1 the sidebar has two links, Status and Hives (to
  `choose-hive.html`, still in the old look); Preferences and Help are
  added by steps 6 and 7. One small shared script fills `.sidebar-status`
  from the state a page can already ask for (`get_state`) and be told
  about (the `forager://state` event).
- **Step 1 keeps the word "Idle".** The prototypes say "Waiting for work",
  and step 9 brings that to the app. The words for each mode are in two
  places that match: `mode_label` in forager-core's `status` module, which
  names the window title and the status icon's tooltip and first menu
  line, and `MODE_LABEL` in `ui/simple-view-model.ts`, which names the
  banner, the page's title and the line a screen reader hears. Step 9
  changes both in one change, so the window never says two things.
- Issue #354 does step 1 and issue #355 does step 2.
- Steps 2 and 3 do not depend on step 1 and can go first or in parallel.
- **Step 10 comes after steps 1 and 2**, because it sends a new window to
  the converted Status page or the converted Welcome page. Today the main
  window always opens on `first-run.html`: `tauri.conf.json` names that
  page, and `main.rs` and `tray.rs` build the window from that entry.
- #316 and #322 each add a browser test (`tests/ui/dark-contrast.spec.ts`
  and `tests/ui/light-contrast.spec.ts`) that opens the Welcome,
  Permissions, Choose a hive and Simple View pages in the old look. Once
  they are merged, steps 1 to 4 must keep those tests passing.
- The README names the files in `tests/ui/`. Any step that adds a spec
  file adds its name to that sentence, as #316 and #322 do.

## Decisions

These were open questions while the prototype was made. They are decided.

1. **Consent on the Hives page.** Nothing may start before the contributor
   agrees to the statement for that hive. While consent is missing, the
   "Your hive" card shows the sentence "Before any task for this hive runs,
   read and agree to what Forager will do." and its primary button is "Read
   what Forager will do" in place of Start. No prototype page shows this
   state.
2. **"Setup checks" in Preferences when a check fails.** The description
   names what is missing, and the button reads "Open setup checklist" and
   opens the Welcome page.
3. **Model for a hive that gives patterns instead of names.** A select,
   as for every hive. Forager asks the hive about the Claude models it knows
   and lists those the hive accepts (#356). The last entry, "Another model…",
   shows a text field for any other name.
4. **The words for no role.** "None, general work", and under the field
   "Leave the role empty to take general work." The mock-up said "Any" and
   "Any role"; a relay without a role takes general work, not any role.
5. **The page a new window opens on.** Status when the setup checks pass
   and a hive is chosen; otherwise Welcome. This is step 10.
6. **"Idle" becomes "Waiting for work"** in the banner, the window title
   and the status icon. This is step 9, a change of its own.
7. **The dark scheme's colours.** The values in the token table of
   [app-window.md](app-window.md) stay, including the three that are
   lighter than the mock-up's because those missed 3:1.

## Later

Things the mock-up shows that the app has no data, setting or command for
today. Each is a change of its own and none blocks the steps above: until
it exists, the page leaves the control out.

### Left out of the prototypes

- **Activity** (a fifth section in the mock-up's sidebar, a list of past
  tasks). The service keeps no history of tasks: the state it sends has the
  current task only. The sidebar has four sections until it does.

### Preferences, control by control

| Control                      | Today                                                                                                                                                                                                                                                                        |
| ---------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Start Forager when I sign in | Half exists. The setting (`start_at_login`) and the code that adds and removes the login entry exist, but no command lets a page call it: `update_settings` ignores its `start_at_login` argument. New: the command.                                                         |
| Show the status icon         | New. There is no setting. The icon shows whenever the desktop has a tray; its menu has a line that repeats the state, then "Open Forager", "Restart service" and "Hide status icon" (which closes the window process), and no Pause.                                         |
| Keep for myself              | Exists. The setting (`quota_reserve_percent`, 20 at first) and the command (`update_settings`). No page offers it today.                                                                                                                                                     |
| Model                        | New as a preference. Today the model is typed on "Choose a hive", used for the rules check (`check_hive_rules`) and forgotten when the page closes. No setting keeps it and the start command does not carry it.                                                             |
| Effort                       | New as a preference, for the same reason as Model.                                                                                                                                                                                                                           |
| Role                         | Exists. The setting (`relay_roles`) and the command (`set_relay_role`). It is typed, not picked (up to 64 letters, digits, `-` or `_`), because a hive's owner makes up the role names, so the prototype shows a text field where the mock-up drew a select with "Any role". |
| Run containers with          | New. There is no setting. hivectl uses Docker whenever it is installed, unless the `HIVE_CONTAINER_RUNTIME` variable names a runtime; Forager sets that variable to `podman` when Docker cannot run containers and Podman can.                                               |
| Setup checks, "Check again"  | Exists (`run_setup_checks_cmd`), on the Welcome page only. New: the summary sentence ("All four are ready.") and what the row does when a check fails; see "Decisions".                                                                                                      |
| Permissions, "View"          | Exists (`open_permissions`).                                                                                                                                                                                                                                                 |
| Logs, "Open folder"          | New. Forager writes `forager.log.<date>` files, but no command opens their folder.                                                                                                                                                                                           |
| Forager, version             | New on a page. The version is known to the service (it sends it to the hive) but no page shows it.                                                                                                                                                                           |
| Forager, "Check for updates" | Half exists. The service checks by itself and the state says when a newer version is out, when the running one was withdrawn and when the check keeps failing. New: a command to check now.                                                                                  |

### Status

- **Hand back** while working. Today a task goes back to the hive only
  after a long pause or when Forager quits; no command hands it back on
  request.
- **The model and effort under "AI tool".** The state names the tool only.
- **A task's title.** The state has the repository and the issue or pull
  request, not its title; the prototype shows what exists.
- **"Open the log folder"** in Details: the same missing command as the
  Logs row.

### Hives

- **The hub as a select.** Today it is a field that takes any address. A
  select can list the default hub and the hubs of joined hives; the
  prototype adds "Another hub…" as the way to type a new one.
- **Search.** New, but needs no new data: it filters the list already
  loaded.
- **Model as a select.** #356 does this on today's page. The prototype lacks
  its first entry, "Choose a model", and its last, "Another model…"; keep
  both.
- **"Your choice is accepted."** New sentence, for a model and effort that
  pass the hive's check. When the choice does not pass, the page gives the
  reason.

### Help

- The documentation is not in the built app: the build copies `ui/` only.
  #319 adds the build step that turns `docs/getting-started.md`,
  `docs/troubleshooting.md` and `docs/permissions.md` into pages in
  `dist/help/`. Help still needs `docs/architecture.md` as a page ("How
  Forager works" in the prototype's list of topics) and a table from each
  app page to its section.
- "Open in a separate window", "Report a problem" and the "Opened from …"
  line are new.

### Sidebar

- The status at the foot is new on every page but Status. The data is
  there; it needs the small shared script named in step 1.
