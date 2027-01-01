# Troubleshooting

Forager reports most problems as a **needs attention** state with a reason:
the window shows the state and its reason, the tray icon and window title
carry the state (`Forager — Needs attention`), and, on a desktop with no
tray, a desktop notification says when Forager comes to need attention
(with a tray, the icon changes and no notification fires). With several relays
these name the first one that needs something. This page is
the runbook for those reasons: what each one means, what to try first, and
what to attach to a bug report when nothing here fixes it.

The reason codes below are the ones the app surfaces today. The text
in the window is quoted from the app; search for the text you see, or the
code the bug report asks for.

## Reasons and recovery

### `PAUSED` — "Paused by you"

You paused the task, in Forager or with `hivectl relay pause` in a terminal.
Nothing is wrong.

*What to do:* click **Resume** to continue. `hivectl relay resume` in a
terminal does it too: Forager shows it within about 15 seconds.

### `NO_WORK` — "No work available from the hive"

The hive has nothing to offer you right now. Nothing is wrong locally.

*What to do:* wait for work to become available. Forager goes back to
working on its own when the hive offers a task.

### `HANDED_BACK` — "Paused too long; the task was handed back to the hive"

A pause lasted long enough that the task was handed back to the hive
before the hive's hold on it ran out, and the relay was stopped. Nothing
is running. Normally the hive holds nothing for you; if the hand-back call
itself failed and only the stop went through, the hive keeps the task held
until its lease runs out, and the notice says so.

*What to do:* start a relay again on the
[Status page](getting-started.md#the-status-page) to take a new
task. The old task is not lost — the hive re-offers it to someone.

### `QUOTA_RESERVE_REACHED` — "Quota reserve reached; waiting for reset"

Your AI tool's remaining quota reached the reserve, the share Forager keeps
for your own use: 20% unless you changed it. New work is held until the
quota resets.

*What to do:* nothing — work resumes after your quota resets. The window
shows how much is left and where your reserve sits. To lend more, choose a
lower share under **Keep for myself** on the Preferences page. Even with
0%, new work is held once nothing is left.

### `SPENDING_CAP_REACHED` — "The relay reached its monthly spending cap"

You gave this relay a cap with `hivectl hives relay edit <relay> --budget-kind
pay_per_use --monthly-cap <dollars>`, and by hive's estimate it spent that much
this month. A task it has goes on; it takes no new one. Each copy of a relay
counts for itself. hive counts the cost only for some AI tools: Claude Code,
LiteLLM, llm-d, Oh My Pi, OpenRouter and vLLM.

*What to do:* nothing — the relay takes new tasks again next month. To go on
now, raise the cap with the same command, then stop the relay and start it
again: a relay keeps the cap it was started with.

### `QUOTA_UNMEASURABLE` — "Cannot measure quota; not starting work"

The hive cannot report how much quota your AI tool has left, so Forager
cannot keep a reserve and refuses to start work. This is only for tools that
normally report it, such as Claude Code. Tools that never do, such as Pi, run
with a limit on new tasks instead: see **Stop after**. A relay's first quota reading can arrive a
moment after the relay itself starts, so a first Start waits up to
20 seconds for it — holding the relay from new work while it waits — and
stops with this reason only when no reading comes in that time. When
Forager stops a relay for a reason it decided on, the log carries one
WARN line saying so — `stopping the relay <name>: QUOTA_UNMEASURABLE
(quota source …, left …, reserve …%)`, with the relay's name, the
reason's code and the reading that was judged; other reason codes appear
in the same line (see [diagnostics](#diagnostics)).

Forager starts hivectl in your home folder and does not hand on hive's
settings for relays started by hand, such as `HIVE_CONTRIBUTOR_QUOTA_GUARD=off`,
so the folder or shell Forager was started from does not change how a relay
measures quota. `HIVE_JUSTFILE` is still used when you set it; if that
checkout is behind, the message names its folder and how to update it.

*What to do:* use an AI tool with measurable quota, or check your
subscription — a lapsed or changed subscription can make the quota
unreadable. Codex says how much is left only for a ChatGPT sign-in, not for
an API key: sign in again with `codex login --device-auth`. Run `hivectl capabilities` to see what your hivectl and hive
report.

For a Claude Code relay that ran before, the reason can say that Claude Code's
sign-in may have run out. The relay has a copy of that sign-in, which ends after
some hours, and only Claude Code on this computer renews it. Run `claude` once
in a terminal. The relay takes tasks again by itself after a few minutes. If
Claude Code was used a moment ago, the usage could not be read for another
reason, such as a lost connection: wait.

### `AGY_NOT_SIGNED_IN` — "agy is not signed in"

agy runs in the relay's container and has no Google sign-in there, or Google
ended it. The relay takes no task meanwhile.

*What to do:* follow the steps on the Status page (see
[Signing in to agy](getting-started.md#signing-in-to-agy)). For a relay you
added, choose **Sign in** on its card on **Your relays** or **Status**: the
steps are on the relay's own page. hive looks every
five minutes, so this can stay for about six minutes after you signed in.

### `FIRST_READING_AWAITED` — "Waiting for agy's first usage reading"

The relay has just started and agy's usage has not been read yet. The relay
takes no task until Forager knows how much is left.

*What to do:* nothing.

### `MODEL_USAGE_UNREADABLE` — "Forager cannot read how much of this model's usage is left"

agy is signed in, but what it says about its usage has nothing on the model you
chose. That is so for the Claude models in agy. Forager could not keep your
share, so the relay takes no task.

*What to do:* choose a Gemini model for this relay. For the hive's own relay you
do that on the **Choose a hive** screen or in **Preferences**. For another
relay, choose **Settings** on its card on **Your relays**. A running relay keeps
its model: stop it and start it again.

### `AGY_SIGN_IN_NEEDED` — "Waiting for agy: its sign-in, or its first usage reading"

The relay runs agy, and hivectl has no reading of agy's usage. Either agy is
not signed in (never, or not any more), or it is and the first reading has not
come yet: your hivectl, or the relay, did not say which (that takes hivectl
6.434.0). The relay takes no task meanwhile.

*What to do:* follow the steps on the Status page (see
[Signing in to agy](getting-started.md#signing-in-to-agy)). For a relay you
added, choose **Sign in** on its card on **Your relays** or **Status**: the
steps are on the relay's own page. If agy already
shows its prompt, wait about six minutes. If the reason stays after that,
the relay's container image may be older than hive 6.401.1: such a relay does
not report a reading that comes while it is held. Your hivectl's version does
not matter for this. hivectl gets the newest image at each start, so stop
contributing and start again while you are online. If you set
`HIVE_SKIP_PULL` or `HIVE_CONTRIBUTOR_IMAGE` yourself, unset it first.

### `TOOL_SIGN_IN_NEEDED` — "The AI tool is not signed in"

The AI tool you lend uses the sign-in its own program has on this computer,
and there is none, or it has ended. The reason names the command to run.

*What to do:* run that command in a terminal, finish the sign-in, then start
again. For Codex it is `codex login --device-auth`.

hivectl does not notice that Pi is not signed in: its relay runs, and says that
there is no work. If that lasts, run `pi` in a terminal and check that it
answers with the model you chose.

The same goes for Goose: run `goose configure` and sign in to **ChatGPT Codex**
again. When Goose's session names `ollama`, Goose has not been set up on this
computer yet.

For Oh My Pi, run `omp` and type `/login`. Do the same when the relay could not
be started and the reason has "could not stage" and `.omp`: often the sign-in of
the chosen model's provider has ended.

For Cline, run `cline auth` and give it an API key. A sign-in with an account does
not work: the reason then says "OAuth". When the provider does not take the key,
each task fails, and only the relay's log says so: `hivectl relay logs`, with the
relay's name.

hivectl does not notice that OpenHands is not set up: its relay runs, and each
task fails at once. The relay's log then has "LLM_MODEL: The model to use", which
is the end of what OpenHands says without a key. Run `openhands` in a terminal, and give it the provider and the key. When it answers
there, but not in the relay, check that the model you chose in Forager is one of the same
provider.

GitHub Copilot uses your GitHub sign-in. If its relay finds no work for a long
time or its tasks fail at once, choose **Open session** and read what Copilot
says. When it says that you are not licensed, the GitHub account Forager works
with has no Copilot plan: sign in with the account that has one, or lend another
AI tool.

### `TOOL_KEY_NEEDED` — "This AI tool needs an API key"

The AI tool you lend has no sign-in. It needs an API key, or the address of
your own server, before a relay of it can start.

*What to do:* open **Preferences** and fill in **API key** or **Address** under the AI
tool. For another tool than the default one, such as that of a relay you added, the boxes
are under **Contributing**, with the name of the tool.

If the key cannot be saved, or a start says that the password store cannot be
used, the row or the message says why:

- **It did not answer:** the store is locked. Unlock it in the window your
  desktop shows, or in its password program (KWallet or GNOME Keyring). Then
  paste the key and choose **Save** again: a key that was not saved is not left
  in the box. After a refused start, choose **Start** again.
- **`secret-tool` is not installed:** this is only for Forager outside the
  Flatpak. Install your system's package for it, called libsecret,
  libsecret-tools or similar.
- **Any other message:** your desktop may have no password store running. Set up
  KWallet or GNOME Keyring, sign in to the desktop again, and save the key once
  more. Forager keeps no key without a password store.
- **The key is no longer in the store:** enter it again in **Preferences**.

### `TOOL_KEY_REFUSED` — "The AI server refused the API key"

The server of the AI tool did not accept the API key saved in **Preferences**:
it was mistyped, has run out or was withdrawn. A server of your own can also say
this when it asks for a key and you saved none. The relay runs, but it takes no
tasks. Forager says so only after the AI tool has tried for some minutes, and
the task it had can fail.

*What to do:* choose **Open Preferences**, which goes to the API key of that
relay's AI tool. Choose **Remove** next to it, paste a working key and choose
**Save**. Then stop the relay and start it again: a relay keeps the key it was
started with.

### `KEY_LIMIT_REACHED` — "The OpenRouter key has nothing left of its limit"

Your OpenRouter key has a spending limit, and all of it was used when Forager
last asked OpenRouter. No new relay starts with that key.

*What to do:* at `openrouter.ai`, raise the key's limit or wait until it
resets. Or choose **Open Preferences**, choose **Remove** next to **API key**,
paste another key and choose **Save**. Then choose **Start**: Forager asks
OpenRouter again.

### A relay with your own server does no work

The relay runs, with LiteLLM, llm-d or vLLM as the AI tool, but no task gets
anywhere. Forager says why only when the server refused the API key, see above:
the server answers Claude Code, not Forager.

*What to do:* choose **Open session** on the **Status** page, which shows what
Claude Code says, and check these:

- **The address:** the server has to answer other computers on your network, not
  only this one.
- **The model:** its name has to be the one the server has for it, for vLLM the
  `--served-model-name`. It has to be able to use tools: vLLM needs
  `--enable-auto-tool-choice` and a `--tool-call-parser` for that.
- **The key:** the one saved in **Preferences** has to be the one the server
  asks for. For llm-d and vLLM it is sent as a bearer token, and for LiteLLM as
  `x-api-key`. See **API key** under [Preferences](getting-started.md#preferences).

### An AI tool needs a newer hivectl

The reason says which version of hivectl the AI tool needs, and which one this
computer has. Forager starts nothing with the older one. OpenRouter and
your own server need 6.438.2 or newer: an older hivectl can send your API key to
another server, the one that hive's own setup (`just contribute-setup litellm`)
saved on this computer.

*What to do:* update hivectl the way you installed it, then start again. If
Forager downloaded it, delete `~/.local/bin/hivectl` and choose **Check again**
under **Setup checks** in **Preferences**. Then choose **Open setup checklist**
and **Download and install hivectl**. The other ways are under
[What Forager needs on the host](using-forager.md#what-forager-needs-on-the-host).

### `TASKS_TAKEN` — "Took its 3 new tasks"

The AI tool you lend does not say how much is left, so its relay takes a number
of new tasks and then ends by itself. This is not an error. While one of its
pull requests still waits for a fix, the relay stays up and does only that
work.

*What to do:* nothing, or start the relay again to let it take the
same number again. Forager never does that by itself. For more tasks at a time,
change **Stop after** in Preferences. That row is for the default AI tool: for one
that only the chosen hive has, see
[Preferences](getting-started.md#preferences).

### `LOGIN_EXPIRED` — "GitHub login expired" / "Claude Code login expired"

The sign-in Forager works through expired: either the GitHub one (used to
take tasks and push) or the Claude Code one (used to run work).

*What to do:* sign in again from the app — the reason's action names
which login. For GitHub, Forager reuses an existing GitHub CLI sign-in
when there is one (see the [browser sign-in](using-forager.md#browser-sign-in)
section of Using Forager), so `gh auth status` in a terminal also tells you
whether that sign-in is still valid (a browser sign-in is kept by
`hivectl` separately from the terminal's `gh`, which then reports nothing
about it, so rely on the app's own state). After signing in to Claude Code, the
app recovers on its own. After signing in to GitHub, stop the relay and start
it again: a relay that runs can keep the sign-in it was started with. The notice
fires once per expiry.

While you lend GitHub Copilot, the GitHub message can also mean that Copilot
refused your GitHub account. Check that the account has a Copilot plan.

### `MODEL_NOT_ACCEPTED` — "Chosen model not accepted by this hive"

The hive does not accept the model (or effort) you chose for it.

*What to do:* choose an accepted model from the hive's list in the app.

### `HIVE_TOO_OLD` — "Hive version too old for Forager"

The hive (or your `hivectl`) reports a version below the minimum Forager
supports.

*What to do:* ask the hive operator to upgrade, or choose a different
hive. Run `hivectl version` to see what you have. If it is `hivectl` that
is old, update your hivectl install.

### `FEATURE_MISSING` — "This hivectl cannot …" / "Hive cannot …"

The hive or hivectl lacks an optional feature Forager knows how to use.
The window names the specific one; the common cases:

| Text shown | What it means | What to do |
| --- | --- | --- |
| "This hivectl cannot start or control relays yet" | your hivectl predates the relay verbs | update hivectl to a release with relay control |
| "This hivectl cannot pause a running relay yet" | your hivectl predates relay pause | update hivectl, or stop the relay instead of pausing |
| "Hive cannot hold paused tasks; long pauses will hand back early" | the hive has no paused-state hold | expect long pauses to hand back after ~25 minutes |
| "Hive cannot hand back tasks immediately; will wait for lease expiry" | the hive has no immediate hand-back | tasks are handed back when their lease expires |
| "Hive does not report expired logins; may not notify promptly" | no login hold reporting | check manually if work stopped due to an expired login |
| "Hive admits tools with unmeasurable quota; Forager will not use them" | no quota hold reporting | Forager skips those tools itself |
| "Hub does not provide hive descriptions" | the hub lists names only | none — the hive list shows names only |

These are degradation notices, not failures: Forager keeps working with
what the hive has. `hivectl capabilities` shows which features your
hivectl and hive provide. The full list of features and the hive changes
they wait on is in [the hive change proposals](hive-changes/README.md).

### `RUNTIME_MISSING` — "Container runtime (Podman or Docker) not found"

Relays run their tasks in a container, and no container runtime was found
on your machine. (This also covers `hivectl` itself not being found.)

*What to do:* install Podman or Docker and restart Forager. On a Flatpak
install, the runtime is reached through the host; see
[permissions](permissions.md) for what Forager requests for that.

### `CONSENT_NEEDED` — "Consent required before starting work"

You have not agreed to the statement about what Forager will do. Forager asks
for that once, for every hive and AI tool, and again only when what the
statement says changes.

*What to do:* choose **Review consent** on the Status page, tick the box and
choose **Continue**.

### `SETUP_INCOMPLETE` — "Setup incomplete; see checklist"

Something needed to start work is missing — an unfinished sign-in, a
missing tool, or another failed precondition. The window shows the
checklist with the missing item marked.

*What to do:* complete the missing items in the setup checklist. This
reason is also the fallback for refused or failed hivectl calls: if the
checklist looks complete, check that `hivectl` runs (try
`hivectl capabilities` in a terminal) and that your hive's URL is
reachable.

### `HIVE_UNREACHABLE` — "Could not reach the hive"

The hive could not be reached, or answered something Forager could not
parse.

*What to do:* the hive may be down or restarting — try Start again
shortly. If it persists, check the hive's status page or ask in the
hive's support channel; a hive that is up but fails for everyone is the
operator's problem, not yours.

### `RELAY_STATUS_UNREADABLE` — "Cannot read the relay's status; the display may be stale"

Forager polls the relay's status and could not read it four polls in a
row — long enough that what the window shows can no longer be trusted,
so it asks for attention instead of showing an unverified "working". A
single failed poll is ignored and the first successful poll clears this
and resumes the normal display. It also comes when `hivectl` did not list
your hives four times in a row after the service started.

*What to do:* check that `hivectl` and the hive are reachable (try
`hivectl capabilities`, and check the hive's status); the display
recovers on its own once the status can be read. If it does not recover,
capture the log (see [diagnostics](#diagnostics)) and file a bug.

### `RELAY_STOPPED` — "The relay stopped"

Forager polled the relay and found it had ended by itself: its container
exited, was killed, or was stopped from a terminal. Forager did not stop
it, so no work is running.

*What to do:* start the relay again on the
[Status page](getting-started.md#the-status-page). If it stops again right
away, capture the log (see
[diagnostics](#diagnostics)) and file a bug.

### `RELAY_STOP_FAILED` — "The relay could not be stopped; it may still take work"

You stopped a relay, chose another hive or quit Forager, and `hivectl` did not
stop the relay. Forager goes on watching it, and this stays on the page until
the relay has stopped.

*What to do:* choose **Stop contributing** on the Status page again, or **Stop**
for a relay on the Your relays page. If it keeps failing, run
`hivectl relay stop <name>` in a terminal, with the name the window shows; for
a copy such as "docs 2" type `docs.2`. It says what `hivectl` itself sees. To
keep the relay instead, choose **Pause** and then **Resume**.

### `RELAY_SUPERVISION_CRASHED` — "Checking the relay crashed; the display may be stale"

Forager's own check on the relay crashed during a poll, so what the window
shows can no longer be trusted. The relay itself may be fine.

*What to do:* nothing at first — the display recovers once a check
succeeds. If it keeps happening, restart Forager and, if it still does,
capture the log (see [diagnostics](#diagnostics)) and file a bug.

### `RELAY_START_FAILED` — "The relay could not be started"

`hivectl relay start` failed for a reason that is not a role refusal. The
action shows what hivectl said (withheld if its output carried a token).

*What to do:* start the relay again on the
[Status page](getting-started.md#the-status-page);
if it keeps failing, check the setup checklist and the log (see
[diagnostics](#diagnostics)).

The first start downloads about 2 GB, and Forager waits up to two hours for
that. If the action says that the download did not finish, check the
network connection and start the relay again. A download that
was stopped may begin again from the start.

### `ROLE_REFUSED` — "The hive refused this relay's agent role"

You set an agent role for the relay and the hive refused it, so the relay
did not start. The action says why: the role is not allowed for
contributors, your login has no grant for it, your `max_runners` limit is
reached, your trust level is too low, the owner's **Acting as** setting
replaced the role you chose, or the hive has no such role.

*What to do:* follow the action's text. Most cases need the hive's owner to
grant the role or change a setting; the
[When the hive says no](using-forager.md#run-two-or-more-clankers-with-different-roles)
table in Using Forager lists each message and its fix. To work without a role, clear the
Agent role box and Start again.

### `LENDING_PAUSED_AFTER_RESTART` — "Your relay has not started again"

A relay ran when Forager's background service last ended, and you had not
stopped it: you logged out or restarted the computer, the service crashed,
or a newer Forager window replaced it. Work does not start again by itself.

With several relays the message is "Your relays have not started again".

*What to do:* choose **Start again** on the Status page. It starts the relays
that ran until then, with their copies. The page names them when it is not
only the hive's own relay. If you do not want to contribute now, leave it: no new task starts
until you do.

### `UPDATE_AVAILABLE` — "A newer Forager version is available"

A newer Forager release exists. This is a notice, not a failure.

*What to do:* choose **Quit Forager**, then download the newer release from
Forager's releases page
(`github.com/hivecommons/forager/releases`) and install it over this one,
as the window's message says; the commands are under
["Forager … has a known problem"](#forager--has-a-known-problem). If you
hit another reason on this page, update first — it may already be fixed.

## "Cannot check for Forager updates"

The Status page shows "Cannot check for Forager updates since \<date\>." when
the daily update check could not reach GitHub three times in a row. The date
is the day a check last got an answer; with no date, no check has got one yet.
This is a notice, not a reason code, and contributing is unaffected.

*What to do:* usually nothing. The service tries again every hour, and the line
clears by itself once a check gets an answer. If it stays, check that this
computer can reach `api.github.com` and `raw.githubusercontent.com` over HTTPS,
the two hosts the check uses, and look for a newer version on Forager's
releases page meanwhile. If the network is fine, capture the log as described
under [Diagnostics](#diagnostics).

## Relay verb failures

Besides the reason states above, relay operations can fail outright.
Each shows an error notice: a line in the window with the words in the
table below. A failed stop also puts Forager in a needs-attention state, which
stays until the relay stops ([`RELAY_STOP_FAILED`](#relay_stop_failed--the-relay-could-not-be-stopped-it-may-still-take-work)).
A failed "No new tasks" does so without a reason code, and only until the next
poll (about 15 seconds later) shows what the relay is actually doing, so act on
the notice when you see it. Forager retries neither by itself, except the stop
after "Finish the current task, then quit". A failed start moves
Forager to needs attention with the failure's reason (`RELAY_START_FAILED`,
`ROLE_REFUSED`, `HIVE_TOO_OLD` and so on, depending on the cause). A failed
pause only shows the notice and leaves the state unchanged. A failed resume
may briefly show Working until the next poll reports the pause again. A
failed add or remove of a named relay only shows the notice as well:
nothing is saved, and nothing is forgotten:

| The window says | The log says | Code | What it means and what to do |
| --- | --- | --- | --- |
| "Could not add \<name\>: …" | "could not add the relay \<name\>: …" | `ADD_RELAY_FAILED` | The relay could not be added. Nothing is saved; try again, and check that the hive is reachable and the AI tool is installed. |
| "The relay could not be started" | "could not start the relay: …" | `RELAY_START_FAILED` | Start could not launch the relay; see [its section above](#relay_start_failed--the-relay-could-not-be-started). |
| "The relay's task could not be paused and is still running: …" | "Cannot pause the relay: …" | `RELAY_PAUSE_FAILED` | Pause could not pause the relay. The task keeps running; try Pause again, or stop the relay instead. |
| "The paused task could not be continued: …" | "Cannot continue the paused task: …" | `RELAY_RESUME_FAILED` | Resume could not resume the relay. Try again; if it keeps failing, stop the relay and Start again. |
| "The relay could not take new work again: …" | "Cannot let the relay take work again: …" | `RELAY_RESUME_FAILED` | Turning "No new tasks" off, Resume, or "Keep contributing" could not let the relay take new work again. After "Keep contributing" the relay still stops when its task is done, and a repair it is working on. Try again; if it keeps failing, stop the relay and Start again. |
| "The relay could not be drained and may still take work: …" | "Cannot drain the relay: …" | `RELAY_DRAIN_FAILED` | "No new tasks" could not drain the relay, which may still take work. Try again; check the hive is reachable. |
| "The relay could not be stopped; it may still take work" | "could not stop the relay: it may still take work" | `RELAY_STOP_FAILED` | The relay could not be stopped and may still take work. Forager keeps supervising it. After "Finish the current task, then quit" it tries the stop again every 15 seconds; otherwise try "Stop contributing" or "Quit Forager" again, or if it persists the relay may need manual attention — `hivectl relay stop <name>` from a terminal (the name the window shows; for a copy such as "docs 2", `docs.2`) says what hivectl itself sees. |
| "Could not remove \<name\>: …" | "could not remove the relay \<name\>: …" | `REMOVE_RELAY_FAILED` | The relay could not be removed. Nothing is forgotten: it stays saved with its role, model and effort. A relay Forager runs is stopped for the removal first, and a stop that fails refuses the removal before this code (see the stop row above). Try again, and check that the hive is reachable. |

The "…" stands for what hivectl said. The window does not show the code:
look a failure up by the words, in the window or in the log (see
[diagnostics](#diagnostics)), and use the code to name it in a bug report.

A **hand-back that fails entirely** is quieter by design: the pause is
kept, nothing is announced yet, and the next poll tries the hand-back
again. On a hive that reports no hold deadline, a pause far past ~25 minutes
with no hand-back notice is a bug; on a hive with a hold deadline the
hand-back comes at the deadline minus a 5-minute margin, which can be much
later, so a long pause alone is normal. If it outlasts that, capture the
log and file a bug.

## "Not connected"

The window and tray say **Not connected** when the window process lost
its connection to Forager's background service (the `--service` process).
The service keeps running the relay; only the display is lost.

*What to do:* usually nothing — the window retries the connection every
second and recovers on its own when the service returns. If it stays
disconnected, the window starts the service again on its own (up to five
times, with a growing pause); you can also choose **Restart service** from
the tray menu or the disconnected window. If that does not help, choose
**Quit Forager** in the window or the tray menu, then **Quit anyway**, and
start Forager again, or look for the service in `ps` (it runs as
`forager --service`) and check the log for why it exited.

## Forager is still running after I closed it

Closing the window leaves Forager's background service, and its relay,
running. "Stop contributing" stops the relay and leaves Forager open. To end
all of it, choose **Quit Forager** in the window or in the tray menu.

If a task is finished first, Forager quits when that task is done; until then
the window says so and **Keep contributing** takes it back. If Forager says
that it has not quit, a relay could not be stopped. **Quit anyway** then ends
Forager and may leave that relay running and using your quota: stop it with
`hivectl relay stop <name>` in a terminal; for a copy such as "docs 2" type
`docs.2`. When Forager starts again it stops that relay too, and does not go on
contributing with it.

## Forager forgot your settings

Forager asks for your consent again, and the reserve, the AI tool, models,
limits, roles and the hive you chose are back to their defaults. When the
background service starts and cannot load its settings file, it starts with
the defaults and renames the file to `settings.json.unreadable`, in the same
folder. The window does not say so; the log has a WARN line that starts
`Ignoring unreadable settings` and ends with where the file went. Saved API
keys are not in that file and are kept.

*What to do:* first copy `settings.json.unreadable` somewhere else, because
the next file that cannot be loaded replaces it. Then check for relays that
still run. Forager finds the hive's own relay again, but the list of your
other running relays was in the settings, so it no longer supervises them and
they can go on using your quota.

The numbers of [copies](getting-started.md#running-more-than-one-relay)
were in the settings too. Forager does not supervise copies left over, such as
"docs 2", its **Stop** leaves them running, and `hivectl hives list` does not
name them. In a terminal, `hivectl relay stop <name>` stops a relay together
with its copies, and hands back their tasks.

Forager supervises the relays of one hive at a time, and choosing another hive
stops the ones it supervises. So decide which hive you will stay on:

- For every other hive, run `hivectl relay stop <name>` in a terminal for each
  relay left over. `hivectl hives list -o json` shows the names, under `relays`
  of each hive; a hive's own relay has the hive's name.
- For the hive you stay on, choose it on the **Choose a hive** screen if it is
  not chosen already, then **Run more than one relay**, which opens
  **Your relays**. A relay left over is listed as "Not started by Forager", and
  so is one that does not run and that Forager has not started since it came
  up. Choose **Start** to have Forager supervise it,
  or stop it in a terminal as above. For a relay that ran copies, the hive's
  own included, run `hivectl relay stop <name>` first, then start it in Forager
  and choose its number of copies again.

To get your settings back, choose **Quit Forager**, correct the copy (the log
line says what could not be read), save it as `settings.json` in the folder of
the renamed file, and start Forager again. The folder and what the file must
contain are under
[The quota reserve](using-forager.md#the-quota-reserve).

## "Forager … has a known problem"

The maintainers withdrew the version you are running. The window says
"Forager X has a known problem; install Y from Forager's releases page
instead." The tray line and the window title carry the warning as well, in
parentheses after the state, and a desktop notification raises it once when
the daily check first hears of the withdrawal, and again if the version
to install changes — so you learn of it even with the window closed.

*What to do:* choose **Quit Forager** and wait until it has quit, so that
nothing of the faulty version keeps running.

**Browser version (`forager-web`, installed with `scripts/install.sh`):**
whether Y is older or newer than your version, run the install script with
`FORAGER_RELEASE_URL` pinned to release `vY` (replacing `vY` with the version
the window names, from `github.com/hivecommons/forager/releases`):

`curl -fsSL https://raw.githubusercontent.com/hivecommons/forager/vY/scripts/install.sh | FORAGER_RELEASE_URL=https://github.com/hivecommons/forager/releases/download/vY bash`

The script checks the checksum and signature, replaces `forager-web` in your
home folder, and keeps your settings and logs. Start Forager again from the
app menu or by running `forager-web`.

**Flatpak:** run `flatpak info io.github.hivecommons.Forager`. It shows the
version you have, and whether the installation is `user` or `system`.

For a bundle from the releases page
(`github.com/hivecommons/forager/releases`), whether Y is older or newer than
your version, download the two files of release `vY` for the architecture
`uname -m` reports. In the folder that holds them, check the bundle, remove
the app, then install the bundle (x86_64 shown). Stop if the check fails. For
a `system` installation, use `--system` in place of `--user`.

`sha256sum --check Forager-x86_64.flatpak.sha256`

`flatpak uninstall --user io.github.hivecommons.Forager`

`flatpak install --user ./Forager-x86_64.flatpak`

Uninstalling this way keeps your settings and logs. Do not add
`--delete-data`, which removes them.

## Diagnostics

Forager writes a daily-rotated log under your XDG state dir:
`$XDG_STATE_HOME/forager` — `~/.local/state/forager` by default — as
`forager.log.<date>` files, keeping about a week. In a Flatpak install
both processes run in the sandbox and the state dir is the app's own:
`~/.var/app/io.github.hivecommons.Forager/.local/state/forager`.
When the directory cannot be written (a read-only home, say), logs fall
back to stderr. Both the window process and the background service
write there, side by side. A panic in either process is logged there
too: one `ERROR forager::panic` line with the thread, where it happened
and the message.

Each time what a relay is doing, or why it is not working, changes, the
service writes one INFO line, such as `lending: mode Paused, reason PAUSED`
for the joined hive's own relay or `lending of <name>: …` for a named one.
The codes are the ones listed above.

Starting and stopping a relay leaves INFO lines too, `relay start: …` and
`relay stop: …` for the joined hive's own relay or `relay start of <name>: …`
and `relay stop of <name>: …` for a named one: one when it is asked for, one
when it is done. The first line of a start gives the model and effort saved for
the relay, and a start Forager refuses at once has one line with the code. The
first line of a stop says whether the task is finished first or handed back. A
stop Forager makes by itself says `by Forager`.

Each command leaves one INFO line when the service takes it up,
`command <Name>` with the command's number (`asked=<n>`): the name and number
alone, because what a command carries is not safe to log, and the frequent
`GetState` polls are left out. A command the service cannot carry out leaves
`Command <Name> failed: …` at ERROR, with the same number, except for a stop
the service makes by itself, which has none. A join whose task dies before it
finishes leaves `Command JoinHive failed: …` at WARN. When the window cannot
reach the service, the window writes `Command <Name> sent to the service
failed: …` at WARN, without a number.

The **Feedback** page, in the sidebar, writes a report with the last 200 of
these lines and takes private things out of them first (see
[Sending feedback](getting-started.md#sending-feedback)). To write one
yourself, attach:

- the **state and reason** the app was showing (the words in the window,
  and the reason code from the sections above — for example
  `RELAY_STATUS_UNREADABLE`);
- the **`forager.log.<date>` files** from the day the problem happened —
  skim them before attaching and redact anything you would rather not
  share, such as tokens or API keys, hive URLs and account names;
- your **Forager version** and desktop environment, which the
  [bug report template](../.github/ISSUE_TEMPLATE/bug_report.md) asks
  for.

If the problem is a crash or a state that never recovers, reproduce it
with the log open and note the timestamps.
