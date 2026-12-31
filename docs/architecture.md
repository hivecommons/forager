# Forager architecture

Forager is two processes on one machine: a **window process** (the Tauri
desktop app) and a **background service** that owns Forager's state and
supervises the relay. They are the same executable — the window process
starts the service by running itself again with `--service` — and they talk
over a versioned, token-authenticated, newline-delimited JSON protocol on a
Unix socket.

This document describes that split: the two processes and their lifecycles,
the socket and its token handshake, the command/event protocol and its
versioning rules, the reason codes and their stability guarantee, and the
service state machine. It is the in-repo reference for anything that crosses
the process boundary.

```
┌──────────────────────────┐             ┌─────────────────────────────┐
│ window process           │             │ background service          │
│ (Tauri, src-tauri)       │  commands   │ (same exe, --service)       │
│                          │────────────▶│                             │
│  ui/ frontend            │             │  ForagerService             │
│    listens for           │   events    │    ServiceStateMachine      │
│    forager://state       │◀────────────│    relay supervision        │
│                          │             │    relay poll (every 15 s)  │
│  tray, notifications     │             │    update check (daily,     │
└──────────────────────────┘             │      hourly after a fail)   │
                                         │         │                   │
                                         │         ▼                   │
                                         │  hivectl (Hive interface)   │
                                         │    relay in a container     │
                                         └─────────────────────────────┘
```

Both arrows are the same Unix socket: newline-delimited JSON lines,
commands window → service, events service → window.

## The two processes

**The window process** is the Tauri app (`src-tauri`). It renders the
frontend in `ui/`, owns the tray icon and desktop notifications, runs the
first-run setup and sign-in flows, and publishes host checks (container
runtime present, GitHub and Claude Code sign-ins) to the service. It holds
no Forager state of its own: it renders what the service sends.

**The background service** owns everything that must outlive the window:
the joined hive, the supervised relay, consent records, the quota reserve
and the current `ForagerState` snapshot. It is the only process that owns
joined-hive state and relay supervision, and it reaches hive through the
`Hive` interface in `crates/forager-core/src/hive/`, which drives
`hivectl` for local operations and hive's public HTTP endpoints for remote
ones (see AGENTS.md). The window process also calls `hivectl` and hive
directly for setup-time work: capability probes, saving the GitHub
sign-in token, listing hives and checking admission rules. Closing the
window does not stop the service. "Stop contributing" in the window sends a
`Quit` command over the socket, which drains and stops the relay and returns
the service to idle; the service process, socket and token stay up. "Quit
Forager", in the window and the tray menu, sends an `Exit`, which ends both
processes (see "Service exit" and "How Forager quits" below). The service
also ends when it is signalled (Ctrl-C) or a newer window takes over.

A session window shows what the AI of one relay shows. The window process
reads that itself, with one `docker exec` or `podman exec` that takes a
snapshot of the tmux session each time it is asked, and does not attach to it:
the relay counts every attached terminal as a person who is there. Taking
control starts a second one that does attach, in tmux's control mode, and takes
the keys as numbers. Both end with their input, so none is left behind. The text
is untrusted, so these windows have no Tauri permission and may call only the
commands `src-tauri/src/session.rs` names for them. A new command for another
window needs nothing there.

Both processes are `src-tauri`'s binary. `src-tauri/src/main.rs` checks for
`--service` before building the Tauri app: the service mode skips the
single-instance plugin (the window process that spawned it already holds
the name) and never opens a window.

## Process lifecycles

**Window start.** The window process builds its windows, then calls
`replace_other_build()` once (`crates/forager-core/src/service/runtime.rs`;
see "A service of another build" below) and then `ensure_service_running()`
(same file):

1. Say Hello to the service socket (`client::say_hello`) and act on the
   outcome. `Running`: a compatible service is already up and nothing is
   spawned. `NotRunning`: go on to step 2. `Older`: the service refuses
   this window's protocol version, so `replace_older_service` waits for it
   to release the socket (a service from this build retires itself) and
   otherwise sends it SIGINT, then go on to step 2. `Unusable`: fail with
   the reason (for example a service newer than this window, which is
   never replaced).
2. Otherwise spawn `std::env::current_exe()` with `--service`, with stdin,
   stdout and stderr on `/dev/null` (the service logs to the shared
   rolling file, not the pipes).
3. Poll the socket for up to 5 s (50 tries, 100 ms apart) and fail if the
   service never appears.

The window then runs `watch_state()`
(`src-tauri/src/service/mod.rs`), which keeps a client connection open for
as long as the window runs and reconnects once a second when the
connection is lost.

**Service start.** In `--service` mode, `run_service()`
(`src-tauri/src/service/mod.rs`) builds a Tokio runtime and calls
`ForagerService::new()`, which binds the socket (below) and starts two
periodic jobs: a relay status poll every 15 s and an update check every
24 h, tried again after 1 h when a check fails. It also adopts a relay
left running by a previous service once at startup
(`adopt_orphaned_relay`): it asks hivectl for each joined profile's
`relay status` and supervises the relay found running for the hive the
window shows — the one the restore picked, else the active profile, else
the first listed — (or stops it if it fails the first-observation checks
or belongs to another hive; an agy relay without a quota reading is kept,
drained, since it may still wait for its sign-in); a relay running for any further profile is
stopped, as Forager works for one hive at a time. Then it looks for the
named relays (`<hive>-review`) that ran under the previous service, and
supervises those again too (`adopt_named_relays`, below). One started in a
terminal is left alone. When hivectl did not list the hives for the restore,
no relay of a hive is looked for, because the hive says which relay that is and
which AI tool it runs. Each status poll then asks for the hives again
(`adopt_unanswered_relays`), and the restore and the adoption follow once they
are listed. Until then that is not taken for "no hive joined": a start, and a
change for the chosen hive or its relays, is refused with `START_IN_PROGRESS`.
After four lists in a row that failed, the reason is `RELAY_STATUS_UNREADABLE`
for a contributor who has chosen a hive before. A `JoinHive` asks for the hives
first, because it can leave the chosen one for another. Adoption needs hivectl's
relay control verbs; an older hivectl that lacks them leaves the relay
alone, neither adopted nor stopped. A relay found after the service was
asked to stop is stopped too, not supervised: the quit a graceful
shutdown sends is refused by the adoption's window, and the process it
leaves behind would run the relay unsupervised. When hivectl gives no answer
about a relay the lost service had started, that relay is asked for again at
each status poll until it does (`adopt_unanswered_relays`), its name stays
saved, and a quit puts it on the list of the relays to stop (`left_running`,
below). A hive whose version cannot be read does not end its relay either: the
version is asked for again at each poll. An `Exit` is not refused
that way: one that does not finish the task is answered at once, and the
relay the search then finds is stopped the same way; one that finishes
the task first waits for the search and drains the relay it finds, so
that one stays supervised until its task is done.

A command whose effect depends on that relay (joining a hive, a pause, a
resume, "no new tasks", a stop, "keep contributing", changing the AI tool,
adding or removing a relay, an `Exit` that finishes the task first) waits
for this startup work, for 3 s at most, and then acts on the relay that was
found. A pause, a resume, "no new tasks" or a stop aimed at a named relay
waits as well, and is told that no relay of that name is running when none
was found and no `Start` of it came first. The commands that wait, and
a `Start`, run in the order they came. If the work takes longer, the command
is refused with `START_IN_PROGRESS` and "Forager is still starting up. Try
again in a moment." If its window goes away meanwhile, the command is
dropped. Any other `Exit` and the end of the service do not wait.

Reading hivectl
here is best effort and needs no consent of its own, since adoption only
supervises a relay that already runs. If another service already owns the
socket, the newcomer exits 0
without touching the running service's socket or token. The service runs
until it receives Ctrl-C (`tokio::signal::ctrl_c`), a shutdown
broadcast, or `service.stopped()` (an `Exit`, or a newer window took over,
see the handshake), then stops accepting clients and removes its socket and
token files.

**Service exit.** An `Exit` ends the service in this order (`handle_exit` in
`state_machine.rs`, `Shared::leave` in `runtime.rs`):

1. Every relay is stopped, the hive's own and the named ones. With
   `finish_first`, a relay with a task or a repair is drained instead, the
   state carries `after_task: "Quit"`, and the poll stops the relay once it
   does neither.
   This needs no window: the service ends by itself.
2. A relay that cannot be stopped keeps the service, which is the only thing
   watching it. An immediate `Exit` is answered with `RELAY_STOP_FAILED`; one
   that waited moves to `NeedsAttention` and tries the stop again at every
   poll. `Exit` with `anyway` leaves such a relay behind; the next service
   stops it.
3. With no relay left, the service refuses every later start (`QUITTING`),
   answers the command, and sends `Exiting` to every window.
4. When each window has it, or after 2 s, the service removes its socket and
   token and its process ends.

**Singleton.** Only one service may own the socket. `ServiceSocket::new()`
(`crates/forager-core/src/service/socket.rs`) takes an exclusive
non-blocking `flock` on the `lock` file beside the socket and fails with
`AlreadyRunning` if it is taken. The kernel drops the lock when the
process exits, so a crashed service never leaves it behind. Holding the
lock is also what makes cleaning up a stale socket safe: a socket found
after the lock is ours belonged to a service that has exited.

## The socket, the token and the lock

All three files live in `$XDG_RUNTIME_DIR/forager`, or
`/run/user/<uid>/forager` when `XDG_RUNTIME_DIR` is unset:

| File | Mode | Meaning |
| --- | --- | --- |
| `socket` | 0700 | The Unix socket the service listens on. |
| `token` | 0600 | The auth token for this service start. |
| `lock` | — | `flock`ed by the service for as long as it runs. |

The **auth token** (`AuthToken` in
`crates/forager-core/src/protocol.rs`) is 32 random bytes, hex-encoded,
generated fresh on every service start and written to `token` — written to
a temporary file and renamed over the real one, so a reader never sees a
half-written token. The 0700 directory and 0600 token file mean only the
contributor's own uid can read the token or connect; the token check
additionally stops any other local process from driving the service even
if it can reach the socket. A window authenticates by reading `token` and
presenting it in its `Hello`.

## The wire protocol

`crates/forager-core/src/protocol.rs` defines the protocol: one JSON
object per line, UTF-8, newline-terminated. Commands flow window →
service, events service → window. Both are tagged enums serialised with a
PascalCase `type` field, for example
`{"type":"Pause"}` or `{"type":"State",{...}}`.

### Handshake

The first message on every connection must be a `Hello` carrying the
window's protocol version and the token read from the token file. The
service checks, in order:

1. **Parse** — an unparseable first line gets `Error` code
   `invalid_hello`; any command other than `Hello` gets `expected_hello`.
   Both close the connection.
2. **Version** — an incompatible version gets a `VersionMismatch` event
   naming the service's supported range, and the connection closes. If the
   window is newer than the service and its token is valid, the service
   first hands its running task back and answers only after that is done
   (up to the window's 60 s Hello timeout), then retires: it stops
   accepting clients and removes its socket and token. The token is
   checked before this takeover, so an unauthenticated peer cannot retire
   the service.
3. **Token** — a wrong token gets `Error` code `auth_failed` and the
   connection closes.

On success the service replies with `Reply` holding the current state, and
beside it `build`, which names the build the service runs. It then keeps the
connection open: further commands are answered on it and observer events are
streamed on it. A second `Hello` on an authenticated connection gets
`unexpected_hello`.

### Commands (window → service)

| Command | Meaning |
| --- | --- |
| `Hello` | Handshake: version and token. |
| `Start` | Start contributing to the joined hive (starts the relay, or adopts one already running for the profile). |
| `ResumeLending` | Start the relays again that ran until a logout, a crash or a restart, one after another. The reply is the error of the first that did not start, if any. |
| `Pause` / `Resume` | Pause the current task's agent / resume it; while a stop waits for its task the window offers no pause, because a paused task never finishes. |
| `NoNewTasks` / `AllowNewTasks` | Drain (finish current task, take nothing new) and its release. |
| `Quit` | Stop the relay and return to idle (the service keeps running); `finish_first` drains before stopping. |
| `Dismiss` | Take a named relay that ended by itself off the list of those that need the contributor. hivectl keeps it saved. |
| `DismissNotStartedAgain` | Offer the relays in `not_started_again` no more. hivectl keeps them saved. |
| `KeepContributing` | Take back a `Quit` or `Exit` that waits for its task: every relay it drained takes tasks again, and repairs, or with `relay` that relay alone. A relay that cannot take work again stays drained and keeps its quit, so the stop stays in sight to be taken back again; while a poll holds the hive's own relay the take-back is refused with `POLL_IN_PROGRESS`. Once any relay takes tasks again the service no longer ends. |
| `Exit` | Stop every relay, then end the service; `finish_first` finishes running tasks before. A relay that cannot be stopped refuses the exit unless `anyway` is set. |
| `JoinHive` | Join a hive on a hub, or at its own address. |
| `AcceptHttp` | Accept that the connection to a hive at an `http://` or `ws://` address is not encrypted. Until then `JoinHive`, `Start` and `AddRelay` refuse that hive. It is saved for the hive and that address. |
| `AddRelay` / `RemoveRelay` | Save a second, named relay for the joined hive (hivectl `hives add --relay`), with its own role, model, effort and AI tool (`tool`, one of the tools Forager can lend; without one, the tool Forager lends; an unknown tool is refused with `UNKNOWN_TOOL`) / remove one, stopping it first if Forager runs it. hivectl requires a model for a relay and keeps it with the relay; an add without one takes the model and effort of the hive's own relay, and is refused with `MODEL_REQUIRED` when there are none. A name that is a joined hive's profile is refused on the add, and a start or a removal naming one is refused too: hivectl resolves the hive profiles before relay names, so it would command that hive instead of the relay. |
| `EditRelay` | Save the role, model, effort and limits of one relay, the joined hive's own or a named one, for its next start. hivectl saves the model and effort of a named one (`hives relay edit`). A name that is another joined hive's profile is refused, as for a removal. `copies` changes how many of it run, at once. |
| `SetReserve` | Set the quota reserve percentage. An older window's way of changing the settings, still sent by the browser build (`forager-web`); a newer one sends `UpdateSettings`. |
| `UpdateSettings` | Change the settings the service saves: the quota reserve percentage, whether Forager starts at login, and the skin Forager wears in the browser — a built-in skin's name, `normal` for Forager's own look, or `of-the-hive` for the hive's own, which is saved as no choice; an unknown one is refused with `UNKNOWN_SKIN`. Each may be left out. The service is the only writer of the settings file — it caches the file at its start and writes the whole of it back on every change — so a window asks over the socket instead of writing the file itself: a read-modify-write from the window would lose one of the two writes. The desktop's own record of the start-at-login choice (the XDG autostart entry, or the Background portal's inside the Flatpak) stays with the window, applied after the service confirms the save. |
| `SetTaskLimit` | Set after how many new tasks a relay of an AI tool ends, 0 for no limit. Only for a tool whose usage hive cannot read. |
| `SetToolKey` | Keep an API key for an AI tool in the desktop's password store, as the variable `name`, one of the ones hivectl hands to a relay's container; any other is refused, since the variable goes to a program on the host. Tools that share the Claude Code backend name it differently: `ANTHROPIC_API_KEY` for OpenRouter and LiteLLM, `ANTHROPIC_AUTH_TOKEN` for llm-d and vLLM. `address` is the one of the server the key was entered for, empty for none. Relays started afterwards are given it. It is refused when another server's address was saved after the key was entered. |
| `RemoveToolKey` | Forget the API key kept for an AI tool, as the variable `name` it was saved under. |
| `SetToolAddress` | Save the address of the contributor's own server for an AI tool, or forget it when it is empty. Relays started afterwards use it. Another server's address, or an empty one, also removes the keys saved for the tool. |
| `SetRole` | Set the agent role the joined hive's relay asks for at its next start; no role goes back to general work. |
| `SetModel` | Save the model and effort the joined hive's relay is given at its next start; an empty model or effort is not chosen, and follows the default. |
| `SetDefaultModel` | Save the model and effort, for the default AI tool, of every hive without its own; an empty one is not chosen. |
| `SetSavedHiveTool` | Change the AI `tool` saved by hivectl for the chosen `hive`, or clear it and follow Preferences when the tool is absent. Requires `hives.set_ai_tool` and a stopped own relay. Clears the profile's model and effort and applies on the next start. |
| `SetTool` | Choose the AI tool of the joined hive, or the default without a `hive`; an empty tool has the hive follow the default. Refused with `TOOL_WHILE_RUNNING` while any relay runs, when that would change the joined hive's tool. |
| `SetLimits` | Set the memory and CPU limits of the joined hive's relays from their next start, or the defaults without a `hive`; a limit left out is not set. |
| `GiveConsent` | Record the agreement to the consent statement with this number, once for every hive and AI tool. A number that is not the service's own is refused with `CONSENT_CHANGED`. |
| `UpdateSetup` | Report the window's latest host and sign-in checks. |
| `StartSignIn` | Start a sign-in flow, `which` one: GitHub or an AI tool. Accepted but currently a no-op that returns the current state; sign-in flows run in the window process. |

The relay commands — `Start`, `Pause`, `Resume`, `NoNewTasks`,
`AllowNewTasks`, `Quit` and `SetRole` — carry an optional `relay` field
naming the relay they act on. Without it (an older window sends none) they
act on the joined hive's own relay; with one they act on that named relay
alone. `ForagerState` carries a `relays` list — the hive's own relay first,
then one row per named relay, each with its own mode, task, reason, quota
and role — while the single `relay`, `task`, `reason` and `quota` fields
keep describing the hive's own relay for windows written before the list.
Its `relay_roles` map holds the role saved for each relay, by name, so the
window can show the role of a relay that is not running. Which named relays
are saved is not in the state: the window reads that from hivectl's `hives
list` (the `joined_hives` command) and offers to start the ones the service
does not supervise.

An unparseable line on an authenticated connection gets `Error` code
`parse_error` and does not close the connection.

### Events (service → window)

| Event | Audience | Meaning |
| --- | --- | --- |
| `Reply` | Only the requester | Terminal success for `Hello` or a command: the state after it. |
| `Error` | Only the requester | Terminal failure: a stable `code` plus human-readable `text`. |
| `State` | Every connected window | Unsolicited state update. |
| `Notice` | Every connected window | Human-readable one-off notice (login expired, task handed back, running version withdrawn). |
| `Exiting` | Every connected window | The service is ending because of an `Exit`. The last event on the connection. |
| `VersionMismatch` | The connecting client | The service's supported protocol range, on handshake failure. |

Observer events can precede a command's terminal reply on the same socket:
the window's client (`crates/forager-core/src/service/client.rs`) reads
until it meets the `Reply` or `Error` for its command and updates its
cached state from any `State` seen along the way. `Reply` and `Error` are
sent only to the requester; every connected window also sees the `State`
events a command produced, in command order.

The window keeps the code of an `Error` beside its words at the boundary
the pages see (`ui/service-error.ts`), so a page that has to tell two
refusals apart matches the code, not the words: a start the contributor
cancelled (`START_CANCELLED`), a join waiting for the hive to approve the
request (`ACCESS_PENDING`), a hive whose unencrypted address is not
accepted yet (`HTTP_NOT_ACCEPTED`). The words are presentation and may
change in any release; the codes are stable, as the reason codes below are.

A refusal reaches code outside the service as one string — its words, then
the code in brackets at the end, as in
`Forager is still starting up. Try again in a moment. (START_IN_PROGRESS)`
— written by `forager_core::service::client::refusal_string`. A consumer
that has to tell two refusals apart reads the code back with the one
grammar that owns it, `forager_core::service::client::refusal_code`:
capitals, or lower-case words joined by `_` — at least two of them, so a
bracketed ending that is the words' own, such as `(os error 2)` or
`(unknown)`, is not taken for a code. `ui/service-error.ts` follows the
same grammar for the pages, and the tests on both keep the parsers in
agreement.

### Reply timeouts

The window waits 5 s for an ordinary reply, but longer for commands that
run hivectl: 120 s for `JoinHive` (network registration), 300 s for `Start`
(container launch, first status read, and up to 20 s for the relay's first
quota reading — 20 one-second looks, each a hivectl call, with a pause
asked for and given back at every sixth look; plus two hours for the
download of the relay's container image, see [below](#a-relay-start-that-takes-long)), 180 s for `Quit`, `Exit` and `KeepContributing`
(hivectl's own 60 s limit for each relay asked), 30 s for `Pause` (stopping the
task's agent within its ten-second limit), and 120 s for `AddRelay`,
`EditRelay`, `RemoveRelay` and `SetSavedHiveTool` (hivectl's own 60 s limit, plus stopping a running relay
first when removing). `JoinHive` and `Start` run off the service's state
lock (below), so other windows keep getting answers meanwhile. `AddRelay`,
`EditRelay`, `RemoveRelay` and `SetSavedHiveTool` do not: they run under it, so polls and other windows'
commands wait until hivectl answers.

The window waits 70 s for `SetToolKey`, `RemoveToolKey` and `SetToolAddress`: the
desktop may ask the contributor to unlock the password store, and the service
gives them a minute for it. These run off the state lock too.

### A relay start that takes long

The first start on a computer downloads the relay's container image, about
2 GB, before the relay can write a status. So `Start` asks
`hivectl relay start` with `--wait 10s`, and asks again while hivectl
answers that "its supervisor is still starting it": hivectl then waits for
the same relay (`wait_for_start` in `service/relay.rs`). The environment and
the API keys it hands on are read once, before the first question. After each such
answer the snapshot's `starting` says which relay it is, whether its image
is being downloaded (the last line of hivectl's launch log is
`Pulling <image>`) and since when. While it is, `starting.pull` has how many
bytes of the image are there and how many there are in all, from `image_pull`
in `hivectl relay status`. A hivectl that does not say (before 6.415.0), or
does not know yet, leaves it `null`.

- A start fails after 100 s in all that are not spent downloading, and a
  download after two hours. The relay is then stopped.

From its first moment, not only when it takes long, a start is known to the
service (`running_start` in `runtime.rs`):

- A `Quit`, for that relay or for all, an `Exit` and the end of the service
  cancel the start: they are answered once its relay is stopped, and the
  `Start` is answered with `START_CANCELLED`. A `Quit` of the relay it is a copy
  of does so too.
- Every command gets a number when it is asked for. For the first command of a
  connection that is when the window connects, which `send_command_after` does
  before the setup checks of a `Start`. What stops every relay gives up each
  `Start`, copy and `ResumeLending` with a lower number that did not have its turn.
- A relay that already runs takes "no new tasks" and a `Quit` meanwhile, and
  `KeepContributing` takes back a stop. Other commands that need a relay are refused
  with `START_IN_PROGRESS`.
- A relay whose start was given up and that did not stop is supervised like any
  other, as `NeedsAttention` with the reason `RELAY_STOP_FAILED`, because hivectl
  may still bring it up. Its name is in `left_running` until it is stopped.

## Protocol versioning and compatibility

- `PROTOCOL_VERSION` (currently 2) is the version the service speaks.
  Increment it on breaking changes — the constant's rule, stated in
  `protocol.rs`.
- `MIN_PROTOCOL_VERSION` (currently 2) is the oldest version the service
  accepts.
- A handshake is compatible when both sides are at least the minimum and
  the window's version is not newer than the service's
  (`versions_compatible`). A window older than the service is fine; a
  window newer than the service is not, because the window may send
  commands the service cannot parse.
- On mismatch the service sends one `VersionMismatch` event carrying its
  `min_version` and `max_version`, then closes. The window surfaces this
  as "The Forager service speaks protocol versions X to Y, not Z" on
  paths other than startup. At startup, a newer window meeting an older
  service (still running from before an upgrade) replaces it instead; a
  window meeting a service whose `min_version` is above its own version
  refuses to start and never replaces that newer service.

Adding a command or event, or a field to `ForagerState`, is a compatible
change when both sides tolerate unknown variants (serde does); changing
the meaning or shape of an existing message is not, and bumps
`PROTOCOL_VERSION`.

### A service of another build

An update does not end a background service that runs, and the version number
above does not show that it is old: it is raised only for breaking changes.
So the window that starts compares builds too. `build_id()`
(`crates/forager-core/src/version.rs`) is a hash of the running program file.
Nobody has to raise it. When the `build` in the service's answer is missing
or another one, `replace_other_build()` replaces the service, whichever of
the two is newer: the window the contributor started decides, also after
going back to an earlier release.

- It says Hello with a version one above the service's. Every build since
  #290 takes that as the takeover described under "Handshake": it gives its task back to
  the hive, stops its relays and lets go of the socket. No signal is needed,
  so this works between two Flatpak runs, where the process id of the service
  is not known.
- A service from before `named_running` does not save which relays ran, so the
  window saves them, from the state the service answered with: the hive's own
  relay in `lending_for`, the others in `named_running`. The new service then
  shows `LENDING_PAUSED_AFTER_RESTART` for exactly those.
- Only the start of the window does this. A window that loses its service
  later takes any service it can talk to, so two windows of different builds
  do not replace each other's service in turn.
- A service that does not end stays in use, as long as it speaks the window's
  protocol version. The reason is in the log.

## Reason codes and their stability guarantee

Everything the window shows about *why* Forager is idle or blocked travels
as a `Reason` (`crates/forager-core/src/reason.rs`) inside the state
snapshot. A reason is a stable code, plain-language text and an optional
suggested action:

| Code | Meaning |
| --- | --- |
| `PAUSED` | User explicitly paused. |
| `NO_WORK` | No work available from the hive. |
| `HANDED_BACK` | A pause lasted too long; the task was handed back to the hive. |
| `AGY_NOT_SIGNED_IN` | agy is not signed in, or the sign-in has not been noticed yet. |
| `FIRST_READING_AWAITED` | agy's usage has not been read yet; nobody has to act. |
| `MODEL_USAGE_UNREADABLE` | agy's usage was read, but nothing in it is about the relay's model. |
| `QUOTA_RESERVE_REACHED` | Quota reserve reached; waiting for reset. |
| `SPENDING_CAP_REACHED` | The relay spent as much as the monthly cap set for it in hivectl. |
| `QUOTA_UNMEASURABLE` | Quota cannot be measured; not starting work. |
| `AGY_SIGN_IN_NEEDED` | agy is not signed in, or its usage has not been read yet. |
| `TOOL_SIGN_IN_NEEDED` | The AI tool has to be signed in to on this computer first. |
| `TOOL_KEY_REFUSED` | The server of the AI tool refused the API key saved in Preferences, or asks for one and none is saved. |
| `KEY_LIMIT_REACHED` | Nothing is left of the OpenRouter key's own limit, so no new relay starts. |
| `TASKS_TAKEN` | The relay took as many new tasks as it was started with. It ends by itself, or has ended. |
| `LOGIN_EXPIRED` | Login expired (GitHub or Claude Code). |
| `MODEL_NOT_ACCEPTED` | Model not accepted by the hive. |
| `HIVE_TOO_OLD` | Hive version below the minimum. |
| `FEATURE_MISSING` | Optional feature missing on the hive. |
| `RUNTIME_MISSING` | Container runtime not available. |
| `CONSENT_NEEDED` | The consent statement is not agreed to yet. |
| `SETUP_INCOMPLETE` | Setup incomplete (hivectl, sign-in, etc.). |
| `HIVE_UNREACHABLE` | The hive could not be reached or gave an unreadable answer. |
| `RELAY_STATUS_UNREADABLE` | The relay's status could not be read for a while; the display may be stale. |
| `RELAY_STOPPED` | The relay is no longer running although Forager did not stop it. |
| `RELAY_STOP_FAILED` | Forager could not stop the relay, which may still take work. Shown until the relay stops, or is paused and resumed. |
| `RELAY_SUPERVISION_CRASHED` | Forager's own check on the relay crashed; the display may be stale. |
| `RELAY_START_FAILED` | Starting the relay failed; the action is what hivectl said. |
| `ROLE_REFUSED` | The hive refused the agent role the relay asked for; the action says why and what to ask the hive's owner for. |
| `LENDING_PAUSED_AFTER_RESTART` | The service started again and found the hive joined and consent recorded; lending stopped only because of the restart, and one action resumes it. |
| `UPDATE_AVAILABLE` | A newer Forager version is available. |

The codes are the stable part: they are serialised over the protocol, so
the window (and anything else that speaks it) may match on them. The text
and action strings are presentation and may change in any release. New
codes may be added; existing codes are not renamed or repurposed.

## The service state machine

The service's authority is `ServiceStateMachine`
(`crates/forager-core/src/service/state_machine.rs`), which owns the
single `ForagerState` snapshot and turns commands into state changes and
events. The snapshot (`crates/forager-core/src/state.rs`) carries the
protocol version, the mode, the joined hive, the relay and task views, one
row per named relay, the current reason, the quota view, what Forager does
once the running task is done (`after_task`, set while a `Quit` with
`finish_first` waits; `Draining` alone does not tell it from "no new
tasks"), a relay start that takes long (`starting`), an available update, the setup checklist and the hive's capabilities. The window renders
only this snapshot.

The **mode** is one of:

| Mode | Meaning |
| --- | --- |
| `Working` | Actively working on a task. |
| `Paused` | Paused by user request. |
| `Draining` | Finishing the current task, taking no new work. |
| `Idle` | Idle; the reason field says why. |
| `NeedsAttention` | Blocked on something only the contributor can fix. |

**A restart restores the joined hive.** Unless a relay outlived the service
— then it is adopted at startup, supervision resumes directly in the mode
the relay reports (`Working`, `Paused`, `Draining`, `Idle` or
`NeedsAttention`), and no Start is needed — the service begins from an
idle state, but at startup it reads hivectl's profiles
(`restore_joined_hive` in `runtime.rs`) and restores the hive the
contributor chose last (`chosen_hive` in the settings), or, when hivectl has
no such profile, the active profile (the hive the relay asks for work
first) as the joined hive, with its
consent and the role saved for its relay read from the persisted
settings, so the window shows the role Start will ask the hive for. When
the last service ended while the hive's own relay was lending (`lending_for`
in the settings, set by its start and cleared when the contributor stops it or
quits), or while a named relay was (below), the service enters
`NeedsAttention` with `LENDING_PAUSED_AFTER_RESTART` rather than silently
auto-starting work: the
tray asks for attention and one `ResumeLending` starts those relays again. Otherwise it is `Idle`
without a relay, and the page says that Forager is not contributing. A logout
or a newer window stops the relay with `StopForShutdown`, which keeps
`lending_for`. Cancelling the slow start of the hive's own relay is a stop
the contributor chose, so it clears `lending_for` as well. A drain an adopted
relay reports is kept as the contributor's "no new tasks" when the quota
allows a task, and as Forager's own quota hold when it does not, so the
poll releases it once the quota allows a task again rather than waiting
for the contributor to release a choice they never made.

**A relay left behind by "Quit anyway" is stopped, not adopted.** The
contributor chose to stop, so the next service must not go on with it. An
`Exit` with `anyway` saves the names of the relays that did not stop, named
ones too (`left_running` in the settings), and `adopt_orphaned_relay` stops
those before it looks for a relay to adopt. One of the hive's own that still
does not stop is adopted, so that its quota is watched, and shown as
`NeedsAttention` with the reason `RELAY_STOP_FAILED`, which the polls keep; a named one stays on the
list for the next service. A start takes its relay off the list.

**A copy of a relay is one more named relay.** hivectl derives `docs.2`,
`docs.3` and so on from the saved relay `docs` (its `relay.copies` feature), and
the hive's own relay has copies in the same way. The service starts, polls, pauses
and stops each by its own name, and gives it the AI tool, role, model and limits
of its relay. `relay_copies` in the settings has the numbers, and `waiting_copies`
in `state_machine.rs` the copies that should run and do not. A start of the relay
and a higher number add every missing copy. One that ended by itself is added too,
but not one that the contributor stopped or that took its new tasks: another
`EditRelay` does not bring that one back. `start_copies` in `runtime.rs` starts
those that wait one after another, without holding up the answer; a copy only starts
while its relay runs. It stops at the first one that does not start, or that has no
room in memory, and `copies_short` in the snapshot says why. One that is stopped
while it starts does not end it. "No new tasks" of the relay does: it cancels the
start of a copy as well, and `AllowNewTasks` starts those that wait. The free memory
is read once, before the first one, and each takes off what it may use. A smaller
number ends the last copies, each after its task. `relay stop` is given `--only`, because hivectl stops the
copies of a relay with it otherwise.
What people read has the name `docs 2`, made by `shown_name` in `settings.rs` and
`shownName` in `ui/relay-copies.ts`. A hive's name may itself end in `.2`, so the
exact name of a hive is looked for before a name is read as that of a copy.
hivectl's name stays in commands, addresses, the state, the settings, the log and
the report of the Feedback page.

**A named relay that ends by itself stays in the snapshot.** `finish_named_poll`
and the hand-back of a paused task move its row from `relays` to `ended`, with the
reason, so the window and the tray can say so. A start of that relay, its removal,
`Dismiss` and another hive take it out. It is not saved: a service started later
does not know it. A copy is told at its relay instead, in `copies_short`, and a
relay that took its new tasks ended as it should.

**The named relays come back after a restart too.** From the moment their start
begins until it is known that they do not run, the service keeps their names and
AI tools in its settings (`named_running`), as it keeps the hive's own relay in
`lending_for`: hivectl goes on with a start when the service is lost. After a crash,
`adopt_named_relays` supervises the ones that still run, with the checks of the
hive's own relay, so that the quota reserve and the pause limits hold for them
again. It asks only for those names: a relay that was started in a terminal is
left alone. A quit stops the named relays, which empties the list. A logout stops
them too and keeps it: the names in it that do not run are the ones that
"Start again" starts, and the reason `LENDING_PAUSED_AFTER_RESTART`
names them. Copies are not started from that list: `start_copies` follows the
start of their relay there too, so the number chosen last and the free memory
count, and a copy whose relay was stopped before does not come back. The offer
stands until each of them is started or removed, also over another logout or
crash: `named_running` and `lending_for` keep them until then. Stop contributing,
`DismissNotStartedAgain` and the choice of another hive take it away; a start of
one relay and another AI tool do not. The reason says it while nothing runs.
Beside a relay that runs, `not_started_again` in the snapshot has them, with their
copies, for the card of the Status page, because the one reason is then that of
the hive's own relay. A service that ends while "Start again" is at work, or
before hivectl has listed the hives, leaves the rest to the next one.
After a crash, a copy that no longer runs beside its relay is
told in `copies_short`, and one that still runs above the chosen number finishes
its task and stops.

**Long-running commands do not block other windows.** Joining a hive and
starting a relay run hivectl — a network registration or a container
launch — which outlasts a window's ordinary 5 s reply wait. The service
runs them outside the state lock (`Shared` in `runtime.rs`), serialised
per kind by the `joining`, `starting` and `polling` mutexes, and records
the outcome in the state machine when hivectl is done. A window that
disconnects mid-command does not lose the work: a start request that is
cancelled still records the relay it launched.

**Relay supervision** (`crates/forager-core/src/service/relay.rs`) polls
the relay's status through hivectl every 15 s and turns it into mode,
reason, task, quota and hold-deadline views. The poll enforces Forager's
policies (`policy.rs`): the hive version floor, the quota reserve (the
stricter of the contributor's reserve and the relay's own), the
requirement that tasks run in a Podman, Docker or krun container, and
handing a paused task back before the hive's hold expires — 5 minutes
before the hive's hold deadline when it reports one, otherwise after 25
minutes of pause. A pause made or ended with hivectl in a terminal counts
too, from the first poll that sees it. `hivectl relay resume` ends a drain
too, with a pause or without one, so that poll makes one again that the
contributor's "no new tasks" or the reserve still needs. The relay reads a resume up to two
seconds late, so "paused" within 5 s of Forager's own resume is not taken
for a new pause. Four consecutive unreadable polls (about a minute) move
the service to `NeedsAttention` with `RELAY_STATUS_UNREADABLE`.

**What a relay does beside its task.** A relay repairs the contributor's own
pull requests in sessions of their own, beside its task or without one, and looks
at the open ones for comments. The running ones of the `tasks` in `hivectl relay
status` other than the `primary` go to the window as `relay.beside`. The relay
counts as working then, so a stop that waits for its task waits for them too, and
no other hive can be chosen. A drain does not refuse new repairs, which is what
"No new tasks" and a pause promise. A stop that waits (`Relay::finish`) does: it
also runs `hivectl relay intake <name> --stop`, when hivectl has `relay.intake`,
and `KeepContributing` runs it with `--resume`. hivectl answers once the relay
does it, within 15 s. The request is for one run of the relay, so a new start is
free of it. A relay that a lost service left so is told to take repairs again
when the next one adopts it, if it is also drained or paused: without that, the
contributor did it in a terminal.

**Named relays.** Beside the joined hive's own relay — named after the
hive's hivectl profile — the machine supervises any number of named
relays (`hivectl hives add <hive> --relay <name>`, saved and started
through `AddRelay` and a `Start` naming the relay), each with its own
AI tool, the one it was added with, and its own `Relay` supervision,
poll crash backup, pause hand-back timer, drain and quit state, kept
in one entry per relay name. A name that is a joined
hive's profile is refused — hivectl resolves the profiles before relay
names, so it would command that hive instead of the relay — on the add,
the start and the removal alike, covering relays saved with hivectl in a
shell too. The 15 s poll checks every
supervised relay, each in a blocking task of its own; a quit stops them
all, and a hive switch is refused while any of them is working or paused,
or has a task or a repair in flight.
The quota reserve stays one setting for all of them: the relays share one
AI account, so each is held at the same threshold. The snapshot carries the
saved one as `quota_reserve_percent`, with or without a relay, so the window
can show it before a start. `SetReserve` saves it before it applies it: one
that cannot be saved changes nothing.

**A tool without a usage reading.** For an AI tool that is
`Usage::NotReadable` in `tools.rs` there is no reserve. A missing reading does
not hold or stop its relay, and the window shows no usage. `Start` sets
`HIVE_CONTRIBUTOR_QUOTA_GUARD=off`, so the relay works without a reading, but
not for a relay with a monthly spending cap in hivectl: hive's check is what
holds that cap, and such a relay works without a reading anyway. It also sets
`HIVE_MAX_NEW_TASKS` to the number saved for the tool with `SetTaskLimit` (3
when none is, not set for no limit), which the snapshot carries as
`task_limit`. The relay counts, not Forager: hivectl reports the count as
`batch`, which the snapshot carries as `relay.tasks` and the `TASKS_TAKEN`
reason names, so a relay that Forager adopts keeps the limit
it was started with. After the last task the relay takes only fixes to its own
pull requests, then ends. Forager remembers that it had taken them all, shows
`TASKS_TAKEN` and does not start another: each start allows the whole number
again, so only the contributor makes one.

**The limit of an OpenRouter key.** Forager reads
`GET https://openrouter.ai/api/v1/key` with the saved key when the key is
saved and when a relay starts, and the snapshot carries the answer as
`openrouter_credit`: `cents_left` is what is left of the key's own limit, or
`null` for a key without one. With nothing left, no new relay starts
(`KEY_LIMIT_REACHED`). A running relay is adopted and goes on, and an answer
that cannot be read holds no start back. Nothing reads the figure in between.

**Agent roles.** A relay can ask its hive for an agent role (hive's
`HIVE_AGENT_ROLE`). The contributor's choice is kept in Forager's settings
per relay name (`relay_roles`), `SetRole` changes it for the joined hive's
relay, and the snapshot carries it as `relay_role`. Start passes it to
`hivectl relay start` in that call's environment, and hivectl hands it on to
the relay it launches. The running relay's own role is on its relay view
(`relay.role`): a relay keeps the role it started with, so the two differ
after a change until the next start. Both fields are left out of the
snapshot when there is no role, so a window from before roles reads the same
state it always did. A start the hive refuses for the role ends in
`ROLE_REFUSED` (`role_refusal` in `hive/hivectl.rs` recognises the hive's
sentences in what hivectl printed). The role is keyed by relay name, so
each supervised relay — the hive's own and every named one — keeps its
own.

**Model and effort.** The model and reasoning effort a relay is started
with are kept the same way, apart from the role: in the settings per relay
name (`relay_models`), the two together. `SetModel` saves them for the
joined hive's relay; it names the hive and is refused (`MODEL_NOT_JOINED`)
for any other. A value a relay start would refuse, or an effort Forager does
not offer, is refused when it is saved (`INVALID_MODEL`). The snapshot
carries what the next start uses as `relay_model`, left out when there is no
model. Start passes it to `hivectl relay start` beside the role; without a
model it passes neither. The model and effort Forager started the
running relay with are on its relay view (`relay.model`), left out when it
was given none and for an adopted relay, so the two differ after a change
until the next start. A profile that saves its own model or effort
in hivectl keeps it.

`tool` in the settings is the default AI tool, and `hive_tools` has the tool of
each hive that has its own (`Settings::tool_for`). The snapshot carries the
joined hive's as `tool`, what it has of its own as `hive_tool`, and the default
tool with its model and task limit as `defaults`, for the pages that are for
every hive. `hive_tools` is in it too: with the relays hivectl lists, it says
whose key each AI tool in Preferences has (`otherAccess` in
`ui/other-access.ts`).

`default_models` in the settings has the model and effort, by AI tool, of every
hive without its own; `SetDefaultModel` saves the default tool's. An empty value
in `relay_models` is not chosen: the hive's own relay then takes the default
(`Settings::model_for`), and effort `high` when there is none. The effort in
the name of an agy model wins over both. A tool the effort does not reach
(`tools::takes_effort`) is given none, and the window shows no effort for it. Its
relay tells the hive `default`, not known, so the hive's rules are asked for
without one too. The snapshot carries the two as
`default_model` and `hive_model`, for the window to show which value is the
hive's own. A named relay does not follow the defaults: hivectl keeps the model
it was added with, or was last given with `EditRelay`. Whether the hive accepts the default is for the window to
ask before a start, as for any other choice.

**Limits.** How much memory and how many CPUs the container of a relay may use
is in the settings twice: `default_limits` for every hive, and `hive_limits`,
by hive name, for what a hive has of its own. `SetLimits` saves either, whole.
A start takes the hive's own value for each limit, or else the default, and
passes it to `hivectl relay start` as `HIVE_CONTAINER_MEMORY` and
`HIVE_CONTAINER_CPUS`; a limit nobody chose is not passed, so hivectl's own
applies. The hive's named relays get the same limits, except for what a relay has
of its own in `relay_limits`, which `EditRelay` saves. `started_limits` in the
snapshot has what each relay was started with, and nothing for one that ran
already when Forager took it over. The snapshot carries
`default_limits` and the joined hive's `hive_limits`. The window reads what this
computer has with the `computer` command, to offer only limits it can give.

**Timers.** The relay poll runs every 15 s; the update check
(`update_check.rs`) runs at start, then 24 h after a check that got an
answer and 1 h after a check that failed (`next_update_check` in
`service/runtime.rs`). Its result goes to `record_update_check`, which sets
`update_available` when a newer release exists and sets
`update_check_failing` from the third failed check in a row, clearing it on
the first check that gets an answer. That check also records
`update_check_last_ok`, when the last answer came, kept in the settings
file so a restart does not forget it; the window's failing line says
"Cannot check for Forager updates since \<date\>", falling back to the line
without a date when no check ever got an answer. The failure count is kept
in memory, so a restart starts it again. The check also reads the
repository's list of withdrawn releases and sets `known_bad` (the running
version was withdrawn as faulty, with the version to install instead),
clearing it when the version is not listed, the list is missing or its
`schema` is unknown; a check that fails leaves it as it is.
Forager never updates itself.

## How state reaches the window

`watch_state()` (`src-tauri/src/service/mod.rs`) is the window's single
bridge. It connects as a client, emits the current state to the frontend
as the `forager://state` Tauri event, shows it on the tray, and then
forwards every `State` event the service streams. If the connection is
lost or cannot be made, it emits `forager://disconnected`, shows the
disconnected tray, and retries once a second — so a restarted service is
picked up automatically, and the window keeps rendering whatever the new
service reports.

**How Forager quits.** "Quit Forager", in the sidebar of every page and in the
tray menu, only opens the Status page at `#quit`. That page asks, and shows a
refusal. The answer runs `quit_forager` in `commands.rs`:

1. It sends `Exit` and waits for the service's answer. While a task is
   finished first the window process stays as it was, or ends if its window
   is closed and there is no tray; the service ends by itself either way.
2. When the service answers that it is ending, or `watch_state()` gets its
   `Exiting`, `leave()` marks the window process as leaving, hides its
   windows, waits up to 5 s for the service's socket to be free, and exits,
   which removes the tray icon. A process that is leaving starts no service:
   every start goes through `ensure_service_running()` in
   `src-tauri/src/service/mod.rs`, which refuses then.
3. When the service refuses or cannot be reached, nothing ends and the dialog
   says why. "Quit anyway" sends `Exit` with `anyway`; a service that does not
   take that either is ended with the signal a logout sends, and the window
   process leaves in any case.

`Notice` events become desktop notifications (login expired, task handed
back, running version withdrawn); everything else the window shows comes
from the state snapshot.

## Forager in the browser

Forager is becoming browser-first (#798). `crates/forager-web` is a third
way into the same background service: the program `forager-web` serves the
pages of `ui/` on `127.0.0.1` and answers the commands they call, so they
run in the person's own browser. Its `--service` mode is the background
service, `forager-core`'s `ForagerService`, run as the window runs it. It
turns the service's `Notice` events into desktop notifications through
`org.freedesktop.Notifications` on the session bus, not through Tauri.

```
browser tab ──HTTP on 127.0.0.1──▶ forager-web ──Unix socket──▶ background service
   ui/ + ui/browser.ts               (guard, commands,              (forager-web --service,
                                      events)                         or the window's)
session tab ──HTTP on 127.0.0.2──▶    (session, its own cookie
                                      and its four commands)
```

- `ui/tauri.ts` uses the window's API when the page is in the window, and
  `ui/browser.ts` when it isn't: a command is a `POST` to
  `/api/invoke/<command>`, with the arguments the window takes. Events and
  the messages of channels come over one stream of server-sent events,
  `/api/events`. The server sends the last state first.
- `crates/forager-web/src/commands.rs` answers each command as
  `src-tauri/src/commands.rs` does: every command a page of the window can
  call is answered, on one of the two origins. A command that opens a
  window, opens the browser or moves the main window answers instead with
  what the tab does (open a tab, move this one, close it); the ones that
  open the person's browser outside Forager — a sign-in, a report on GitHub
  — open it from here. A test checks the commands against
  the window's list in `src-tauri/src/main.rs`, and against what the pages
  call. The setup checks of the first-run page are `forager-core`'s
  (`crates/forager-core/src/setup/`), which the window answers its pages
  from too; the sign-ins around them are `signin.rs`, the browser
  version's own; the Feedback page's are `feedback.rs`. Both processes
  write the log under the XDG state dir, in `forager-core`'s
  `logging.rs`, where the Feedback page's diagnostics read it from.
- `session.rs` shows a relay's live session in a tab, as
  `src-tauri/src/session.rs` does in a window: the same reading of the
  screen, the same control of it, the same rules. A session tab is served on
  an origin of its own, `127.0.0.2` — another origin to a browser, as two
  websites are — because what a session shows is written by an AI at work on
  other people's repositories. The server hands a session tab an `HttpOnly`
  cookie that names one relay's session, and from that origin a tab may call
  only the four session commands, for that relay and no other, and nothing
  else: not the pages' commands, not another relay's session, not the stream
  of events. The pages' origin refuses every request the session origin
  sends it, as it refuses any other website's, and the two origins cannot
  read each other's cookies. The program decides which relay a tab shows; it
  never rests on what the page says about itself.
- `pages.rs` reads the files of `ui/`: from inside the program when it was
  built with the feature `embed-ui`, as the released one is, or from the
  folder `FORAGER_UI_DIR` names.
- `watch.rs` follows the service as `watch_state()` does. It passes each
  state to every tab, sends `forager://disconnected` while the service
  doesn't answer, and starts the service again a few times. When the service
  sends `Exiting`, it sends `forager://exited` to every tab, and the program
  ends. The quit the service refused ends it by a signal, which carries no
  `Exiting`: `leave` is set before that signal, so nothing starts the
  service again and the tabs hear `forager://exited` all the same.
- One Forager runs at a time. The port (47837, or a free one when that is
  taken) and the secret are in `$XDG_RUNTIME_DIR/forager/browser.json`, mode
  0600, trusted only while the process it names runs. Another start reads
  them, asks the running server for a one-time ticket on `/launch/ticket`,
  opens a tab with it — only at that server's own `127.0.0.1` address — and
  ends.

Every request passes `guard.rs` first, and every connection passes `peer.rs`.
[Forager in the browser](browser.md#how-it-is-kept-safe) lists the rules.

## Where the code lives

| Path | Contents |
| --- | --- |
| `crates/forager-core/src/protocol.rs` | Protocol version, token, commands, events, framing. |
| `crates/forager-core/src/reason.rs` | The stable reason codes. |
| `crates/forager-core/src/state.rs` | `ForagerState`, modes, views, setup checks. |
| `crates/forager-core/src/service/socket.rs` | Socket directory, token file, lock, listener, handshake. |
| `crates/forager-core/src/service/client.rs` | The window's client: connect, hello, per-command timeouts. |
| `crates/forager-core/src/service/runtime.rs` | `ForagerService`, `Shared`, `ensure_service_running`, timers. |
| `crates/forager-core/src/service/state_machine.rs` | Command handling and state transitions. |
| `crates/forager-core/src/service/relay.rs` | Relay start and supervision, hand-back timing. |
| `crates/forager-core/src/service/policy.rs` | Version floor, quota verdict, isolation. |
| `crates/forager-core/src/service/notify.rs` | Login-expiry, AI-tool sign-in, hand-back and withdrawn-release notices. |
| `crates/forager-core/src/service/update_check.rs` | Newer-release check. |
| `crates/forager-core/src/session.rs` | Snapshots of a relay's live tmux session, and typing in it. |
| `crates/forager-core/src/setup/` | First-run prerequisite and sign-in checks, and the help that goes with them. |
| `crates/forager-core/src/logging.rs` | The rolling log file under the XDG state dir every process writes. |
| `crates/forager-core/src/hive/` | The `Hive` interface over hivectl and hive's HTTP API. |
| `src-tauri/src/main.rs` | Entry point; `--service` mode split. |
| `src-tauri/src/service/mod.rs` | Window side: `watch_state`, `run_service`. |
| `src-tauri/src/tray.rs` | Tray as a state surface. |
| `src-tauri/src/session.rs` | The windows that show a session, and the only command they may call. |
| `crates/forager-web/` | Forager in the browser: the local web server, its checks, and `--service` with notifications. |
| `ui/` | Frontend; listens for `forager://state`. `ui/browser.ts` makes its calls in a browser tab. |

## Design history

The decisions behind this split are recorded in the design document on
the `hive-session/43be56f3b6e1` work branch
([decisions-and-research.md](https://github.com/hivecommons/forager/blob/hive-session/43be56f3b6e1/docs/design/forager/decisions-and-research.md)),
which the hive change proposals in [docs/hive-changes](hive-changes/README.md)
cite. This document is the in-repo reference for the architecture as it
ships; where the two disagree, the code and this document win.
