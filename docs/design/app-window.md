# The app window design

This document describes the look Forager's windows are moving to: one app
window with a sidebar, a first-run Welcome window and a Permissions window.
It is written so that a page can be built from the words alone.

The pages of the running app move to it one at a time. It exists as:

- `ui/app.css`: the one stylesheet for the new look.
- `ui/prototype/app-*.html`: nine static pages that show it. They have no
  script and no data; every value on them is a sample.
- `tests/ui/app-prototype.spec.ts`: the browser tests that hold the pages
  to the rules below.

To look at the pages, build and serve the UI the way the browser tests do
(`npm run build`, then `npx serve dist -l 5173`) and open
`http://localhost:5173/prototype/app-status.html`. The sidebar links lead
to the other pages; the Welcome and Permissions pages are opened by name.

Later issues that convert a real page should say "make page X look like
prototype Y" and name the classes from this document.

What each page shows, how today's pages become the new ones, the order of
the conversion and what has been decided are in
[The app window design: pages and conversion](app-window-pages.md).

## Rules every page keeps

- The page loads `app.css`. A page may also load one small stylesheet of its
  own, after `app.css`, with only the rules that `app.css` lacks.
- A page with a control that its script hides needs
  `[hidden] { display: none !important; }` in that stylesheet, because `.btn`
  sets `display` and would show a hidden button.
- A page must not load `styles.css` and `app.css` together: `app.css` styles
  `body`, headings and links directly.
- No inline `style` attribute, no `<style>` element and no `url()` in CSS.
  The app's content security policy (`default-src 'self'` in
  the local server’s policy) refuses inline `style` attributes and any
  `url()` that is `data:` or on another site; a stylesheet with no `url()`
  at all cannot get that wrong. Icons are inline `<svg>` in the page. A
  value that changes while the app runs (the usage bar, a check's state) is
  an attribute the script sets, never a style string.
- The layout needs no script. A page with its script removed still shows
  the sidebar, the header and its cards in the right places.
- Controls are real: `<button>`, `<a>`, `<select>`, `<input>`,
  `<input type="checkbox" role="switch">`, `<details>`, `<meter>`. No
  `<div>` is given a control's role.
- Every control shows the focus ring (2px, `--focus-ring`, 2px away from
  the control) when reached with the keyboard.
- Buttons, navigation links, selects, fields, switches and disclosure
  headings are at least 32px high. A link inside a sentence is text and
  has no size of its own.
- One `h1` per page, `lang="en"` on `<html>`, a `<title>`, and every piece
  of content inside a landmark (`<header>`, `<nav>`, `<main>`).
- Text reaches 4.5:1 against its background and control borders, icons that
  carry meaning and the focus ring reach 3:1, in the light and in the dark
  scheme, in every [skin](#skins) too. The system accent colour is not
  used anywhere: white text on an accent the desktop chose cannot be
  promised to reach 4.5:1.
- State is never shown by colour alone. Each state also has its own words
  and its own shape (tick, cross, ring, bars).

## Window structure

### The app window

The main window opens at 800 x 600 and can shrink to 600 x 500
(the local server’s policy).

`<body class="app">` is a two-column grid that fills the window and never
scrolls itself:

- **Sidebar** (`<header class="sidebar">`), on the left, with its own
  background and a focusable separator on its right edge. The width defaults
  to 188px and can be set between 160px and half the window width by dragging
  the separator or using its keyboard controls. The browser stores the
  chosen width across pages. From top to bottom:
  1. The name (`.sidebar-brand`): the app's icon, the bee on the hexagon (`.sidebar-brand-mark`),
     and "Forager".
  2. The sections, a `<nav aria-label="Sections">` holding a list of
     `.nav-item` links in this order: Status, Activity, Hives,
     Preferences, Help, Feedback.
     The link of the page being shown has `aria-current="page"`.
  3. "Quit Forager", a `.nav-item` link too, but outside the `<nav>`: it is
     not a section. It leads to the Status page, which asks before it quits
     (`simple-view.html#quit`). The prototypes do not draw it.
  4. At the foot, a clock (`.sidebar-clock`) shows the time and date in the
     computer's locale and time zone. Clock updates are silent for screen readers.
  5. Below the clock, what Forager is doing (`.sidebar-status`): a small mark
     and two short lines, the state ("Waiting for work", "Working on a
     task", "Paused") and the hive's name, or an added relay's name while it
     starts and no other added one runs. Every page shows it.
- **Main** (`<main class="main">`) takes the rest. It has 18px of space
  above, 24px at the sides and 20px below, and stacks its children 12px
  apart. When the content is taller than the window, main scrolls and the
  sidebar stays where it is.

Main starts with the page header (`.page-header`): the page's name as the
`h1` on the left and the page's tools on the right. On every page but Help
the tool is "Help with this page", a link drawn as a button. In the app it
opens the Help window at the section about the page it is on, with or
without the sidebar. The page stays as it is, with what was typed, ticked or
started there, so the two can be read side by side. If the window cannot be
opened, a line under the header says so. "Help" in the sidebar is the Help
page inside the app window. In the prototypes it leads to the top of `app-help.html`. On the Help page the
tool is the button "Open in a separate window".

**Below 720px wide the sidebar shows icons and the time.** It becomes 52px wide,
and the date and resize separator are hidden. The saved width takes effect
again when the window is wide enough. The words "Forager", the section names
and the two status lines are hidden from view but stay in the page, so each
link keeps its name for a screen
reader and for the `title` tooltip. Main's side padding drops to 16px. This
was chosen over a narrower sidebar with words because the Hives page needs
the width: at 600px a sidebar with words would leave main 412px, and
364px of that for its content.

### A window without a sidebar

The Welcome page (first run, before there is anything to navigate to) and
the Permissions window (its own window, 700 x 600, a size set by
`open_permissions` in `crates/forager-web/src/commands.rs`) have no sidebar.

`<main class="window">` is a column that fills the window:

- `.window-body` scrolls when it has to. It holds the page header (the
  `h1`, one line of explanation under it as `.page-subtitle`, and "Help
  with this page" on the right), then the content. Padding is 22px above,
  20px below and 32px at the sides (16px at the sides below 720px).
- `.action-bar` stays at the bottom and does not scroll. It has a line
  above it. Buttons on its left are secondary actions; `.action-bar-end` on
  the right holds a short note and the main action.

The Permissions page turns this around in its own stylesheet
(`ui/permissions.css`): the page is one long text to read, so the document
(`html`) scrolls — `.window` grows with the content and `.window-body`
overflows visibly — and `.action-bar` is sticky at the bottom of the
viewport (`position: sticky; inset-block-end: 0`), so Close stays in view
while the cards scroll behind it. Page Down and the arrow keys then work as
soon as the window opens, before anything in it has the focus, and
`scroll-padding-block-end` on `html` keeps a control reached with Tab
visible above the bar. A window whose content fits, like Welcome, keeps the
structure above as `app.css` gives it.

## Tokens

All colours are custom properties on `:root` in `ui/app.css`: the light
values first, the dark values in `@media (prefers-color-scheme: dark)`.
`color-scheme: light dark` is set, and `body` sets its background and text
colour itself.

The colours, the font and the corners are those of a hive's own pages in their
normal look (`src/pkg/dashboard/static/tokens.css` in hivecommons/hive), so
that Forager and the hive it works for look like one thing. Where a hive's
value is too faint for the rules above, Forager's is stronger; those are listed
under the table.

The last column gives the measured contrast as light / dark. Text pairs
need 4.5; pairs marked "shape" are borders, icons and fills, and need 3.

| Token                       | Light     | Dark      | Used for                                                                                      | Contrast, light / dark                                                                                                                 |
| --------------------------- | --------- | --------- | --------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| `--page`                    | `#f7f8fa` | `#080b0f` | Background of the window and of main                                                          | background                                                                                                                             |
| `--sidebar`                 | `#eef1f5` | `#0d1218` | Background of the sidebar                                                                     | background                                                                                                                             |
| `--surface`                 | `#ffffff` | `#121922` | Background of cards, row lists and the check list                                             | background                                                                                                                             |
| `--field`                   | `#ffffff` | `#080b0f` | Background of selects, text fields and the switch when off                                    | background                                                                                                                             |
| `--hover`                   | `#e4e9f0` | `#17212d` | Background of a secondary button or a section link under the pointer                          | background                                                                                                                             |
| `--nav-current`             | `#ffffff` | `#17212d` | Background of the current section link                                                        | background                                                                                                                             |
| `--disabled-surface`        | `#e6eaf0` | `#17212d` | Background of a disabled button, list                                                         | background                                                                                                                             |
| `--meter-track`             | `#d9e0e8` | `#263545` | The unfilled part of the usage bar                                                            | background                                                                                                                             |
| `--border`                  | `#d9e0e8` | `#1f2b39` | Lines that only separate: card edges, row dividers, the sidebar edge                          | decoration, no minimum                                                                                                                 |
| `--control-border`          | `#768393` | `#64778d` | The edge of a button, select, field, switch; the switch thumb when off                        | shape, on surface 3.86 / 3.84, on page 3.63 / 4.29, on field 3.86 / 4.29, on danger-surface 3.30 / 3.10                                |
| `--focus-ring`              | `#2563eb` | `#80bfff` | The keyboard focus ring                                                                       | shape, on page 4.86 / 10.15, on surface 5.17 / 9.10, on sidebar 4.56 / 9.68, on nav-current 5.17 / 8.37, on danger-surface 4.42 / 7.35 |
| `--text`                    | `#111827` | `#f6f8fb` | Headings, labels, values                                                                      | on page 16.69 / 18.53, on surface 17.74 / 16.62, on sidebar 15.66 / 17.67, on field 17.74 / 18.53, on danger-surface 15.18 / 13.41     |
| `--text-secondary`          | `#111827` | `#f6f8fb` | Running text in cards, secondary button text                                                  | on page 16.69 / 18.53, on surface 17.74 / 16.62, on hover 14.54 / 15.28                                                                |
| `--text-muted`              | `#4b5563` | `#a8b3c2` | Descriptions, hints, placeholders; the arrows of selects and disclosures                      | on page 7.11 / 9.29, on surface 7.56 / 8.33, on sidebar 6.67 / 8.86, on field 7.56 / 9.29, on danger-surface 6.47 / 6.72               |
| `--nav-text`                | `#4b5563` | `#a8b3c2` | Section links that are not current                                                            | on sidebar 6.67 / 8.86, on page 7.11 / 9.29, on hover 6.19 / 7.66                                                                      |
| `--nav-current-text`        | `#111827` | `#f6f8fb` | The current section link                                                                      | on nav-current 17.74 / 15.28                                                                                                           |
| `--link`                    | `#2563eb` | `#80bfff` | Links; card titles; the bar at the current section link                                       | on page 4.86 / 10.15, on surface 5.17 / 9.10                                                                                           |
| `--disabled-text`           | `#4b5563` | `#a8b3c2` | Text of a disabled button, list                                                               | on disabled-surface 6.26 / 7.66                                                                                                        |
| `--primary`                 | `#9a5f0b` | `#f4c75f` | Background of the primary button                                                              | shape, on surface 5.23 / 11.10, on page 4.92 / 12.38, on danger-surface 4.48 / 8.95                                                    |
| `--primary-hover`           | `#844f06` | `#f7d484` | The primary button under the pointer                                                          | shape, on surface 6.77 / 12.38, on page 6.37 / 13.81                                                                                   |
| `--on-primary`              | `#ffffff` | `#080b0f` | Text on the primary button                                                                    | on primary 5.23 / 12.38, on primary-hover 6.77 / 13.81                                                                                 |
| `--accent-fill`             | `#2563eb` | `#80bfff` | The switch when on; the filled part of the usage bar                                          | shape, on surface 5.17 / 9.10, on meter-track 3.88 / 6.45                                                                              |
| `--switch-thumb`            | `#ffffff` | `#080b0f` | The switch thumb when on                                                                      | shape, on accent-fill 5.17 / 10.15                                                                                                     |
| `--brand`                   | `#b45309` | `#f59e0b` | The hexagon in the prototypes                                                                 | shape, on sidebar 4.43 / 8.76                                                                                                          |
| `--success`                 | `#15803d` | `#74df9a` | "Ready", "Signed in", "Chosen", "Your choice is accepted"; the tick; the waiting mark         | text on surface 5.02 / 10.75, on page 4.72 / 11.98; shape on success-surface 4.38 / 7.89, on sidebar 4.43 / 11.43                      |
| `--success-surface`         | `#e8f2ec` | `#203533` | The circle behind the banner icon while waiting                                               | background                                                                                                                             |
| `--success-border`          | `#16a34a` | `#74df9a` | The edge of the "Chosen" chip                                                                 | decoration, no minimum                                                                                                                 |
| `--info`                    | `#2563eb` | `#80bfff` | The banner icon and the sidebar mark while working                                            | shape, on info-surface 4.49 / 6.92, on sidebar 4.56 / 9.68                                                                             |
| `--info-surface`            | `#e9effd` | `#213041` | The circle behind the banner icon while working                                               | background                                                                                                                             |
| `--warning`                 | `#8f5606` | `#d29922` | The banner icon and sidebar mark while paused; the reserve marker; the usage bar past reserve | shape, on warning-surface 5.26 / 5.62, on sidebar 5.29 / 7.45, on surface 6.00 / 7.00, on meter-track 4.51 / 4.96                      |
| `--warning-surface`         | `#f6efe6` | `#2d2b22` | The circle behind the banner icon while paused                                                | background                                                                                                                             |
| `--danger`                  | `#dc2626` | `#ff7e7e` | The cross of a failing check; the banner icon when Forager needs attention                    | shape, on danger-surface 4.13 / 5.80, on sidebar 4.26 / 7.64                                                                           |
| `--danger-text`             | `#b91c1c` | `#ff7e7e` | "Signed out", "Missing", the line that says how to fix a check                                | on danger-surface 5.54 / 5.80                                                                                                          |
| `--danger-surface`          | `#fce9e9` | `#33272f` | Background of a failing check's row                                                           | background                                                                                                                             |
| `--chip-process-surface`    | `#fef3c7` | `#7c2d12` | Background of the "process" chip                                                              | background                                                                                                                             |
| `--chip-process-text`       | `#92400e` | `#fed7aa` | Text of the "process" chip                                                                    | on chip-process-surface 6.37 / 6.92                                                                                                    |
| `--chip-filesystem-surface` | `#dbeafe` | `#1e3a5f` | Background of the "filesystem" chip                                                           | background                                                                                                                             |
| `--chip-filesystem-text`    | `#1e40af` | `#bfdbfe` | Text of the "filesystem" chip                                                                 | on chip-filesystem-surface 7.15 / 8.10                                                                                                 |
| `--chip-network-surface`    | `#fce7f3` | `#831843` | Background of the "network" chip                                                              | background                                                                                                                             |
| `--chip-network-text`       | `#9d174d` | `#fbcfe8` | Text of the "network" chip                                                                    | on chip-network-surface 6.71 / 6.98                                                                                                    |
| `--chip-ipc-surface`        | `#e9d5ff` | `#4c1d95` | Background of the "ipc" chip                                                                  | background                                                                                                                             |
| `--chip-ipc-text`           | `#6b21a8` | `#e9d5ff` | Text of the "ipc" chip                                                                        | on chip-ipc-surface 6.41 / 8.05                                                                                                        |

These values differ from the hive's. This is decided: the hive's own values
missed the contrast above, and the ones in the table stay.

- `--control-border`: the hive's line colours reach 1.4:1 on a dark card and
  2.0:1 on a light one.
- `--success`, `--warning` and `--danger-text` in the light scheme are a shade
  darker, because Forager also writes small text in them, on a tint.
- `--on-primary` and `--switch-thumb` are dark in the dark scheme: the yellow
  button and the light blue switch are too light for white.

### Skins

In the browser every page loads `skin.css` after `app.css`. The server writes
it (`crates/forager-core/src/skin`): new values for the colours above except
the permission chips and `--brand`, and for `--font-ui`, `--radius-card` and
`--radius-control`. The skin is the one of the hive Forager works for, or the
one chosen in Preferences. Without one the file sets nothing, and the page has the
values of `app.css`. An open page puts on another skin at once; the page of a
live session does when it is loaded again.

- Only plain colours, font names and corner sizes are read from a hive, and the
  file is written from what was read. A hive's free CSS and its layout have no
  effect, so a page may count on its own structure in every skin.
- Every colour is moved towards black or white until it has the contrast of the
  table on each background it is used on. A skin for which that cannot be done
  is not worn.
- A page must use a colour only on the backgrounds the table names, or it may be
  too faint in a skin while it can be read in Forager's own look.
- What has fixed colours, such as the screen of a session and the squares behind
  the logos of the AI tools, keeps them.

### Type

The font is `--font-ui`: Inter where it is installed, else the system's.
Forager loads no font file. Sizes are in `rem`, so they follow the reader's font size; the pixel values below are at
the usual 16px.

| Use                                        | Size     | Line height | Weight |
| ------------------------------------------ | -------- | ----------- | ------ |
| Page title (`h1`)                          | 28px     | 32px        | 700    |
| Status banner title                        | 17px     | 23px        | 600    |
| Card title                                 | 18px     | 24px        | 700    |
| Section title                              | 17px     | 22px        | 700    |
| Check title                                | 15px     | 20px        | 600    |
| Body, row label, section link              | 14px     | 19px        | 400    |
| Button, select, field, card text           | 13px     | 18px        | 400    |
| Large button (`.btn-large`)                | 14px     | 18px        | 400    |
| Primary button (`.btn-primary`), any size  | as above | 18px        | 700    |
| Action bar note                            | 13px     | 18px        | 400    |
| The reason on a permission card, help text | 14px     | 21px        | 400    |
| Description, hint, banner note             | 12.5px   | 17px        | 400    |
| Field tag                                  | 12px     | 16px        | 600    |
| Chip (11px for the permission kinds)       | 11.5px   | 16px        | 600    |

Corners are two custom properties: `--radius-card` (12px) on cards and lists,
`--radius-control` (6px) on buttons, selects, fields, tiles and section links.
Chips have 9px, and small parts that are neither a card nor a control, such as the
permission chips, the bars and the boxes to tick, 2px to 5px. The switch is a pill.

## Components

Each component is a class in `ui/app.css`. The markup below is the whole
pattern; the prototype pages show it filled in.

### Section link: `.nav-item`

```html
<li>
  <a class="nav-item" href="app-hives.html" title="Hives" aria-current="page">
    <svg class="icon" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">…</svg>
    <span class="sidebar-text">Hives</span>
  </a>
</li>
```

34px high, icon then name. `aria-current="page"` gives it the current
background, the current text colour, weight 600 and a 3px bar in `--link`
at its left edge. `.sidebar-text` marks
the words that are hidden when the sidebar collapses. `.nav-item-small`
(32px, 13px text) is the same link for the list of help topics, where the
current topic has `aria-current="true"`.

`.icon` is a line icon: no fill, a 1.6px stroke in the text colour (2px in
the status banner), round ends. Its size is the `width` and `height` of the
`<svg>`: 16px in section links and buttons, 13px in the search field, 20px
in the status banner.

### Sidebar status: `.sidebar-status`

```html
<p class="sidebar-status" data-kind="idle">
  <svg class="sidebar-status-mark" width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
    …
  </svg>
  <span class="sidebar-text">Waiting for work<br />hivecommons hive</span>
</p>
```

`data-kind` is one of the kinds the app already has (`idle`, `working`,
`paused`, `attention`, `disconnected`) and picks the mark's colour. The
mark's shape differs too: a ring while waiting, a filled dot while working,
two bars while paused.

### Page header: `.page-header`

```html
<header class="page-header">
  <div class="page-heading">
    <h1 class="page-title">Status</h1>
    <!-- windows without a sidebar only: -->
    <p class="page-subtitle">One line that says what the page is for.</p>
  </div>
  <div class="page-tools">
    <a class="btn" href="…"><svg class="icon" …>…</svg><span>Help with this page</span></a>
  </div>
</header>
```

The tools wrap under the title when the window is too narrow for both.

`.section-title` is the heading above a card or a list ("General", "Your
hive"). It is an `h2`.

`.toolbar` is a row of filters under the header: a `.toolbar-label`, a
select, and a `.search` field that takes the remaining width.

### Card: `.card`

```html
<section aria-labelledby="your-hive-title">
  <h2 class="section-title" id="your-hive-title">Your hive</h2>
  <div class="card">
    <div class="card-header">
      <h3 class="card-title">hivecommons hive</h3>
      <span class="chip chip-success">Chosen</span>
      <span class="card-meta">No open work right now</span>
    </div>
    <p class="card-text">One or two sentences.</p>
    <p class="hint card-hint">A hint under the card's content.</p>
  </div>
</section>
```

A bordered box on `--surface` with 12px and 14px of padding. Under a
section title the box is a `<div>`, as above. A card that names itself is
the landmark: `<article class="card" aria-labelledby="…">` with the id on
its `.card-title` (the permission cards), or `<section class="card" …>`
(the status banner, the usage card, a stat).
`.card-text-large` is for a card whose text is the point of the page (the
reason on a permission card). `.card-stack` stacks cards 10px apart.

A **stat** is a small card with a label over a value, used side by side in
a `.stat-row`:

```html
<div class="stat-row">
  <section class="card stat" aria-labelledby="hive-title">
    <h2 class="stat-label" id="hive-title">Hive</h2>
    <p class="stat-value">hivecommons hive</p>
    <p class="stat-note"><a href="…">Choose another</a></p>
  </section>
</div>
```

### Row list: `.row-list` and `.row`

```html
<div class="row-list">
  <div class="row">
    <div class="row-text">
      <label class="row-label" for="reserve">Keep for myself</label>
      <p class="row-desc" id="reserve-desc">Forager stops taking tasks when this much is left.</p>
    </div>
    <span class="select"
      ><select id="reserve" aria-describedby="reserve-desc">
        …
      </select></span
    >
  </div>
  <div class="row">…</div>
</div>
```

One bordered box, rows at least 50px high with a line between them. Each
row has its text on the left and one control on the right. When the control
is a button, or a link drawn as one, the label is a
`<p class="row-label" id="x-label">`, the description has `id="x-desc"` and
the control has `aria-describedby="x-label x-desc"`, so "View" is read with
"Permissions" and its description. A list of things (hives) is a `<ul class="row-list"
role="list">` of `<li class="row">`; there the label is a heading with
`.row-label-strong`, the description may have `.truncate` to stay on one
line, and a `.row-meta` note ("62 open tasks") sits before the button.

### Finished tasks: `.work`

A `<ul class="row-list work" role="list">` that `ui/activity-list.ts` builds,
for the Activity page and "Recent work" on Status. Each `<li class="row">`
has a `data-kind` and starts with an 18px mark (`.icon`, with `role="img"`
and the kind as its name): a tick in `--success` for `done`, an arrow back in
`--warning` for `back`, a cross in `--danger` for `failed`, a dash in
`--text-muted` for `other`. Then the task (`.row-label`), how it ended and its
time and model (two `.row-desc`), and when it ended (`<time class="row-meta">`).
A pull request is a link with its number in the text.

When there is no list, a `.card.work-none` stands in its place with one
sentence, a `.hint` where that helps, and what to do about it in
`.work-actions`: "Try again", or a link. `.work-head` is a section title with
a link beside it, and `.work-summary` the line under it.

### Buttons: `.btn`

```html
<button class="btn" type="button">Pause</button>
<button class="btn btn-primary" type="button">Start</button>
<button class="btn btn-large btn-primary" type="button" aria-describedby="continue-hint" disabled>
  Continue
</button>
<a class="btn" href="…">View</a>
```

- `.btn` alone is the secondary button: 32px high, a `--control-border`
  edge, no fill.
- `.btn-primary` is the one main action of a card or a page: filled with
  `--primary`, white text, weight 600. Use at most one per card.
- `.btn-medium` (36px) is for the status banner; `.btn-large` (40px) is for
  the action bar and the action inside a failing check.
- Disabled (`disabled` on a `<button>`): `--disabled-surface`, no edge,
  `--disabled-text`. A disabled button always has a sentence near it that
  says why, tied to it with `aria-describedby`.
- An `<a class="btn">` is a link that goes to another page and looks like a
  button.

### Select, text field, search

```html
<span class="select"
  ><select id="effort">
    …
  </select></span
>

<input class="field" type="text" id="role" />

<span class="search">
  <svg class="icon" width="13" height="13" viewBox="0 0 13 13" aria-hidden="true">…</svg>
  <input class="field" type="search" placeholder="Search hives" aria-label="Search hives" />
</span>
```

All are 32px high with a `--control-border` edge on `--field`. The
`.select` wrapper draws the arrow; the list that opens is the desktop's
own. `.field-small` is a field 112px wide.

A control with its label above it is a `.labelled` block, and several of
them side by side are a `.field-row` (it wraps; `.field-row-end` pushes the
last item, usually the primary button, to the right):

```html
<div class="field-row">
  <div class="labelled">
    <label for="model">Model</label>
    <span class="select"
      ><select id="model">
        …
      </select></span
    >
  </div>
  <button class="btn btn-primary field-row-end" type="button">Start</button>
</div>
```

### Switch: `.switch`

```html
<input
  class="switch"
  type="checkbox"
  role="switch"
  id="stop-after"
  aria-describedby="stop-after-desc"
/>
```

A real checkbox drawn as a 40 x 24 track inside a 40 x 32 box. Off: an
outlined track with a grey thumb on the left. On: a filled track with a
white thumb on the right. It always sits at the end of a `.row` whose
`<label>` names it.

### Chip: `.chip`

```html
<span class="chip">Joined</span>
<span class="chip chip-success">Chosen</span>
<span class="chip chip-process">process</span>
```

A short word beside a title. `.chip-success` is green. `.chip-process`,
`.chip-filesystem`, `.chip-network` and `.chip-ipc` are the four kinds of
permission: 4px corners, upper case, each with its own colour pair.

### Status banner: `.status-banner`

```html
<section class="card status-banner" data-kind="working" aria-labelledby="state-title">
  <span class="status-banner-icon" aria-hidden="true"
    ><svg class="icon" width="20" height="20" …>…</svg></span
  >
  <div class="status-banner-text">
    <h2 class="status-banner-title" id="state-title">Working on a task</h2>
    <div class="task">
      <div class="status-banner-detail">
        <a id="task-link" href="…">
          <dl>
            <dt class="visually-hidden">Repository</dt>
            <dd>hivecommons/hive</dd>
            <dt class="visually-hidden">Working on</dt>
            <dd>#1234</dd>
          </dl>
        </a>
      </div>
      <dl class="status-banner-note">
        <dt>Running for</dt>
        <dd>12 min</dd>
      </dl>
    </div>
  </div>
  <div class="status-banner-actions">
    <button class="btn btn-medium" type="button">Pause</button>
  </div>
</section>
```

The first card on the Status page. A 40px round icon, the state in words,
one line of detail, an optional smaller note, and the actions for this
state on the right. While a task runs, the detail line is the repository
and the issue or pull request, as one link to it on GitHub: the link
(`#task-link`) is as wide as its words, and loses its `href` and reads as
plain text when the hive sends no address for the task
(`ui/simple-view-cards.ts`). The note says how long the task has run.
`data-kind` picks the icon's colours:

| `data-kind`    | Icon          | Colours                                | Title             | Actions          |
| -------------- | ------------- | -------------------------------------- | ----------------- | ---------------- |
| `idle`         | clock         | `--success` on `--success-surface`     | Waiting for work  | Pause            |
| `working`      | play triangle | `--info` on `--info-surface`           | Working on a task | Hand back, Pause |
| `paused`       | two bars      | `--warning` on `--warning-surface`     | Paused            | Resume (primary) |
| `attention`    | not drawn yet | `--danger` on `--danger-surface`       | Needs attention   | the fix          |
| `disconnected` | not drawn yet | `--text-muted` on `--disabled-surface` | Not connected     | Restart service  |

While a relay starts, a `working` banner with a turning ring
(`.busy-ring`) in place of the play triangle stands on the Status, Choose a
hive and Your relays pages (`ui/slow-start.ts`), from the moment the start
was asked for: "Downloading what the relay
needs" or "Starting the relay", what is downloaded, the time so far, and
Cancel. The title names a relay that is not the hive's own. A bar (`.pull`) with
the size and the percentage stands above the time when `starting.pull` says how
much is downloaded; without it the time says that how much is left is not
known. Once all of it is downloaded, the text says that it is being unpacked.
The ring does not turn when the desktop asks for reduced motion.
The card needs `starting` in the service's state; a service that does not
send it shows no card, and the pages say nothing of the start.

The last two have no prototype page. `attention` has its colours in
`app.css`. `disconnected` has no rule of its own: it shows the colours
every banner icon starts with, which are the ones in the table.

### Usage meter: `.usage-meter`

```html
<section class="card" aria-labelledby="usage-title">
  <div class="usage-header">
    <h2 class="usage-title" id="usage-title">Claude usage</h2>
    <p class="usage-value" id="usage-value">28% left</p>
  </div>
  <div class="usage-meter">
    <meter
      min="0"
      max="100"
      high="80"
      value="72"
      aria-labelledby="usage-title"
      aria-describedby="usage-value usage-note"
    >
      72% used
    </meter>
    <span class="usage-meter-reserve" aria-hidden="true"></span>
  </div>
  <p class="hint" id="usage-note">
    Forager stops taking tasks when 20% is left, so the rest stays yours. <a href="…">Change</a>
  </p>
</section>
```

An 8px bar. `value` is the share already used, so the bar fills from the
left. `high` is 100 minus the reserve: past it the browser itself draws the
fill in `--warning`. The marker is a 2px line that stands 3px above and
below the bar where Forager stops; its place is `100% - var(--reserve)`,
and `--reserve` is 20% unless the page's script sets another value on
`.usage-meter` with `style.setProperty("--reserve", …)`, which the content
security policy allows.

### Disclosure: `.disclosure`

```html
<details class="disclosure">
  <summary>Details</summary>
  <div class="disclosure-body">…</div>
</details>
```

A `<details>` with a 32px heading and a small arrow that turns when it
opens. `class="disclosure card"` makes the whole thing a card (the Details
of the Status page). `.facts` is a `<dl>` of name and value pairs for the
body, names 120px wide in `--text-muted`.

### Check list: `.check-list` and `.check`

```html
<ul class="check-list" role="list" aria-label="Setup checks">
  <li class="check" data-check="github_signin" data-state="failing">
    <span class="check-icon" aria-hidden="true"></span>
    <div class="check-content">
      <h2 class="check-title">GitHub Sign-In</h2>
      <p class="check-desc">Required to open pull requests and comments on your behalf.</p>
      <p class="check-fix">Sign in to GitHub in your browser.</p>
      <button class="btn btn-large btn-primary" type="button">Sign in to GitHub</button>
    </div>
    <p class="check-status">Signed out</p>
  </li>
</ul>
```

One bordered box, one row per check. `data-state` on the row picks the
mark and the row's tint, and CSS draws both. The script sets it together
with the status words, and for a failing row adds the fix and its button:

| `data-state` | Mark         | Row                                                | Status words            |
| ------------ | ------------ | -------------------------------------------------- | ----------------------- |
| `ready`      | green tick   | plain                                              | "Ready" or "Signed in"  |
| `failing`    | red cross    | tinted `--danger-surface`, text aligned to the top | "Missing", "Signed out" |
| `checking`   | turning ring | plain                                              | "Checking…"             |

A failing row shows the fix (`.check-fix`) and, when Forager can do the
fix, a large primary button. A ready row may carry a small secondary button
before its status ("Renew GitHub sign-in"). The ring does not turn when the
desktop asks for reduced motion. No prototype page shows "Missing" or a
check that is still running; the browser tests set `data-state="checking"`
on the Welcome pages to test that state.

### Footer action bar: `.action-bar`

```html
<div class="action-bar">
  <button class="btn btn-large" type="button">Recheck setup</button>
  <button class="btn btn-large" type="button">View Permissions</button>
  <div class="action-bar-end">
    <p class="action-bar-note" id="continue-hint">Fix 1 item to continue</p>
    <button
      class="btn btn-large btn-primary"
      type="button"
      aria-describedby="continue-hint"
      disabled
    >
      Continue
    </button>
  </div>
</div>
```

### Help: `.help` and `.prose`

```html
<div class="help">
  <nav class="help-topics" aria-label="Help topics">
    <ul class="nav-list" role="list">
      <li><a class="nav-item nav-item-small" href="…" aria-current="true">Choosing a hive</a></li>
    </ul>
  </nav>
  <article class="card prose" aria-labelledby="topic-title">
    <h2 id="topic-title">Choosing a hive</h2>
    <p>…</p>
  </article>
</div>
```

Topics 170px wide on the left (144px below 720px), the document in a card
on the right. `.prose` styles the headings, paragraphs, lists, `<strong>`
and `<code>` of a documentation page: text at 14px with 21px lines, `h2` at
18px with 24px lines, `h3` at 15px with 20px lines, `<code>` at 13px.

### Small helpers

- `.hint`: 12.5px text in `--text-muted`.
- `.text-success`, `.text-danger`: a phrase in the state's text colour.
- `.truncate`: one line, cut with an ellipsis.
- `.visually-hidden`: in the page for a screen reader, not on screen.
