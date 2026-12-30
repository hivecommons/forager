# The app window design: pages and conversion

[The app window design](app-window.md) describes the look Forager's windows
are moving to: the window structure, the colour tokens and the component
classes of `ui/app.css`. This document is the other half. It says what each
page shows and which prototype file shows it, how today's pages become the
new ones, in what order, what has been decided, and what the design shows
that the app cannot do yet.

All twelve pages of the running app use the design: Welcome
(`ui/first-run.html`, #367), Status (`ui/simple-view.html`, #359),
Permissions (`ui/permissions.html`, #394), Hives (`ui/choose-hive.html`,
#398), Your relays (`ui/relays.html`, #399), Preferences
(`ui/preferences.html`, #401), Help (`ui/help.html`, #404), Consent
(`ui/consent.html`, #405), Activity (`ui/activity.html`, #509), Feedback
(`ui/feedback.html`), Session (`ui/session.html`, #511) and Relay settings
(`ui/relay-settings.html`, #699). The prototypes are static pages in
`ui/prototype/`, with no script and no data; every value on them is a
sample.

"The mock-up" below is the drawing the design started from. It is not in
the repository. Where it and the prototype pages differ, the prototype
pages and this document are right.

What this document says the app does "today", and which issues and pull
requests it calls open, was checked on 2026-12-24 against commit `3128e6f`;
what it says about Session and Relay settings, on 2026-12-29 against commit
`8e8e72b`. Check both again before you start a step.

## Pages

| Page           | Prototype                                           | Window                 | Scrolls at 800 x 600 |
| -------------- | --------------------------------------------------- | ---------------------- | -------------------- |
| Status         | `app-status.html`: waiting for work                 | app window, sidebar    | yes, in main         |
| Status         | `app-status-working.html`: working on a task        | app window, sidebar    | yes, in main         |
| Status         | `app-status-paused.html`: paused, Details open      | app window, sidebar    | yes, in main         |
| Relay settings | no prototype                                        | app window, sidebar    | yes, in main         |
| Activity       | no prototype: the fifth section of the mock-up      | app window, sidebar    | yes, in main         |
| Hives          | `app-hives.html`                                    | app window, sidebar    | yes, in main         |
| Preferences    | `app-preferences.html`                              | app window, sidebar    | yes, in main         |
| Help           | `app-help.html`: opened at "Choosing a hive"        | app window, sidebar    | yes, in main         |
| Welcome        | `app-welcome.html`: all checks passed               | first run, no sidebar  | no                   |
| Welcome        | `app-welcome-needs-sign-in.html`: one check failing | first run, no sidebar  | no                   |
| Permissions    | `app-permissions.html`                              | 700 x 600, no sidebar  | yes, in the body     |
| Session        | no prototype                                        | 1200 x 720, no sidebar | no                   |

All prototypes are in `ui/prototype/`.

The last column is about the app's page. The Status prototypes themselves fit
the window: they do not draw "Recent work", which the app's page has below the
fold on purpose. Down to "Stop contributing" the page fits 800 x 600, unless
something extra, such as the list of other relays, pushes that button down.

### Status

What Forager is doing now. From the top:

1. The status banner (the table of its kinds is under "Status banner" in
   [app-window.md](app-window.md)).
   - Waiting: "Waiting for work" and "The hive has nothing to hand out
     right now. Forager asks again by itself."
   - Working: the repository and the issue or pull request, as one link to
     it on GitHub, then how long it has run.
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

The app's page also has "Recent work", which the prototypes do not draw: the
last three finished tasks, with "See all" leading to Activity. It is between
the rows with the switch and "Stop contributing" and Details.

### Relay settings

What is saved for one relay, the hive's own or one the contributor added; the
page's address names the relay. **Settings** on Status and on each row of Your
relays opens it; while a relay the contributor added runs too, the one on
Status is on each relay's own page. It has the sidebar, where Status has
`aria-current="true"`, not `"page"`, because this page belongs under Status. No
prototype. From the top:

1. A "Back to …" link to where the page is reached from, the title
   "Settings for" and the relay's name, and "Help with this page".
2. One row list: Copies (number field), Model (select, with a "Model name"
   field under it for "Another model…"), Effort (select) and Role (text
   field). For an AI tool that chooses its model itself, one row says so in
   place of Model and Effort. One that keeps the effort of its own setup has no
   Effort.
3. A disclosure card, "Advanced: memory and CPU": Memory limit and CPU limit
   (selects), for each copy, and what the copies need together. It opens by
   itself when that does not fit in the free memory.
4. A sentence that says when a change takes effect, then **Save** (primary)
   and **Cancel**.

Save leads back, and the page it leads to says what was saved. If it cannot
save, the page stays and says why. For a name that no relay has, or with no
hive chosen, a card says so in place of the form. The page loads `app.css`,
`simple-view.css` and `relay-settings.css`.

### Session

What one relay's AI shows on its screen, in a window of its own for each relay
(`open_session` in `src-tauri/src/session.rs`): 1200 x 720 at first, at least
600 x 400, no sidebar. **Open session** on Status and on a running relay's row
of Your relays opens it; while a relay the contributor added runs too, the one
on Status is on each relay's own page. No prototype. From the top:

1. The header: the relay's name, a line that says whether the contributor is
   watching or in control, or why there is no session, and "Take control",
   which asks first in a dialog. While in control, "Back to watching" (primary)
   stands in its place.
2. The screen, in all the room there is; it scrolls, not the window. It is
   dark in both colour schemes, with colours of its own in `ui/session.css`,
   because the AI picks its colours for that. With no session to show, an
   empty dashed box stands in its place.
3. "Use your own terminal", a disclosure card closed until asked for, with the
   commands and a Copy button beside each.

The page loads `app.css` and `session.css`. Unlike the other windows without a
sidebar, it has no `.window-body`, no action bar and no "Help with this page".
Its help is under
[Watching the AI at work](../getting-started.md#watching-the-ai-at-work).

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

Five titled row lists:

- **General**: Start Forager when I sign in (switch); Show the status icon
  (switch).
- **Contributing**: Keep for myself (select, a percentage); Model (select);
  Effort (select); Role (text field); Run containers with (select).
- **Setup and privacy**: Setup checks (Check again); Permissions (View,
  opens the Permissions window); Logs (Open folder).
- **Appearance**: Skin (select), in the browser version only, for that is
  where a skin is worn: the skin of the hive Forager works for (the
  default), one skin for every hive, or Forager's own look. See "Skins" in
  [app-window.md](app-window.md).
- **About**: Forager with its version, and under it the commit it was built
  from with its date in the system's time zone (Check for updates).

### Help

The documentation that comes with the app, read inside it. The list of
topics on the left (Getting started, Choosing a hive, Troubleshooting,
Permissions, How Forager works), a note that the pages work offline, and
"Report a problem". On the right the chosen topic. The header's button is
"Open in a separate window". "Help with this page" on the other pages opens
that window at once, so that it can be read beside the page.

### Feedback

Sends a problem or an idea to Forager's issue list, in three steps on one
page. The questions: two buttons for the kind, a card with the questions, and
a row list with the two diagnostics switches. Review: a note that the report
will be public and under which account, and a card with its exact title and
text, editable. Then a status banner: sent, not sent, or not known. A design
idea has one more question, the page it is about. No prototype.

### Welcome

The first-run setup checklist, alone in the window. The header, the check
list with the four checks (Container runtime, hivectl, GitHub sign-in,
Claude Code sign-in), and the action bar: "Recheck setup" and "View
Permissions" on the left; on the right a note ("All checks passed" or "Fix
1 item to continue") and **Continue**, disabled until every check is ready.

### Permissions

What Forager can reach and why, in its own window. The header, then one
card per permission: its name, a chip for its kind, the reason in full, and
a Details list that starts closed (the prototype opens the fourth card's,
to show one). The action bar holds **Close**. The page is one long text to
read, so the document scrolls and the action bar is sticky at the bottom of
the viewport, as [app-window.md](app-window.md) describes for this page;
the prototype keeps the structure `app.css` gives every other window
without a sidebar. It shows all nine cards of `ui/permissions.ts` with
their real text, copied when the prototype was made; the real page keeps
building them from that file.

## From today's pages to the new ones

| Today              | Becomes                           | What moves where                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| ------------------ | --------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `first-run.html`   | Welcome                           | Done (#367). The four checks are rows of one `.check-list`, with their state in `data-state`. "Recheck setup", "View Permissions", the hint and Continue are in the action bar. The device-code line, "Cancel GitHub sign-in", the sign-in progress line and the Claude Code dialog stayed, inside the failing row and under the list; the mock-up does not draw them.                                                                                                                                                                                                                                                                                    |
| `choose-hive.html` | Hives                             | The hub form becomes the toolbar. "Hives on this hub" becomes the row list. "Your hives" and "Before you start" merge into the "Your hive" card: model, effort, role, the rules line, the reason Start is unavailable, and Start. The consent line and "Read what Forager will do" go into the same card, as "Decisions" says. The two status lines (`#status`, which has `role="status"`, and `#relay-status`, which has `aria-live="polite"`) stay as hints under the toolbar, as they are.                                                                                                                                                             |
| `consent.html`     | Consent, its own page, no sidebar | Done (#405, for #402). No prototype. It is a window without a sidebar: the `h1`, the sentence, the numbered points in one card, the checkbox and its label under the card, and an action bar with "Back" on the left and **Continue** (primary) at the end. It comes once, after Welcome and before Hives.                                                                                                                                                                                                                                                                                                                                                                                               |
| `simple-view.html` | Status                            | Done (#359), apart from what "Later" lists. The state mark and label became the banner, and the "why" line its detail. The task, as one link, and its running time are in the banner while a task runs. Hive and AI tool are the two stats. Quota is the usage card. Isolation and Role are in Details, with the quota line. Pause is in the banner. "No new tasks" is a switch and keeps its name; the design calls it "Stop after the current task". "Choose a hive" is the link under Hive ("Choose another" while a relay runs) and an entry in the sidebar. "Stop contributing", not in the mock-up, is on the page too. While a named relay runs, the page has a list of all relays and a part for each. |
| `permissions.html` | Permissions                       | Done (#394). The same cards from `permissions.ts`, with the card, chip and disclosure classes. Close moves into the action bar, which is sticky while the document scrolls.                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| none               | Preferences                       | New page. It takes the place of `settings.html`, which the `show_settings` command opens in a 600 x 500 window of its own but which was never written.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `relays.html`      | Your relays, with the sidebar     | Done (#399, for #391). No prototype: the page came after the mock-up (#363). It belongs under Status in the sidebar.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| none               | Activity, with the sidebar        | Done (#509, for #487). No prototype: the mock-up's fifth sidebar section, which the prototypes left out because the service kept no history of tasks. The hive keeps the history and the page asks for it (the `finished_tasks` command): the finished tasks of the last 24 hours, 7 days or 30 days, by day, with how each ended and a link to its pull request. It sits under Status in the sidebar. The page asks when it opens, on "Try again" and when Period changes. Status asks the same for "Recent work", and again when a task ends. |
| the Help window    | Help                              | New page. The help pages are built into the app and open in a window of their own (`open_help`); the new page shows them inside the app window.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| none               | Relay settings, with the sidebar  | Done (#699, for #689). No prototype: the page came after the mock-up. It holds what is saved for one relay and belongs under Status in the sidebar.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| none               | Session, its own page, no sidebar | Done (#511, for #493). No prototype: a window of its own for one relay, which shows what its AI shows and can take control of it.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |

Things on today's pages that the mock-up does not draw, and where they go:

- On Status, already done: the screen-reader announcements (`#announce`)
  are a visually hidden `role="status"` line. "Needs attention" and "Not
  connected" use the banner (kinds `attention` and `disconnected`), with
  the link that fixes the problem ("Review consent", "Open setup
  checklist", "Start again") or "Restart service" as its action button.
  While the hive's own relay does not run, "Start contributing" stands in
  Pause's place, "Choose a hive" when none is chosen, or "Review consent"
  when the contributor has not agreed to the statement yet.
  The two error lines are under the banner as `role="alert"` text in
  `.text-danger`.
- "Keep for myself" is on "Choose a hive" today. The design has it in
  Preferences; until that page exists it stays on Hives.
- "Choose a hive" also links to the setup checklist, to the Status page
  while there is a relay, and to "Your relays". The sidebar takes over the
  link to Status, and the Setup checks row of Preferences the one to the
  checklist; until that page exists the checklist link stays on Hives. The
  link to "Your relays" stays.
- The lines about a newer version, a withdrawn version and a failing update
  check are on "Choose a hive" today, in `#relay-status`. They move to the
  About row of Preferences; until that page exists they stay on Hives.

## Order of conversion

One page per step, each a change of its own that leaves the app working.
Steps 1 to 7 are done; their rows stay so that the numbers keep their
meaning.

Every step: the page drops `styles.css` and loads `app.css`; its own
stylesheet keeps only the rules that `app.css` lacks, or goes; its
markup takes the classes of [app-window.md](app-window.md);
its script keeps its behaviour and its element ids, so the existing tests
in `tests/ui/` keep passing with only the changes the step names; the page
gets the same checks `tests/ui/app-prototype.spec.ts` makes of its
prototype (axe in both schemes, no sideways overflow at 800 x 600 and
600 x 500).

| Step | Page                                        | Files                                                                                                                   | Wait for                                                                                                                                                                                                                                                 |
| ---- | ------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1    | The shell, on the Status page               | `ui/simple-view.html`, `ui/simple-view.css`, `ui/simple-view.ts`, `ui/simple-view-model.ts`                             | Done (#359, for #354).                                                                                                                                                                                                                                   |
| 2    | Welcome                                     | `ui/first-run.html`, `ui/first-run.css`, `ui/first-run.ts`                                                              | Done (#367, for #355).                                                                                                                                                                                                                                   |
| 3    | Permissions                                 | `ui/permissions.html`, `ui/permissions.css`, `ui/permissions.ts`                                                        | Done (#394, for #387).                                                                                                                                                                                                                                   |
| 4    | Hives                                       | `ui/choose-hive.html`, `ui/hives.css`, `ui/choose-hive.ts`, `ui/hive-choice.ts`                                         | Done (#398, for #392).                                                                                                                                                                                                                                   |
| 5    | Consent                                     | `ui/consent.html`, `ui/consent.css`, `ui/consent.ts`                                                                    | Done (#405, for #402).                                                                                                                                                                                                                                   |
| 6    | Preferences, with the rows that exist today | new `ui/preferences.html` and `ui/preferences.ts`; the sidebar of every converted page                                  | Done (#401, for #393). Each row marked "New" under "Later" is its own later change.                                                                                                                                                                      |
| 7    | Help                                        | new `ui/help.html` and `ui/help.ts`; `scripts/build-help.mjs`; the sidebar of every converted page                      | Done (#404, for #395). See "Later" for what is missing.                                                                                                                                                                                                  |
| 8    | Clean up                                    | remove `ui/styles.css`, the old stylesheets, `ui/index.html`'s link to them, the prototypes                             | Nothing, now that steps 1 to 7 are done. The dark-scheme and light-scheme blocks in `ui/styles.css` (#316, #322) go with the file.   |
| 9    | "Waiting for work" in place of "Idle"       | `crates/forager-core/src/status.rs`, `ui/simple-view-model.ts`, `ui/relay-status.ts`, and the tests that quote the word | Nothing. The rename is still to do: `mode_label` in forager-core's `status` module, `MODE_LABEL` in `ui/simple-view-model.ts` and `MODE_LABEL` in `ui/relay-status.ts` all still say "Idle" (#388 edited these files but was a different change). |
| 10   | The page a new window opens on              | `src-tauri/tauri.conf.json`, `src-tauri/src/main.rs`, `src-tauri/src/tray.rs`                                           | Nothing, now that steps 1 and 2 are done.                                                                                                                                                                                                                |

Notes on the steps:

- **Step 1 brought the shell with its first page.** The sidebar is plain
  HTML repeated in each page, so the layout needs no script. Status,
  Relay settings, Activity, Hives, Your relays, Preferences, Help and Feedback
  have it. The next page that takes it adds a test to
  `ui/build.test.ts` that the sidebar markup of every app page is the same
  apart from `aria-current`. Today the sidebar has six links: Status,
  Activity, Hives, Preferences, Help and Feedback. `ui/simple-view-cards.ts` fills `.sidebar-status`
  itself; the next page needs the same from the state a page can ask for
  (`get_state`) and be told about (the `forager://state` and
  `forager://disconnected` events), so move that part to a small shared
  script then.
- **The converted Status page keeps the word "Idle".** The prototypes say
  "Waiting for work", and step 9 brings that to the app. The words for each
  mode are in three places that match: `mode_label` in forager-core's
  `status` module, which names the window title and the status icon's
  tooltip and first menu line; `MODE_LABEL` in `ui/simple-view-model.ts`,
  which names the banner, the page's title and the line a screen reader
  hears; and `MODE_LABEL` in `ui/relay-status.ts`, which names what each
  named relay is doing. Step 9 changes all three in one change, so the
  window never says two things.
- Step 3 depends on no other step and can go at any time.
- **Step 10 needed steps 1 and 2**, because it sends a new window to the
  converted Status page or the converted Welcome page. Today the main
  window always opens on `first-run.html`: `tauri.conf.json` names that
  page, and `main.rs` and `tray.rs` build the window from that entry.
- `tests/ui/dark-contrast.spec.ts` and `tests/ui/light-contrast.spec.ts`
  open the Welcome, Permissions, Choose a hive and Status pages. Steps 3
  and 4 must keep those tests passing.
- No document names the spec files of `tests/ui/` one by one. The
  End-to-end tests section of [building.md](../building.md) says the CI
  suite runs every `*.spec.ts` file there, so a step that adds a spec file
  needs no change to any document.

## Decisions

These were open questions while the prototype was made. They are decided.

1. **Consent on the Hives page.** Nothing may start before the contributor
   agrees to the statement, once for every hive and AI tool. The statement
   comes after Welcome, before a hive is chosen. While consent is missing all
   the same, the "Your hive" card shows the sentence "Before any task runs,
   read and agree to what Forager will do." and its primary button is "Read
   what Forager will do" in place of Start. No prototype page shows this
   state.
2. **"Setup checks" in Preferences when a check fails.** The description
   names what is missing, and the button reads "Open setup checklist" and
   opens the Welcome page.
3. **Model for a hive that gives patterns instead of names.** A select,
   as for every hive. Forager asks the hive about the Claude models it knows
   and lists those the hive accepts. The last entry, "Another model…",
   shows a text field for any other name. "Choose a hive" does this today
   (#356).
4. **The words for no role.** "None, general work", and under the field
   "Leave the role empty to take general work." The mock-up said "Any" and
   "Any role"; a relay without a role takes general work, not any role.
5. **The page a new window opens on.** Status when the setup checks pass
   and a hive is chosen; otherwise Welcome. This is step 10.
6. **"Idle" becomes "Waiting for work"** in the banner, the window title
   and the status icon. This is step 9, a change of its own.
7. **The colours, the font and the corners.** Those of the mock-up are
   replaced by those of a hive's own pages (#888). The token table of
   [app-window.md](app-window.md) has the values, and says which are
   stronger than the hive's and why.

## Later

Things the mock-up shows that the app has no data, setting or command for
today. Each is a change of its own and none blocks the steps above: until
it exists, the page leaves the control out.

### Preferences, control by control

| Control                      | Today                                                                                                                                                                                                                                                                                                                                         |
| ---------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Start Forager when I sign in | Half exists. The setting (`start_at_login`), the command that saves it (`update_settings` passes it to the service, the only writer of the settings file) and the code that adds and removes the login entry exist. New: the control on the page.                                                                                                                          |
| Show the status icon         | New. There is no setting. The icon shows whenever the desktop has a tray; its menu has a line that repeats the state, then "Open Forager", "Restart service" and "Hide status icon" (which closes the window process), and no Pause.                                                                                                          |
| Keep for myself              | Exists, on "Choose a hive". The setting (`quota_reserve_percent`, 20 at first) and the command (`update_settings`).                                                                                                                                                                                                                           |
| Model                        | Exists, on "Choose a hive". The setting (`relay_models`, which keeps a model and an effort for each hive), the command (`set_relay_model`, for the chosen hive) and the list of models the hive accepts (`offered_models`). Start gives the saved choice to the relay. New: the row, which has to say that the choice is for the chosen hive. |
| Effort                       | Exists, saved together with Model.                                                                                                                                                                                                                                                                                                            |
| Role                         | Exists. The setting (`relay_roles`) and the command (`set_relay_role`). It is typed, not picked (up to 64 letters, digits, `-` or `_`), because a hive's owner makes up the role names, so the prototype shows a text field where the mock-up drew a select with "Any role".                                                                  |
| Run containers with          | New. There is no setting. hivectl uses Docker whenever it is installed, unless the `HIVE_CONTAINER_RUNTIME` variable names a runtime; Forager sets that variable to `podman` when Docker cannot run containers and Podman can.                                                                                                                |
| Setup checks, "Check again"  | Exists (`run_setup_checks_cmd`), on the Welcome page only. New: the summary sentence ("All four are ready.") and what the row does when a check fails; see "Decisions".                                                                                                                                                                       |
| Permissions, "View"          | Exists (`open_permissions`).                                                                                                                                                                                                                                                                                                                  |
| Logs, "Open folder"          | New. Forager writes `forager.log.<date>` files, but no command opens their folder.                                                                                                                                                                                                                                                            |
| Skin                         | Exists (#888), and is not in the mock-up: the page grew a row list of its own for it. The setting (`skin`, `of-the-hive` for the hive's own, which is saved as no choice) and the command (`update_settings`) exist; only the browser version shows the control, for the desktop window keeps Forager's own look.                              |
| Forager, version             | New on a page. The version is known to the service (it sends it to the hive) but no page shows it.                                                                                                                                                                                                                                            |
| Forager, "Check for updates" | Half exists. The service checks by itself and the state says when a newer version is out, when the running one was withdrawn and when the check keeps failing. New: a command to check now.                                                                                                                                                   |

### Status

- **Hand back** while working. Today a task goes back to the hive after a
  long pause, or with "Hand the task back and stop now" under "Stop
  contributing", which also stops the relay. No command hands a task back and
  lets the relay go on.
- **"Change" in the usage card.** It goes to Preferences, so step 6 adds it.
- **Relay** in Details. The page does not show the relay's name there.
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
- **Model as a select.** Today's page has it (#356). The prototype lacks its
  first entry, "Choose a model", and its last, "Another model…"; keep both.
- **"Your choice is accepted."** New sentence, for a model and effort that
  pass the hive's check. When the choice does not pass, the page gives the
  reason.

### Help

- Three of the five topics exist. `scripts/build-help.mjs` turns
  `docs/getting-started.md`, `docs/troubleshooting.md` and
  `docs/permissions.md` into pages in `dist/help/`, and "Help with this
  page" on each app page names its page and section (`data-help-page` and
  `data-help-section`). "Choosing a hive" is a section of Getting started,
  not a page. "How Forager works" is missing: it needs
  `docs/architecture.md` as a page, and the build refuses the fenced code
  in that document today.
- The Help page has those three topics. The documents are long, so the
  topics stay in view while they scroll, and a table is shown as one list for
  each row.

### Sidebar

- The status at the foot is on the Status page only. The data for the other
  pages is there; they need the small shared script named in the notes on
  the steps.
