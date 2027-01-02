//! Start and supervise the relay through hivectl, and turn its status into
//! Forager's state and reasons.

use crate::hive::hivectl::{self, StartCause, StartFailure};
use crate::hive::{Hive, HiveError, RelayQuota, RelayStatus, STILL_STARTING, TaskCount};
use crate::reason::{LoginType, Reason};
use crate::service::policy::{self, QuotaVerdict};
use crate::state::{
    self, BesideView, Capabilities, HiveRef, ImagePull, Mode, QuotaView, RelayView, TaskView,
};
use crate::tools::{self, SignIn, Usage};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

mod time;
mod waits;

use time::now_unix;
use waits::UNREADABLE_LIMIT;
pub use time::{rfc3339_unix, unix_rfc3339};
pub use waits::RESTART_LIMIT;

/// What the window shows for one relay status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub mode: Mode,
    pub reason: Option<Reason>,
    pub relay: RelayView,
    pub task: Option<TaskView>,
    pub quota: Option<QuotaView>,
    /// When the hive takes the paused task back, when it reports one.
    pub hold_deadline: Option<Instant>,
}

impl Observation {
    /// Whether the relay does anything: its hive's task, or something beside it.
    pub fn works(&self) -> bool {
        self.task.is_some() || !self.relay.beside.is_empty()
    }

    /// Whether hivectl answered without knowing what the relay does.
    pub fn knows_nothing(&self) -> bool {
        matches!(&self.relay.status, state::RelayStatus::Error(why) if hivectl::status_unreadable(why))
    }
}

/// How long before the hive's hold deadline Forager hands a paused task
/// back, so the hive never has to take it back itself
/// (docs/hive-changes/paused-state-and-hand-back.md, "Fallback until it
/// lands").
pub const HAND_BACK_MARGIN: Duration = Duration::from_secs(5 * 60);

/// How long a pause may last when the hive reports no hold deadline (it has
/// no paused state): the task is handed back before the 30-minute lease and
/// progress watchdog would fail it.
pub const UNHELD_PAUSE_LIMIT: Duration = Duration::from_secs(25 * 60);

/// How often Forager looks for a started relay's first quota reading.
const FIRST_READING_CHECK: Duration = Duration::from_secs(1);

/// How many looks the first quota reading gets: 20 s in all. The relay's
/// usage publisher gives up on its first request after 10 s, and
/// [`FIRST_READING_RENEWAL`] may add about 8 s until the reading is seen.
const FIRST_READING_CHECKS: u32 = 20;

/// After how many looks Forager makes the relay write its status again. A
/// relay repeats a quota reading for 5 s before it reads the quota again.
const FIRST_READING_RENEWAL: u32 = 6;

/// How long after a resume a relay's status can still say "paused": hivectl
/// only writes the resume down, and the relay reads that every two seconds.
const RESUME_SEEN: Duration = Duration::from_secs(5);

/// Whether a task paused at `paused_at` must be handed back at `now`: a
/// margin before the hive's `hold_deadline` when it reports one, otherwise
/// once the pause has lasted [`UNHELD_PAUSE_LIMIT`].
pub fn hand_back_due(paused_at: Instant, hold_deadline: Option<Instant>, now: Instant) -> bool {
    match hold_deadline {
        Some(deadline) => now + HAND_BACK_MARGIN >= deadline,
        None => now >= paused_at + UNHELD_PAUSE_LIMIT,
    }
}

/// What handing a paused task back did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandBack {
    /// The hive released the task at once.
    pub handed_back: bool,
    /// The relay stopped, so it takes no new work.
    pub stopped: bool,
}

/// The result of checking on a running relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    /// The relay runs; this is what it is doing.
    Running(Observation),
    /// Forager stopped the relay, for this reason. `relay_stopped` is false
    /// when even the stop failed: the relay may still take work, so the
    /// window must not show it as stopped.
    Stopped {
        reason: Reason,
        relay_stopped: bool,
    },
}

/// A relay Forager started and supervises. Cloned for the copy a poll leaves
/// behind, so a poll that crashes with the relay inside it cannot orphan the
/// still-running relay.
#[derive(Debug, Clone)]
pub struct Relay {
    profile: String,
    /// The agent role the relay asked its hive for when it started, if any.
    role: Option<String>,
    /// The AI tool the relay runs, one of [`crate::tools::TOOLS`].
    tool: String,
    /// The model and effort the relay was started with, if it was given any
    /// and Forager started it itself.
    model: Option<crate::settings::SavedModel>,
    reserve_percent: u8,
    /// A sign-in that hivectl said has expired, while the relay is held and has
    /// no quota reading.
    expired_login: Option<Reason>,
    /// Forager drained the relay itself because the quota allows no new
    /// task, and resumes it once the quota allows one again.
    held_for_quota: bool,
    /// The contributor drained the relay ("no new tasks", or a quit that
    /// finishes first). Forager's poll releases neither this hold nor its
    /// own quota hold while it lasts; only the contributor's choice does,
    /// through [`Relay::release`].
    contributor_held: bool,
    /// A pause ended in a terminal took the contributor's drain with it, and
    /// the drain has not been made again yet.
    drain_lost: bool,
    /// The contributor paused the relay, freezing the current task's agent.
    /// Forager's poll neither drains nor resumes a relay while it lasts;
    /// only the contributor's choice does, through [`Relay::resume`].
    contributor_paused: bool,
    /// When Forager last ended a pause, one of its own or the contributor's.
    pause_ended: Option<Instant>,
    /// The last stop that a failed check asked for did not work.
    stop_failed: bool,
    /// When hivectl first answered that the relay's supervisor is bringing
    /// it back after ending its container, so it is not read as one that
    /// ended. Reset once the relay runs again.
    restart_began: Option<Instant>,
    /// When hivectl first answered a status that says nothing about the
    /// relay, because it could not read what the relay does. Reset once a
    /// status is read again.
    unread_since: Option<Instant>,
    /// hivectl advertised `relay.pause`, so the agent can be frozen.
    can_pause: bool,
    /// hivectl advertised `relay.intake`, so repairs can be refused.
    can_refuse_repairs: bool,
    /// The relay takes no repairs either, because a stop waits for what it does.
    refuses_repairs: bool,
    /// The relay was found refusing repairs for such a stop, which is over.
    left_refusing: bool,
    /// The number of new tasks the relay was limited to, once it has taken
    /// them all or runs the last. It then ends by itself, and hivectl says
    /// nothing of the number any more.
    reached_limit: Option<u32>,
    /// The task that is running, as it was first read.
    first_seen_task: Option<FirstSeenTask>,
    /// The version of the relay's hive could not be read when the relay was
    /// found running, so it is still to be checked.
    version_unchecked: bool,
    /// It ran already when Forager took it over, so Forager does not know what
    /// it was started with.
    found: bool,
}

/// A running task and the count of new tasks first read with it, which tells
/// whether the count rose while the task ran.
#[derive(Debug, Clone)]
struct FirstSeenTask {
    started_at: String,
    /// [`TaskCount::taken`] in the first status that named the task.
    taken: u32,
}

impl Relay {
    /// A relay Forager will supervise for `profile`, judging the quota
    /// against `reserve_percent` held back. `role` is the agent role it
    /// asked its hive for, if any, and `tool` the AI tool it runs.
    fn new(
        capabilities: &Capabilities,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
    ) -> Self {
        Relay {
            profile: profile.to_string(),
            role: role.map(str::to_string),
            tool: tool.to_string(),
            model: None,
            reserve_percent: reserve_percent.min(100),
            expired_login: None,
            held_for_quota: false,
            contributor_held: false,
            drain_lost: false,
            contributor_paused: false,
            pause_ended: None,
            stop_failed: false,
            restart_began: None,
            unread_since: None,
            can_pause: capabilities.hivectl_relay_pause,
            can_refuse_repairs: capabilities.hivectl_relay_intake,
            refuses_repairs: false,
            left_refusing: false,
            reached_limit: None,
            first_seen_task: None,
            version_unchecked: false,
            found: false,
        }
    }

    /// Read the relay's first status and enforce the guarantees Start and
    /// adoption both make: it runs in a container, its quota can be read,
    /// and it is held to the reserve. A relay that fails a check is
    /// stopped — before it takes a task — so no relay runs that Forager
    /// does not supervise. An `adopted` relay that reports itself drained
    /// was drained before the service was lost, and hivectl does not say
    /// by whom: a drain the quota reading explains — the quota allowed no
    /// new task, so Forager's own poll held the relay — is kept as
    /// Forager's hold, which the poll releases once the quota allows a
    /// task again; anything else is the contributor's "no new tasks", or a
    /// quit that finishes first, kept as a drain the contributor can
    /// release. An `adopted` agy relay without a quota reading is kept, as
    /// one just started is: it may still wait for its sign-in, which is
    /// made inside its container. [`Relay::supervise`] drains it when it is
    /// not held yet.
    fn first_observation(
        &mut self,
        hive: &dyn Hive,
        adopted: bool,
    ) -> Result<Observation, Reason> {
        let mut status = match hive.relay_status(&self.profile) {
            Ok(status) => status,
            // The next check asks again, and does not end the task meanwhile.
            Err(e) if adopted => return Err(e.to_reason()),
            Err(e) => return Err(self.stop_reason(hive, e.to_reason(), None)),
        };
        // hivectl says `draining` only while a drained relay finishes a task.
        let drained =
            status.status == "draining" || status.idle_reason.as_deref() == Some("drained");
        if adopted && drained {
            if self.verdict(&status).allows_new_task() {
                self.contributor_held = true;
            } else {
                self.held_for_quota = true;
            }
        }
        // A service that was lost while a stop waited left it so: it drains the
        // relay before that. Without a drain it was done in a terminal.
        self.left_refusing = adopted && status.intake_stopped && !takes_new_tasks(&status);
        if policy::isolation(&status).is_none() {
            return Err(self.stop_reason(hive, Reason::runtime_missing(), status.quota.as_ref()));
        }
        if !self.quota_is_readable(&status) {
            if !adopted {
                status = self.first_reading(hive, status)?;
            } else if !tools::signs_in_in_container(&self.tool) {
                return Err(self.stop_reason(
                    hive,
                    Reason::quota_unmeasurable(),
                    status.quota.as_ref(),
                ));
            }
        }
        match self.supervise(hive, status) {
            Poll::Running(observation) => Ok(observation),
            Poll::Stopped { reason, .. } => Err(reason),
        }
    }

    /// Start a relay for `profile` that holds `reserve_percent` of the quota
    /// back. Refuses a hive below the version floor; stops the relay again,
    /// before it takes a task, when it does not run in a container or its
    /// quota cannot be read.
    pub fn start(
        hive: &dyn Hive,
        capabilities: &Capabilities,
        profile: &str,
        reserve_percent: u8,
    ) -> Result<(Relay, Observation), Reason> {
        Self::start_as(hive, capabilities, profile, reserve_percent, None)
    }

    /// [`Relay::start`] for a relay that asks its hive for the agent role
    /// `role`. `None` asks for no role, exactly as [`Relay::start`] does.
    /// The role belongs to this relay alone: another relay, started under
    /// another name, carries its own. When the hive refuses the role, the
    /// reason says why and what to ask the hive's owner for.
    pub fn start_as(
        hive: &dyn Hive,
        capabilities: &Capabilities,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
    ) -> Result<(Relay, Observation), Reason> {
        Self::start_with_model(hive, capabilities, profile, reserve_percent, role, None)
    }

    /// [`Relay::start_as`] for a relay that is also given the model and
    /// effort `model`. `None` gives it none, exactly as [`Relay::start_as`]
    /// does: the relay then runs what its hivectl profile saves, or the AI
    /// tool's defaults.
    pub fn start_with_model(
        hive: &dyn Hive,
        capabilities: &Capabilities,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        model: Option<crate::hive::RelayModel<'_>>,
    ) -> Result<(Relay, Observation), Reason> {
        let tool = crate::join::DEFAULT_TOOL;
        Self::start_with_tool(hive, capabilities, profile, reserve_percent, role, tool, model, None)
    }

    /// [`Relay::start_with_model`] for a relay that runs the AI tool `tool`.
    ///
    /// agy is signed in inside the relay's container, so a relay of it that
    /// gives no quota reading is not stopped: it is kept, drained, and takes
    /// its first task once a reading comes. A relay of a tool whose usage hive
    /// cannot read works without one, and ends after `max_new_tasks` new
    /// tasks.
    #[allow(clippy::too_many_arguments)]
    pub fn start_with_tool(
        hive: &dyn Hive,
        capabilities: &Capabilities,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
        model: Option<crate::hive::RelayModel<'_>>,
        max_new_tasks: Option<u32>,
    ) -> Result<(Relay, Observation), Reason> {
        Self::start_watched(
            hive,
            capabilities,
            profile,
            reserve_percent,
            role,
            tool,
            model,
            max_new_tasks,
            None,
        )
    }

    /// [`Relay::start_with_tool`] with `watch`, which hears that the start
    /// takes long and can cancel it. Without it the start gets no time for a
    /// long download: nobody could see it or stop it.
    #[allow(clippy::too_many_arguments)]
    pub fn start_watched(
        hive: &dyn Hive,
        capabilities: &Capabilities,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
        model: Option<crate::hive::RelayModel<'_>>,
        max_new_tasks: Option<u32>,
        watch: Option<&StartWatch>,
    ) -> Result<(Relay, Observation), Reason> {
        if !capabilities.hivectl_relay_control {
            return Err(Reason::feature_missing("relay_control"));
        }
        let version = hive.hive_version(profile).map_err(|e| e.to_reason())?;
        policy::check_hive_version(version.as_deref())?;

        let reserve_percent = reserve_percent.min(100);
        let mut relay = Relay::new(capabilities, profile, reserve_percent, role, tool);
        relay.model = model.map(|given| crate::settings::SavedModel {
            model: given.model.to_string(),
            effort: given.effort.to_string(),
        });
        let started = match watch {
            Some(watch) => {
                let wait = &mut |ask: &dyn Fn() -> _| wait_for_start(hive, profile, watch, ask);
                hive.relay_start_steps(profile, reserve_percent, role, tool, model, max_new_tasks, wait)
            }
            None => {
                hive.relay_start_with_tool(profile, reserve_percent, role, tool, model, max_new_tasks)
            }
        };
        if let Err(e) = started {
            // hivectl starts the relay under a detached supervisor, which
            // keeps bringing it up after hivectl stopped waiting or was
            // killed. Stop it, so no relay runs that Forager does not
            // supervise.
            if let Err(stop) = hive.relay_stop(profile) {
                log_warning(&format!(
                    "could not stop the relay after a failed start: {stop}"
                ));
                // The stop did not go through, so the relay the service keeps
                // an eye on may still come up: a check that finds it stopped
                // with its supervisor running retries the stop, rather than
                // reading that as a relay that comes back.
                relay.stop_failed = true;
                if let Some(watch) = watch {
                    watch.keep_unstopped(&relay);
                }
            }
            return Err(start_failure(&e, role, tool));
        }
        let observation = relay.first_observation(hive, false).inspect_err(|_| {
            if let Some(watch) = watch.filter(|_| relay.stop_failed) {
                watch.keep_unstopped(&relay);
            }
        })?;
        if let Some(watch) = watch.filter(|watch| watch.cancelled()) {
            // Cancelled while the relay came up.
            if !relay.stop(hive) {
                watch.keep_unstopped(&relay);
            }
            return Err(start_failure(&HiveError::Other("cancelled".into()), role, tool));
        }
        Ok((relay, observation))
    }

    /// Adopt a relay that already runs for `profile`: one a previous
    /// Forager service started and lost uncleanly — its detached supervisor
    /// kept it taking tasks — or one started with hivectl by hand. The
    /// relay is restored into Forager's supervision, so polls, quota
    /// checks and pause deadlines resume, instead of a second relay being
    /// started beside it. A drain the contributor chose before the service
    /// was lost is kept, as "no new tasks"; a quit that was waiting for its
    /// task to finish is kept as a "no new tasks" drain the contributor can
    /// release, not resumed as a quit; a drain the quota explains is kept
    /// as Forager's own hold, released by the poll when the quota allows a
    /// task again. `Ok(None)` when hivectl's status
    /// shows no running relay for the profile, cannot be read, or hivectl
    /// lacks the relay control verbs: no relay was found, so nothing is
    /// adopted or stopped. A relay that is found but cannot be supervised —
    /// a hive below the version floor, outside a container, quota unreadable —
    /// is stopped, the way a failed start is. A question that fails stops
    /// nothing: the version of the hive is asked for again at each check. `tool` is the AI tool Forager
    /// lends, since hivectl's status does not name the relay's: an agy relay
    /// whose quota is unreadable is kept, held, until it is signed in.
    pub fn adopt(
        hive: &dyn Hive,
        capabilities: &Capabilities,
        profile: &str,
        reserve_percent: u8,
        tool: &str,
    ) -> Result<Option<(Relay, Observation)>, Reason> {
        if !relay_runs_for(capabilities, hive, profile) {
            return Ok(None);
        }
        adopt_profile(hive, capabilities, profile, reserve_percent, tool).map(Some)
    }

    /// Whether the relay is held by the contributor's drain.
    pub fn contributor_held(&self) -> bool {
        self.contributor_held
    }

    fn quota_is_readable(&self, status: &RelayStatus) -> bool {
        self.verdict(status) != QuotaVerdict::Unreadable
    }

    /// What `status` allows. A reading the relay reports is always judged:
    /// an adopted relay may run another tool than the one Forager lends.
    /// Only without a usable one is a tool whose usage hive cannot read let
    /// through.
    fn verdict(&self, status: &RelayStatus) -> QuotaVerdict {
        match policy::quota_verdict(status.quota.as_ref(), self.reserve_percent) {
            QuotaVerdict::Unreadable if !tools::usage_is_readable(&self.tool) => {
                QuotaVerdict::NotReadable
            }
            verdict => verdict,
        }
    }

    /// Wait for the first quota reading of a relay that has just started and
    /// whose first `status` has none: its usage publisher starts together
    /// with it and may write the reading a moment later. The relay is
    /// drained first, so it takes no task that nothing measures; the caller's
    /// [`Relay::supervise`] releases that hold once the quota allows a task.
    /// Returns the first status with a reading, or of a relay that ended.
    /// Stops the relay when it cannot be held, no reading comes in time, or
    /// a pause asked for to make the relay write its status cannot be given
    /// back. A pause the contributor makes with hivectl while Forager waits
    /// is kept — only Resume unfreezes it — and stops the renewal asks, so
    /// the reading then comes with the contributor's own pause or not at
    /// all.
    fn first_reading(
        &mut self,
        hive: &dyn Hive,
        mut status: RelayStatus,
    ) -> Result<RelayStatus, Reason> {
        self.hold_for_first_reading(hive, &status)?;
        for check in 1..=FIRST_READING_CHECKS {
            hive.wait(FIRST_READING_CHECK);
            // The relay writes its status only when something changes, and a
            // drained relay has little to report. Going from drain to pause
            // and back makes it write one, with the quota read again, and
            // lets it take no task in between. A pause the contributor made
            // is not renewed: giving it back would need a resume, which only
            // Resume may do.
            let renew = self.can_pause
                && check % FIRST_READING_RENEWAL == 0
                && !self.contributor_paused;
            let mut paused_by_us = false;
            if renew {
                match hive.relay_pause(&self.profile) {
                    Ok(()) => paused_by_us = true,
                    Err(e) => {
                        log_warning(&format!(
                            "could not have the relay read its quota again: {e}"
                        ));
                    }
                }
            }
            let read = self.read_status(hive);
            status = match read {
                Ok(status) => status,
                Err(e) => return Err(self.stop_reason(hive, e.to_reason(), None)),
            };
            let ended = status.status == "stopped" || policy::isolation(&status).is_none();
            // The pause was asked for only to have the status written, and
            // is given back at once — here, inside the look it was asked
            // in, not when the loop ends — so it cannot leak into the
            // supervised state and read, at the next poll, as one the
            // contributor made. A relay that ended needs no give-back.
            if paused_by_us && !ended {
                self.give_back_renewal_pause(hive, &status)?;
            }
            if !paused_by_us && status.status == "paused" {
                // No pause of Forager's own stands: the last one was given
                // back inside its look. This one the contributor made with
                // hivectl while Forager waited — or a pause whose request
                // outlived a failed renewal ask, which stays just as well,
                // for only Resume to undo.
                self.contributor_paused = true;
            }
            if ended || self.quota_is_readable(&status) {
                if paused_by_us && status.status == "paused" {
                    // The status was read under Forager's own pause, which
                    // is given back by now: it must not be taken for one the
                    // contributor made.
                    without_pause(&mut status);
                }
                return Ok(status);
            }
        }
        if tools::signs_in_in_container(&self.tool) {
            // Held since the first look: the poll releases it once there is a
            // reading, which needs the contributor's sign-in.
            return Ok(status);
        }
        Err(self.stop_reason(hive, Reason::quota_unmeasurable(), status.quota.as_ref()))
    }

    /// Give back a pause Forager asked for to have the relay write its
    /// status again. `hivectl relay resume` clears the pause and the drain
    /// with it, so the hold is asked for again after it; a pause of
    /// Forager's own that stayed would read, at the next poll, as one the
    /// contributor made, which only Resume unfreezes. A contributor pause
    /// made with hivectl in the moment between Forager's pause and this
    /// give-back cannot be told from Forager's own, and is undone with it.
    /// Stops the relay when the pause cannot be given back: a relay Forager
    /// cannot unpause is not one it can supervise.
    fn give_back_renewal_pause(
        &mut self,
        hive: &dyn Hive,
        status: &RelayStatus,
    ) -> Result<(), Reason> {
        if let Err(e) = self.end_pause(hive) {
            log_warning(&format!("could not give back the pause asked for the status: {e}"));
            let reason = Reason::relay_start_failed(&format!(
                "could not take back the relay pause asked for its quota reading: {e}"
            ));
            return Err(self.stop_reason(hive, reason, status.quota.as_ref()));
        }
        self.hold_for_first_reading(hive, status)
    }

    /// Drain the relay until its first quota reading, or stop it when it
    /// cannot be drained.
    fn hold_for_first_reading(
        &mut self,
        hive: &dyn Hive,
        status: &RelayStatus,
    ) -> Result<(), Reason> {
        if let Err(e) = hive.relay_drain(&self.profile) {
            log_warning(&format!("could not hold the relay for its first quota reading: {e}"));
            return Err(self.stop_reason(hive, Reason::quota_unmeasurable(), status.quota.as_ref()));
        }
        self.held_for_quota = true;
        Ok(())
    }

    /// The hivectl profile the relay runs for.
    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// The AI tool the relay runs.
    pub fn tool(&self) -> &str {
        &self.tool
    }

    /// Whether the relay ran already when Forager took it over.
    pub fn was_found(&self) -> bool {
        self.found
    }

    /// The agent role the relay asked its hive for when it started, if any.
    pub fn role(&self) -> Option<&str> {
        self.role.as_deref()
    }

    /// What the window shows for `status`, with this relay's role, model and
    /// effort on it.
    fn observe(&self, status: &RelayStatus, verdict: QuotaVerdict) -> Observation {
        let mut observation = observe(status, verdict, now_unix());
        observation.relay.role = self.role.clone();
        observation.relay.model = self.model.clone();
        if let Some(quota) = &mut observation.quota {
            if status.quota.as_ref().is_some_and(|read| read.tool.is_none()) {
                quota.tool = self.tool.clone();
            }
        }
        let cause = status.quota.as_ref().and_then(|quota| quota.cause.as_deref());
        if matches!(observation.reason, Some(Reason::QuotaUnmeasurable { .. })) {
            if self.expired_login.is_some() {
                observation.reason = self.expired_login.clone();
            } else if self.tool == crate::join::DEFAULT_TOOL && cause == Some("probe_failed") {
                observation.reason = Some(Reason::claude_reading_failed());
            }
        }
        if tools::signs_in_in_container(&self.tool) {
            // A relay with an error does not only wait for its first reading.
            let failed = matches!(observation.relay.status, state::RelayStatus::Error(_));
            let cause = cause.filter(|cause| !failed || *cause != "awaiting_first_reading");
            observation.reason = observation.reason.map(|reason| for_agy(reason, cause));
            // Nobody has to act on a wait.
            if observation.mode == Mode::NeedsAttention
                && matches!(observation.reason, Some(Reason::FirstReadingAwaited { .. }))
            {
                observation.mode = Mode::Idle;
            }
        }
        observation.reason = observation.reason.map(|reason| for_tool(reason, &self.tool));
        observation
    }

    /// The reserve Forager judges the quota against.
    pub fn reserve_percent(&self) -> u8 {
        self.reserve_percent
    }

    /// Change the reserve Forager judges the quota against. The relay keeps
    /// the one it was started with until it is started again.
    pub fn set_reserve_percent(&mut self, percent: u8) {
        self.reserve_percent = percent.min(100);
    }

    /// Drain the relay for a contributor's choice — "no new tasks", or a
    /// quit that finishes first: the task running finishes, no new one
    /// starts, and `hivectl relay resume` undoes it. Draining is
    /// idempotent, so a relay Forager already holds for the quota simply
    /// stays held. The hold is remembered, so Forager's own poll releases
    /// neither it nor its quota hold after a reset; only the contributor's
    /// choice does, through [`Relay::release`].
    pub fn hold(&mut self, hive: &dyn Hive) -> Result<(), HiveError> {
        hive.relay_drain(&self.profile)?;
        self.contributor_held = true;
        self.drain_lost = false;
        Ok(())
    }

    /// [`Relay::hold`] for a stop that waits for what the relay does. The relay
    /// takes no repairs of its own pull requests either: each one would put the
    /// stop off again. A relay that goes on taking them only stops later, so
    /// that is no error.
    pub fn finish(&mut self, hive: &dyn Hive) -> Result<(), HiveError> {
        self.hold(hive)?;
        // The stop before is over, but this one refuses them as well.
        self.left_refusing = false;
        if self.can_refuse_repairs && !self.refuses_repairs {
            self.refuse_repairs(hive);
        }
        Ok(())
    }

    fn refuse_repairs(&mut self, hive: &dyn Hive) {
        // A request that hivectl gave up on may still reach the relay.
        self.refuses_repairs = true;
        if let Err(e) = hive.relay_intake(&self.profile, true) {
            log_warning(&format!("could not have the relay refuse repairs: {e}"));
        }
    }

    /// Take new work again, the way turning "no new tasks" off or going
    /// back to work does. A relay Forager itself holds for the quota stays
    /// held: the poll releases that hold once the quota allows a task
    /// again. A relay the contributor paused stays paused: `hivectl relay
    /// resume` would unfreeze the task's agent, which only Resume may do.
    /// Without a contributor's drain to undo, there is nothing to do. Repairs
    /// that [`Relay::finish`] refused come first: a relay that still refuses
    /// them stays drained, and its stop goes on. One that stays drained for
    /// another reason refuses them again.
    pub fn release(&mut self, hive: &dyn Hive) -> Result<(), HiveError> {
        let refused = self.refuses_repairs;
        if refused {
            hive.relay_intake(&self.profile, false)?;
            self.refuses_repairs = false;
        }
        if !self.contributor_held {
            return Ok(());
        }
        if self.held_for_quota || self.contributor_paused {
            self.contributor_held = false;
            return Ok(());
        }
        // The hold is forgotten only once hivectl has lifted the drain, so
        // a release that failed can be tried again.
        if let Err(e) = hive.relay_resume(&self.profile) {
            if refused {
                self.refuse_repairs(hive);
            }
            return Err(e);
        }
        self.contributor_held = false;
        Ok(())
    }

    /// Whether hivectl advertised `relay.pause`: without it a pause cannot
    /// be made, so it must be refused rather than faked.
    pub fn can_pause(&self) -> bool {
        self.can_pause
    }

    /// Pause the relay: the current task's agent stops (no new tool calls
    /// or output) and the relay takes no new work. `hivectl relay pause`
    /// answers once the agent has stopped — within its ten-second limit —
    /// so a pause that returns has actually happened. The hold is
    /// remembered, so Forager's own poll neither drains nor resumes the
    /// relay while it lasts; only the contributor's choice does, through
    /// [`Relay::resume`]. Returns the post-pause observation when available.
    pub fn pause(&mut self, hive: &dyn Hive) -> Result<Option<Observation>, HiveError> {
        if let Err(e) = hive.relay_pause(&self.profile) {
            self.withdraw_pause(hive);
            return Err(e);
        }
        self.contributor_paused = true;
        self.pause_ended = None;
        // Pausing is how the contributor keeps a relay whose stop did not go
        // through, so the stop is no longer owed: a later answer that the
        // relay's supervisor brings it back is read as that, not as a stop to
        // retry.
        self.stop_failed = false;
        let status = match hive.relay_status(&self.profile) {
            Ok(status) => status,
            Err(e) => {
                log_warning(&format!("could not read the paused relay's status: {e}"));
                return Ok(None);
            }
        };
        Ok(Some(self.observe(&status, self.verdict(&status))))
    }

    /// Take back a pause request that did not complete. hivectl writes the
    /// request before it waits and leaves it standing when the wait runs out,
    /// or when Forager's limit kills hivectl first, so the relay could still
    /// freeze the agent after Forager said the task keeps running. `hivectl
    /// relay resume` withdraws it. It also clears a drain, so Forager's own
    /// quota hold is put back.
    fn withdraw_pause(&mut self, hive: &dyn Hive) {
        if let Err(e) = self.end_pause(hive) {
            log_warning(&format!("could not withdraw the pause request: {e}"));
            return;
        }
        if self.held_for_quota {
            self.held_for_quota = match hive.relay_drain(&self.profile) {
                Ok(()) => true,
                Err(e) => {
                    log_warning(&format!(
                        "could not restore the quota hold after withdrawing the pause: {e}"
                    ));
                    false
                }
            };
        }
    }

    /// End a pause. The relay does it up to two seconds later.
    fn end_pause(&mut self, hive: &dyn Hive) -> Result<(), HiveError> {
        hive.relay_resume(&self.profile)?;
        self.pause_ended = Some(hive.now());
        Ok(())
    }

    /// Read the relay's status. A pause that Forager ended a moment ago, and
    /// that the relay still reports, is left out: it is over.
    fn read_status(&self, hive: &dyn Hive) -> Result<RelayStatus, HiveError> {
        let just_ended = self
            .pause_ended
            .is_some_and(|ended| hive.now().duration_since(ended) < RESUME_SEEN);
        let mut status = hive.relay_status(&self.profile)?;
        if just_ended && status.status == "paused" {
            without_pause(&mut status);
        }
        Ok(status)
    }

    /// Whether the contributor's pause holds the task's agent frozen.
    pub fn is_paused(&self) -> bool {
        self.contributor_paused
    }

    /// Give a paused task back to the hive before its hold runs out, then
    /// stop the relay so it takes no new task while nobody is there. A
    /// hand-back that fails still stops the relay — hivectl's stop hands
    /// the task back first, or leaves it to the lease — so the agent never
    /// stays frozen on a task past the hive's limit. The pause is over once
    /// either went through; when both failed it stays, for the next poll to
    /// try again.
    pub fn hand_back(&mut self, hive: &dyn Hive) -> HandBack {
        log_warning(&format!(
            "stopping the relay {}: {} (the paused task reached its time limit)",
            self.profile,
            Reason::handed_back().code()
        ));
        let handed_back = match hive.relay_hand_back(&self.profile) {
            Ok(()) => true,
            Err(e) => {
                log_warning(&format!("could not hand the paused task back: {e}"));
                false
            }
        };
        let stopped = self.stop(hive);
        if handed_back || stopped {
            self.contributor_paused = false;
        }
        HandBack {
            handed_back,
            stopped,
        }
    }

    /// Continue the paused task, the way Resume does: the same task runs
    /// on. Without a contributor's pause to undo, there is nothing to do.
    pub fn resume(&mut self, hive: &dyn Hive) -> Result<(), HiveError> {
        if !self.contributor_paused {
            return Ok(());
        }
        self.end_pause(hive)?;
        self.contributor_paused = false;
        if self.held_for_quota {
            // Resume clears the drain too. If restoring it fails, let the
            // poll retry the quota hold and stop the relay if it can't drain.
            self.held_for_quota = match hive.relay_drain(&self.profile) {
                Ok(()) => true,
                Err(e) => {
                    log_warning(&format!(
                        "could not restore the quota hold after resume: {e}"
                    ));
                    false
                }
            };
        }
        Ok(())
    }

    /// Stop the relay, as a quit does: hivectl hands the task it holds
    /// back first. Says whether the relay stopped: one whose stop failed
    /// may still take work, so it must not be shown as stopped.
    pub fn stop(&mut self, hive: &dyn Hive) -> bool {
        let stopped = hive.relay_stop(&self.profile).is_ok();
        if !stopped {
            log_warning("could not stop the relay: it may still take work");
        }
        // A stop that did not go through is remembered, so a later check
        // that finds the relay stopped does not read that as a relay its
        // supervisor brings back, but retries the stop.
        self.stop_failed = !stopped;
        stopped
    }

    /// Read the relay's status and act on it: hold new work while the quota
    /// allows none (stopping the relay when it cannot be held), release
    /// Forager's own hold once it does (a contributor's drain, recorded by
    /// [`Relay::hold`], always stays), and stop a relay that ended by itself
    /// or left its container.
    pub fn poll(&mut self, hive: &dyn Hive) -> Result<Poll, HiveError> {
        let status = self.read_status(hive)?;
        Ok(self.supervise(hive, status))
    }

    fn supervise(&mut self, hive: &dyn Hive, status: RelayStatus) -> Poll {
        // hivectl reports no isolation for a relay that is not running, so
        // this comes before the isolation check: the relay ended by itself,
        // which is not a missing container runtime. The stop is still asked
        // for, as before: it does nothing to a relay that has ended, and it
        // ends one that hivectl could not see for a moment.
        // One that took all its tasks was going to end.
        if status.status == "stopped" {
            // hivectl ends a relay's container and starts a new one when it
            // updates the relay by itself, while the relay's supervisor keeps
            // running: such an answer is not an end, but a relay that comes
            // back by itself. It is left alone and the page says that it is
            // starting, until it comes back or this has lasted too long. A
            // relay whose stop did not go through — a start that was given
            // up, a quit that could not stop it — is stopped here all the
            // same: this check is what retries the stop.
            if !self.stop_failed && status.idle_reason.as_deref() == Some(STILL_STARTING) {
                let began = *self.restart_began.get_or_insert_with(|| hive.now());
                if hive.now().duration_since(began) < RESTART_LIMIT {
                    return Poll::Running(waits::starting_again(self, &status));
                }
            }
            let reason = self
                .reached_limit
                .map_or_else(Reason::relay_stopped, |limit| Reason::tasks_taken(limit, true));
            return self.stop_for(hive, reason, status.quota.as_ref());
        }
        // The relay runs, so a later answer that its supervisor brings it
        // back starts its own wait.
        self.restart_began = None;
        if self.version_unchecked {
            if let Ok(version) = hive.hive_version(&self.profile) {
                self.version_unchecked = false;
                if let Err(reason) = policy::check_hive_version(version.as_deref()) {
                    return self.stop_for(hive, reason, status.quota.as_ref());
                }
            }
        }
        // The relay writes its status just before it counts the task it has
        // taken, and may end between two polls once that one is finished. So
        // the last task is told by the one that is running. A count that rose
        // while that task runs includes it already. One that included it when
        // it was first read cannot be told apart.
        self.first_seen_task = match (&status.current_task, &status.tasks) {
            (Some(task), Some(tasks)) => match self.first_seen_task.take() {
                Some(seen) if seen.started_at == task.started_at => Some(seen),
                _ => Some(FirstSeenTask {
                    started_at: task.started_at.clone(),
                    taken: tasks.taken,
                }),
            },
            _ => None,
        };
        let taken_at_first = self.first_seen_task.as_ref().map(|seen| seen.taken);
        let last_task_is_running = |tasks: &TaskCount| {
            taken_at_first == Some(tasks.taken) && tasks.taken.saturating_add(1) >= tasks.limit
        };
        self.reached_limit = status
            .tasks
            .filter(|tasks| tasks.done || last_task_is_running(tasks))
            .map(|tasks| tasks.limit);
        let not_read = status.status == "error"
            && status.idle_reason.as_deref().is_some_and(hivectl::status_unreadable);
        if policy::isolation(&status).is_none() && !not_read {
            return self.stop_for(hive, Reason::runtime_missing(), status.quota.as_ref());
        }
        if not_read {
            // An answer that says nothing about the relay — hivectl could not
            // read what it does — is handled like no answer at all: the relay
            // goes on, and the next check decides. Asking it to take no new
            // tasks would fail for the same reason the status could not be
            // read, and a failure there stops a relay that is fine. The
            // observation knows nothing, so the service counts this check as
            // one that could not read and keeps what the page shows. Waited
            // out this long, the relay is stopped instead: with nothing to
            // read, its quota reserve cannot be held.
            let since = *self.unread_since.get_or_insert_with(|| hive.now());
            if hive.now().duration_since(since) < UNREADABLE_LIMIT {
                return Poll::Running(self.observe(&status, QuotaVerdict::NotReadable));
            }
            return self.stop_for(
                hive,
                Reason::status_unreadable_for_too_long(),
                status.quota.as_ref(),
            );
        }
        // The relay answered, so a later answer that says nothing starts its
        // own wait.
        self.unread_since = None;
        // A pause the relay reports is one Resume must undo, even when
        // Forager did not record it: one made with hivectl directly, or a
        // failed pause whose request could not be withdrawn. One it no longer
        // reports was ended in a terminal, and with it Forager's own hold and
        // the contributor's drain. A status that could not be read does not say
        // so, nor does a pause that was asked for and has not begun.
        let pending = status.idle_reason.as_deref() == Some("pause_pending");
        match status.status.as_str() {
            "paused" => self.contributor_paused = true,
            "error" | "unknown" => {}
            _ if pending || !self.contributor_paused => {}
            _ => {
                self.contributor_paused = false;
                self.held_for_quota = false;
                self.drain_lost = self.contributor_held;
            }
        }
        // `hivectl relay resume` in a terminal ends a drain without a pause too.
        let undrained = takes_new_tasks(&status);
        self.drain_lost |= undrained && self.contributor_held;
        // The window still shows "no new tasks", or a quit that finishes
        // first, so the drain is made again. The next poll retries a failure.
        if self.drain_lost && self.contributor_held && !self.contributor_paused {
            match hive.relay_drain(&self.profile) {
                Ok(()) => self.drain_lost = false,
                Err(e) => log_warning(&format!("could not hold the relay again: {e}")),
            }
        }
        if self.left_refusing {
            match hive.relay_intake(&self.profile, false) {
                Ok(()) => self.left_refusing = false,
                Err(e) => log_warning(&format!("could not have the relay take repairs again: {e}")),
            }
        }
        let verdict = self.verdict(&status);
        let held = self.held_for_quota && !undrained;
        if !verdict.allows_new_task() && !held && !self.contributor_paused {
            // A relay that holds by itself has nothing to drain; draining
            // is idempotent, so a relay that does not is held here. A relay
            // that cannot be held is stopped rather than left open to work.
            // A paused relay takes no new work already: the contributor's
            // pause is not disturbed.
            if let Err(e) = hive.relay_drain(&self.profile) {
                log_warning(&format!("could not hold the relay for quota: {e}"));
                let reason = verdict.reason().unwrap_or_else(Reason::quota_unmeasurable);
                return self.stop_for(hive, reason, status.quota.as_ref());
            }
            self.held_for_quota = true;
        } else if verdict.allows_new_task()
            && self.held_for_quota
            && !self.contributor_held
            && !self.contributor_paused
        {
            match hive.relay_resume(&self.profile) {
                Ok(()) => self.held_for_quota = false,
                Err(e) => log_warning(&format!("could not release the quota hold: {e}")),
            }
        }
        // hivectl names a hold before the sign-in, so it no longer says that a
        // sign-in expired once Forager holds the relay.
        let expired = status_reason(&status).filter(|why| matches!(why, Reason::LoginExpired { .. }));
        let hidden = verdict == QuotaVerdict::Unreadable && status.idle_reason.as_deref() == Some("drained");
        if expired.is_some() || !hidden {
            self.expired_login = expired;
        }
        Poll::Running(self.observe(&status, verdict))
    }

    /// Stop the relay for `reason`, saying whether the stop went through: a
    /// relay whose stop failed may still take work, so it must not be shown
    /// as stopped. Writes one line to the log with the reason and the quota
    /// reading, `quota`, that was judged.
    fn stop_for(&mut self, hive: &dyn Hive, reason: Reason, quota: Option<&RelayQuota>) -> Poll {
        let reason = for_tool(reason, &self.tool);
        log_warning(&format!(
            "stopping the relay {}: {} ({})",
            self.profile,
            reason.code(),
            self.describe_quota(quota)
        ));
        let relay_stopped = hive.relay_stop(&self.profile).is_ok();
        self.stop_failed = !relay_stopped;
        if !relay_stopped {
            log_warning("could not stop the relay: it may still take work");
        }
        Poll::Stopped {
            reason,
            relay_stopped,
        }
    }

    /// The quota reading a stop was decided on, for the log. The source is
    /// text from hivectl, so only the words it is known to use are repeated.
    fn describe_quota(&self, quota: Option<&RelayQuota>) -> String {
        let source = match quota.map(|quota| quota.source.as_str()) {
            None => "none",
            Some(known @ ("automatic" | "file" | "unprovisioned")) => known,
            Some(_) => "other",
        };
        let left = quota
            .and_then(|quota| quota.left_percent)
            .map_or_else(|| "unknown".to_string(), |left| format!("{left}%"));
        let reserve = quota
            .and_then(|quota| quota.reserve_percent)
            .map_or(self.reserve_percent, |relay| relay.max(self.reserve_percent));
        format!("quota source {source}, left {left}, reserve {reserve}%")
    }

    /// Stop the relay for `reason` and report only the reason, as the start
    /// path does: a Start that will not run says why it refused.
    fn stop_reason(
        &mut self,
        hive: &dyn Hive,
        reason: Reason,
        quota: Option<&RelayQuota>,
    ) -> Reason {
        match self.stop_for(hive, reason, quota) {
            Poll::Stopped { reason, .. } => reason,
            Poll::Running(_) => unreachable!("stop_for always stops the relay"),
        }
    }
}

/// Whether `status` says that nothing keeps the relay from new tasks. hivectl
/// names a drain before everything but a pause and a hand-back that it was asked
/// for (`relayStatusFromSnapshot` in hive's relay_lifecycle.go).
fn takes_new_tasks(status: &RelayStatus) -> bool {
    let why = status.idle_reason.as_deref();
    match status.status.as_str() {
        "working" => why.is_none(),
        "idle" | "held" => !matches!(why, Some("drained" | "handed_back")),
        _ => false,
    }
}

/// Have `status` say what the relay does without the pause it reports.
fn without_pause(status: &mut RelayStatus) {
    let state = if status.current_task.is_some() { "working" } else { "idle" };
    status.status = state.to_string();
    status.idle_reason = None;
}

/// How long one [`Hive::relay_start_step`] waits for the relay, in seconds,
/// before it answers that the relay is still being started.
const START_STEP_SECONDS: u32 = 10;

/// How long a relay may take to start, in seconds, besides the download of
/// its container image.
const START_LIMIT_SECONDS: u32 = 100;

/// How long that download may take: 2 GB in this time is about 2.4 Mbit/s.
/// The contributor can cancel it, so this only ends one that hangs.
pub(super) const DOWNLOAD_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);

/// What the service and a relay start that takes long tell each other.
#[derive(Debug, Clone)]
pub struct StartWatch {
    /// The contributor cancelled the start.
    cancelled: Arc<AtomicBool>,
    /// The relay of a start that failed or was cancelled, when it could not be
    /// stopped.
    unstopped: Arc<Mutex<Option<Relay>>>,
    /// Told, each time hivectl answers that the relay is still being started,
    /// whether its container image is being downloaded, and how much of it is.
    progress: UnboundedSender<(bool, Option<ImagePull>)>,
}

impl StartWatch {
    pub fn new(progress: UnboundedSender<(bool, Option<ImagePull>)>) -> Self {
        StartWatch {
            cancelled: Arc::default(),
            unstopped: Arc::default(),
            progress,
        }
    }

    /// Give the start up: its relay is stopped as soon as hivectl answers.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn keep_unstopped(&self, relay: &Relay) {
        *self.unstopped.lock().unwrap_or_else(|e| e.into_inner()) = Some(relay.clone());
    }

    /// The relay, when it may still run although its start is over.
    pub fn unstopped(&self) -> Option<Relay> {
        self.unstopped.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// Start a relay with `ask`, and ask again while hivectl answers that it is
/// still being started: hivectl then waits for the same relay. The download
/// of its container image has its own, long limit.
fn wait_for_start(
    hive: &dyn Hive,
    profile: &str,
    watch: &StartWatch,
    ask: impl Fn() -> Result<(), HiveError>,
) -> Result<(), HiveError> {
    let (mut downloading, mut otherwise) = (0, 0);
    loop {
        let answer = ask();
        if answer.is_ok() && downloading + otherwise > 0 {
            // The download is over; the relay's first quota reading is next.
            let _ = watch.progress.send((false, None));
            // Asked again in the moment between the relay's start and its
            // first status, hivectl does not wait for that status.
            for _ in 0..20 {
                match hive.relay_status(profile) {
                    Ok(status) if status.status == "error" => hive.wait(Duration::from_millis(500)),
                    _ => break,
                }
            }
        }
        let Err(HiveError::HivectlFailed { command, code, stderr }) = &answer else {
            return answer;
        };
        let download = match StartFailure::from_stderr(stderr) {
            StartFailure::StillStarting { downloading, .. } => downloading,
            _ => return answer,
        };
        if watch.cancelled() {
            return answer;
        }
        *(if download { &mut downloading } else { &mut otherwise }) += START_STEP_SECONDS;
        let failed = |why: String| {
            // What hivectl said first, that the relay is still being started,
            // ends here; the end of the launch log below it stays.
            let log = stderr.split_once('\n').map_or("", |(_, log)| log);
            Err(HiveError::HivectlFailed {
                command: command.clone(),
                code: *code,
                stderr: format!("Error: {why}\n{log}"),
            })
        };
        if u64::from(downloading) >= DOWNLOAD_LIMIT.as_secs() {
            return failed("the download of the relay's container image did not finish in 2 hours".into());
        }
        if otherwise >= START_LIMIT_SECONDS {
            return failed(format!("the relay did not start within {START_LIMIT_SECONDS} seconds"));
        }
        let pull = if download { hive.image_pull(profile) } else { None };
        let _ = watch.progress.send((download, pull));
    }
}

/// The command that signs in to `tool` on this computer, for a tool that is
/// signed in to that way.
fn sign_in_command(tool: &str) -> Option<&'static str> {
    match tools::find(tool)?.sign_in {
        SignIn::Computer { command } => Some(command),
        _ => None,
    }
}

/// `reason` in the words that fit `tool`: a tool that is signed in to on this
/// computer has its own command to do so, and its own cause for a missing
/// usage reading. One that uses the GitHub sign-in needs that one renewed.
fn for_tool(reason: Reason, tool: &str) -> Reason {
    let Some(tool) = tools::find(tool) else {
        return reason;
    };
    match (reason, &tool.sign_in, &tool.usage) {
        (
            Reason::LoginExpired { which: LoginType::Claude, .. },
            SignIn::Computer { command },
            _,
        ) => Reason::tool_sign_in_needed(command),
        (Reason::LoginExpired { which: LoginType::Claude, .. }, SignIn::GitHub, _) => {
            Reason::login_expired(LoginType::Github)
        }
        (
            Reason::QuotaUnmeasurable { .. },
            SignIn::Computer { command },
            Usage::Readable { no_reading: Some(why) },
        ) => Reason::QuotaUnmeasurable {
            action: format!("{why}. Run {command} in a terminal, then start again"),
        },
        // Such a tool has no sign-in. hive reports a key that its server refused
        // as an expired one.
        (
            Reason::LoginExpired { which: LoginType::Claude, .. },
            SignIn::Preferences { .. },
            _,
        ) => Reason::tool_key_refused(),
        (other, ..) => other,
    }
}

/// Why a relay start failed, from the hive layer's classification of what
/// hivectl printed ([`StartFailure`]). When hivectl itself failed, the
/// reason carries what it printed, so the contributor sees the cause instead
/// of being sent to a setup checklist with nothing missing; text that
/// carries a token is neither shown nor logged. Any other error keeps its
/// usual reason.
///
/// A hive that refuses the agent role the relay asked for gets its own
/// reason: hivectl's last line is then the launcher's, not the hive's, and
/// the hive's own sentence names config keys a contributor cannot change.
/// The reason says in plain words what was refused and what to ask the
/// hive's owner for. `role` is the role the relay asked for; when the hive
/// names another one, the owner's assignment replaced the request, and the
/// reason says that instead.
fn start_failure(error: &HiveError, role: Option<&str>, tool: &str) -> Reason {
    let HiveError::HivectlFailed { stderr, .. } = error else {
        return error.to_reason();
    };
    let failure = StartFailure::from_stderr(stderr);
    let cause = failure.cause();
    if matches!(cause, Some(StartCause::TokenLeaked)) {
        log_warning("could not start the relay: hivectl's output carries a token and is withheld");
        return Reason::relay_start_failed("");
    }
    log_warning(&format!("could not start the relay: {error}"));
    if let Some(StartCause::RoleRefused { why, named }) = cause {
        match (named.as_deref(), role) {
            (Some(named), asked) if asked != Some(named) => {
                return Reason::assigned_role_refused(named, asked);
            }
            (_, Some(asked)) => return Reason::role_refused(asked, *why),
            _ => {}
        }
    }
    if matches!(cause, Some(StartCause::NotSignedIn)) {
        if let Some(command) = sign_in_command(tool) {
            return Reason::tool_sign_in_needed(command);
        }
    }
    if matches!(cause, Some(StartCause::NeedsModel)) {
        return Reason::relay_start_failed(
            "Choose a model first: this AI tool does not start without one",
        );
    }
    Reason::relay_start_failed(stderr)
}

/// Relay-path warnings nothing else surfaces. Both processes run under the
/// subscriber `main` installs (the shared rolling log file, see `logging`
/// in the web server), so a warn! lands there; the eprintln! this replaced
/// wrote to a stderr the service's spawn nulls anyway.
fn log_warning(message: &str) {
    tracing::warn!("{message}");
}

/// Whether a relay runs for `profile`, asked of hivectl's own runtime
/// record: `relay status <profile>` reports `stopped` for a relay that is
/// not running. (`hives list` shows only a profile's saved extra relays,
/// never the default relay Forager starts, so it cannot answer this.)
/// Without the relay control verbs Forager can neither supervise nor stop a
/// relay, so nothing is adopted and an older installation keeps today's
/// behavior. A status that cannot be read shows no relay: a Start on such
/// a host still starts its own.
fn relay_runs_for(capabilities: &Capabilities, hive: &dyn Hive, profile: &str) -> bool {
    if !capabilities.hivectl_relay_control {
        return false;
    }
    runs(hive, profile) == Some(true)
}

/// Whether the relay `profile` runs. None when hivectl gives no answer, or one
/// that says it could not find out.
pub fn runs(hive: &dyn Hive, profile: &str) -> Option<bool> {
    let unknown = match hive.relay_status(profile) {
        Ok(status) => {
            match status.idle_reason {
                Some(why) if status.status == "error" && hivectl::status_unreadable(&why) => why,
                // It comes up by itself once its container image is there.
                Some(why) if why == STILL_STARTING => why,
                _ => return Some(status.status != "stopped"),
            }
        }
        Err(e) => e.to_string(),
    };
    log_warning(&format!("could not read the relay status for {profile}: {unknown}"));
    None
}

/// Supervise the relay that runs for `profile`: refuse a hive below the
/// version floor, as Start does, and enforce the checks of the first
/// observation. A relay that fails one is stopped.
fn adopt_profile(
    hive: &dyn Hive,
    capabilities: &Capabilities,
    profile: &str,
    reserve_percent: u8,
    tool: &str,
) -> Result<(Relay, Observation), Reason> {
    // hivectl's listing does not say which role a running relay asked for,
    // so an adopted relay carries none.
    let mut relay = Relay::new(capabilities, profile, reserve_percent, None, tool);
    let version = hive.hive_version(profile);
    match &version {
        Ok(version) => {
            if let Err(reason) = policy::check_hive_version(version.as_deref()) {
                return Err(relay.stop_reason(hive, reason, None));
            }
        }
        Err(e) => log_warning(&format!(
            "could not read the version of the hive of {profile}, asked again at the next check: {e}"
        )),
    }
    let observation = relay.first_observation(hive, true)?;
    relay.version_unchecked = version.is_err();
    relay.found = true;
    Ok((relay, observation))
}

/// A relay adopted at startup: the relay taken back into Forager's
/// supervision, its first observation, and the hive its profile belongs
/// to.
pub struct AdoptedRelay {
    pub relay: Relay,
    pub observation: Observation,
    pub hive: HiveRef,
}

/// Adopt a relay hivectl already runs for one of the contributor's
/// profiles: one that outlived the Forager service that started it — its
/// detached supervisor kept it taking tasks from the hive while nothing
/// enforced the quota reserve or the pause hold deadlines. Each joined
/// profile is asked for its relay's status; the first one running is
/// adopted, with the relay of `preferred` — the hive the window shows,
/// which the startup restore picked — chosen over hivectl's list order,
/// and the active profile over the rest, so a relay running for the chosen
/// hive is adopted rather than stopped as a further profile's. Forager
/// supervises a single relay, so any further relay found running for
/// another profile is stopped rather than left taking tasks unsupervised
/// (the caller stops an adopted one for a hive other than the one the
/// contributor chose). `Ok(None)` when no profile has a running relay.
///
/// Reading hivectl here is best effort: when its capabilities or its hive
/// list cannot be read there is no relay to find, and the window's own
/// setup checks say why hivectl is unavailable — so a startup on a host
/// without hivectl stays quiet rather than asking for attention. Only a
/// relay that was found but could not be supervised (it was stopped) is an
/// error the contributor sees. `tool` is the AI tool Forager lends, as for
/// [`Relay::adopt`].
pub fn adopt_running(
    hive: &dyn Hive,
    reserve_percent: u8,
    preferred: Option<&str>,
    tool: &str,
) -> Result<Option<AdoptedRelay>, Reason> {
    let capabilities = match hive.capabilities() {
        Ok(capabilities) => capabilities,
        Err(e) => {
            log_warning(&format!("could not read hivectl's capabilities: {e}"));
            return Ok(None);
        }
    };
    if !capabilities.hivectl_relay_control {
        return Ok(None);
    }
    let profiles = match hive.joined_hives() {
        Ok(profiles) => profiles,
        Err(e) => {
            log_warning(&format!("could not read hivectl's hive list: {e}"));
            return Ok(None);
        }
    };
    let mut running: Vec<_> = profiles
        .into_iter()
        .filter(|joined| relay_runs_for(&capabilities, hive, &joined.name))
        .collect();
    // The sort is stable, so hivectl's list order still decides within the
    // rest, as the restore's own fallback to the first listed profile
    // does.
    running.sort_by_key(|joined| {
        (
            !preferred.is_some_and(|name| joined.name.eq_ignore_ascii_case(name)),
            !joined.active,
        )
    });
    let Some(profile) = running.first() else {
        return Ok(None);
    };
    for other in running.iter().skip(1) {
        log_warning(&format!(
            "stopping the relay running for {}: only one relay is supervised",
            other.name
        ));
        if let Err(e) = hive.relay_stop(&other.name) {
            log_warning(&format!("could not stop the relay for {}: {e}", other.name));
        }
    }
    let (relay, observation) =
        adopt_profile(hive, &capabilities, &profile.name, reserve_percent, tool)?;
    let hive_ref = HiveRef {
        hub_url: profile.hub.clone(),
        hive_name: profile.name.clone(),
        description: None,
        open_work_count: 0,
    };
    Ok(Some(AdoptedRelay {
        relay,
        observation,
        hive: hive_ref,
    }))
}

/// Supervise the named relays `relays`, each with its AI tool, that a service
/// lost since then had started: the ones that still run, with the checks of
/// [`adopt_running`]. One that fails them is stopped. Nothing is started. The
/// second list has the ones that may run without supervision: hivectl gave no
/// answer about them, or did not stop them.
pub fn adopt_named(
    hive: &dyn Hive,
    reserve_percent: u8,
    relays: std::collections::BTreeMap<String, String>,
) -> (Vec<(Relay, Observation)>, std::collections::BTreeMap<String, String>) {
    if relays.is_empty() {
        return Default::default();
    }
    let capabilities = match hive.capabilities() {
        Ok(capabilities) => capabilities,
        Err(e) => {
            log_warning(&format!("could not read hivectl's capabilities: {e}"));
            return (Vec::new(), relays);
        }
    };
    if !capabilities.hivectl_relay_control {
        return Default::default();
    }
    let mut found = Vec::new();
    let mut unanswered = std::collections::BTreeMap::new();
    for (name, tool) in relays {
        let mut still_runs = runs(hive, &name);
        if still_runs == Some(true) {
            match adopt_profile(hive, &capabilities, &name, reserve_percent, &tool) {
                Ok(supervised) => {
                    found.push(supervised);
                    continue;
                }
                Err(reason) => {
                    log_warning(&format!("did not adopt the relay {name}: {}", reason.code()));
                    still_runs = runs(hive, &name);
                }
            }
        }
        if still_runs != Some(false) {
            unanswered.insert(name, tool);
        }
    }
    (found, unanswered)
}

/// Stop the relays called `names`, which the contributor quit and which did
/// not stop then. Returns the ones that still run.
pub fn stop_left_running(hive: &dyn Hive, names: Vec<String>) -> Vec<String> {
    let still_runs = |name: &String| {
        if runs(hive, name) == Some(false) {
            return false;
        }
        let Err(e) = hive.relay_stop(name) else {
            return false;
        };
        log_warning(&format!("could not stop the relay {name} that was quit: {e}"));
        true
    };
    names.into_iter().filter(still_runs).collect()
}

/// `reason` for agy, which is signed in to inside the relay's container.
/// `cause` is hive's word for why there is no usage reading. A cause that is
/// not known here leaves open whether the sign-in is missing.
fn for_agy(reason: Reason, cause: Option<&str>) -> Reason {
    match (reason, cause) {
        (Reason::LoginExpired { which: LoginType::Claude, .. }, _)
        | (Reason::QuotaUnmeasurable { .. }, Some("no_credentials")) => Reason::agy_not_signed_in(),
        (Reason::QuotaUnmeasurable { .. }, Some("awaiting_first_reading")) => {
            Reason::first_reading_awaited()
        }
        (Reason::QuotaUnmeasurable { .. }, Some("no_window_for_model")) => {
            Reason::model_usage_unreadable()
        }
        (Reason::QuotaUnmeasurable { .. }, _) => Reason::agy_sign_in_needed(),
        (other, _) => other,
    }
}

/// Turn a relay status, judged by `verdict`, into Forager's mode, reason and
/// views.
pub fn observe(status: &RelayStatus, verdict: QuotaVerdict, now: u64) -> Observation {
    let reported = status_reason(status);
    let relay_status = match status.status.as_str() {
        "starting" => state::RelayStatus::Starting,
        "ready" | "idle" | "held" | "connected" => state::RelayStatus::Ready,
        "working" => state::RelayStatus::Working,
        "paused" => state::RelayStatus::Paused,
        "draining" => state::RelayStatus::Draining,
        "stopped" => state::RelayStatus::Stopped,
        "error" => state::RelayStatus::Error(
            status
                .idle_reason
                .clone()
                .unwrap_or_else(|| "error".to_string()),
        ),
        other => state::RelayStatus::Error(other.to_string()),
    };
    let task = status.current_task.as_ref().map(|task| TaskView {
        repository: task.repository.clone(),
        issue_or_pr: task.issue_or_pr.clone(),
        elapsed_seconds: rfc3339_unix(&task.started_at)
            .map_or(0, |started| now.saturating_sub(started)),
        progress: None,
    });
    let beside = status.beside.iter().map(|(kind, work)| BesideView {
        kind: *kind,
        repository: work.repository.clone(),
        issue_or_pr: work.issue_or_pr.clone(),
        elapsed_seconds: rfc3339_unix(&work.started_at)
            .map_or(0, |started| now.saturating_sub(started)),
    });
    let beside: Vec<_> = beside.collect();

    // The quota decides before anything the relay says about being idle:
    // it is why no task starts. A paused relay or an expired login still
    // wins, since the contributor has to act on those.
    let reason = match (&reported, verdict.reason()) {
        (
            Some(
                r @ (Reason::Paused { .. }
                | Reason::LoginExpired { .. }
                | Reason::ModelNotAccepted { .. }),
            ),
            _,
        ) => Some(r.clone()),
        (_, Some(quota)) => Some(quota),
        (reported, None) => reported.clone(),
    };
    // The hive is not why a relay waits that has taken all its tasks.
    let reason = match (reason, status.tasks) {
        (None | Some(Reason::NoWork { .. }), Some(tasks)) if tasks.done => {
            status.current_task.is_none().then(|| Reason::tasks_taken(tasks.limit, false))
        }
        // One that repairs meanwhile does not wait for work.
        (Some(Reason::NoWork { .. }), _) if !beside.is_empty() => None,
        (reason, _) => reason,
    };

    let mode = if task.is_some()
        && matches!(
            relay_status,
            state::RelayStatus::Working | state::RelayStatus::Draining
        ) {
        Mode::Working
    } else {
        match &relay_status {
            state::RelayStatus::Paused => Mode::Paused,
            state::RelayStatus::Error(_) => Mode::NeedsAttention,
            _ => match &reason {
                Some(
                    Reason::QuotaUnmeasurable { .. }
                    | Reason::LoginExpired { .. }
                    | Reason::ModelNotAccepted { .. }
                    | Reason::HiveTooOld { .. }
                    | Reason::RuntimeMissing { .. },
                ) => Mode::NeedsAttention,
                _ if !beside.is_empty() => Mode::Working,
                _ => Mode::Idle,
            },
        }
    };

    let quota = match verdict {
        QuotaVerdict::Above {
            left_percent,
            reserve_percent,
        }
        | QuotaVerdict::AtReserve {
            left_percent,
            reserve_percent,
        } => Some(QuotaView {
            tool: status
                .quota
                .as_ref()
                .and_then(|q| q.tool.clone())
                .unwrap_or_else(|| crate::join::DEFAULT_TOOL.to_string()),
            percent_remaining: left_percent,
            reserve_percent,
            window_reset_seconds: status.quota.as_ref().and_then(|q| q.reset_seconds),
        }),
        QuotaVerdict::Unreadable | QuotaVerdict::NotReadable => None,
    };

    // The hive's deadline for taking a paused task back, as a point on the
    // clock Forager can compare against, when the relay reports one.
    let hold_deadline = status
        .current_task
        .as_ref()
        .and_then(|task| task.hold_deadline.as_deref())
        .and_then(rfc3339_unix)
        .map(|deadline| Instant::now() + Duration::from_secs(deadline.saturating_sub(now)));

    Observation {
        mode,
        reason,
        relay: RelayView {
            hive_name: status.hive.clone(),
            status: relay_status,
            isolation: policy::isolation(status).unwrap_or_default(),
            version: status.version.clone().unwrap_or_default(),
            // The status does not say which role the relay asked for, or the
            // model and effort it was started with; the relay that knows
            // fills them in (`Relay::observe`).
            role: None,
            model: None,
            tasks: status.tasks,
            beside,
        },
        task,
        quota,
        hold_deadline,
    }
}

/// The reason the relay itself gives for not working, from its idle reason
/// or the readiness of its hive subscriptions. The words are the ones
/// `hivectl relay status` prints as `reason`, next to the earlier spellings
/// of docs/hive-changes/hivectl-relay-control.md.
pub fn status_reason(status: &RelayStatus) -> Option<Reason> {
    let readiness_says = |value: &str| status.readiness.values().any(|v| v == value);
    let from_idle = status.idle_reason.as_deref().and_then(|idle| match idle {
        "no_work"
        | "no_matching_work"
        | "queue_empty"
        | "all-subscriptions-disabled"
        | "no-repositories-selected"
        | "all_subscriptions_disabled"
        | "no_repositories_selected" => Some(Reason::no_work()),
        "quota_guard"
        | "provider_quota"
        | "quota_reserve"
        | "quota-held"
        | "quota_held" => Some(Reason::quota_reserve_reached()),
        "budget_hold" => Some(Reason::spending_cap_reached()),
        "quota_unmeasurable" | "unprovisioned" => Some(Reason::quota_unmeasurable()),
        "login_expired" => Some(Reason::login_expired(expired_login(status))),
        "model_not_accepted" => Some(Reason::model_not_accepted()),
        "user_paused" | "paused" | "pause_requested" => Some(Reason::paused()),
        "handed_back" => Some(Reason::handed_back()),
        // The AI tool inside the container is not ready, so the relay asks
        // for no work until the contributor sorts it out.
        "cli_not_ready" => Some(Reason::setup_incomplete()),
        _ => None,
    });
    from_idle.or_else(|| readiness_says("quota-held").then(Reason::quota_reserve_reached))
}

/// Which login a relay's login hold is for: GitHub when the status's
/// `login` or its readiness says so, otherwise the AI tool's.
fn expired_login(status: &RelayStatus) -> LoginType {
    let github_expired = status.login.as_deref() == Some("github")
        || ["github", "github_login"]
            .iter()
            .any(|key| status.readiness.get(*key).is_some_and(|v| v == "expired"));
    if github_expired {
        LoginType::Github
    } else {
        LoginType::Claude
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hive::fake::FakeHiveClient;
    use crate::join::{AGY_TOOL, DEFAULT_TOOL};

    fn started(hive: &FakeHiveClient) -> Relay {
        let caps = hive.capabilities().unwrap();
        Relay::start(hive, &caps, "test-hive", 20).unwrap().0
    }

    fn with_quota_left(hive: &FakeHiveClient, left_percent: u8) {
        let mut status = hive.get_relay_status();
        status.quota = Some(crate::hive::RelayQuota {
            source: "automatic".into(),
            left_percent: Some(left_percent),
            reserve_percent: Some(20),
            ..Default::default()
        });
        hive.set_relay_status(status);
    }

    #[test]
    fn a_contributors_hold_is_not_released_by_the_poll_but_by_the_contributor() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);

        relay.hold(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "draining");

        // A quota reset does not resume a relay the contributor drained.
        with_quota_left(&hive, 90);
        relay.poll(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "draining");

        // Turning "no new tasks" off does.
        relay.release(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "working");
    }

    #[test]
    fn a_quota_hold_outlives_a_contributors_round_trip() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);

        // Forager holds the relay for the quota, then the contributor adds
        // their own "no new tasks" on top (draining is idempotent).
        with_quota_left(&hive, 10);
        relay.poll(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "draining");
        relay.hold(&hive).unwrap();

        // Turning "no new tasks" off does not resume: the quota still
        // allows no task.
        relay.release(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "draining");

        // After the reset, the poll releases Forager's own hold.
        with_quota_left(&hive, 90);
        relay.poll(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "working");
    }

    #[test]
    fn release_without_a_hold_touches_nothing() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        assert_eq!(hive.get_relay_status().status, "ready");

        relay.release(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "ready");
    }

    #[test]
    fn a_contributors_pause_is_kept_by_the_poll_but_undone_by_resume() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        assert!(relay.can_pause());

        // A task in flight, which the pause freezes.
        let mut working = hive.get_relay_status();
        working.status = "working".into();
        working.current_task = Some(crate::hive::RelayTask {
            repository: "owner/repo".into(),
            issue_or_pr: "#7".into(),
            started_at: "2026-12-16T10:00:00Z".into(),
            hold_deadline: None,
        });
        hive.set_relay_status(working);

        let seen = relay.pause(&hive).unwrap().unwrap();
        assert_eq!(hive.get_relay_status().status, "paused");
        assert_eq!(seen.mode, Mode::Paused);
        assert_eq!(
            seen.task.as_ref().map(|t| t.issue_or_pr.clone()),
            Some("#7".into())
        );
        assert!(
            seen.hold_deadline.is_some(),
            "the hive's hold deadline is read"
        );

        // The poll neither drains nor resumes a relay the contributor
        // paused, not even when the quota runs out or resets.
        with_quota_left(&hive, 10);
        relay.poll(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "paused");
        with_quota_left(&hive, 90);
        relay.poll(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "paused");

        // A drain on top ("no new tasks") is released without resuming:
        // the pause survives until Resume.
        relay.hold(&hive).unwrap();
        relay.release(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "paused");

        // Resume continues the same task.
        relay.resume(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "working");
        assert!(hive.get_relay_status().current_task.is_some());

        // Without a pause to undo, resume touches nothing.
        relay.resume(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "working");
    }

    #[test]
    fn resuming_a_paused_relay_restores_its_quota_hold() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        with_quota_left(&hive, 10);
        relay.poll(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "draining");

        relay.pause(&hive).unwrap();
        relay.resume(&hive).unwrap();
        assert!(!hive.is_relay_paused());
        assert_eq!(hive.get_relay_status().status, "draining");

        with_quota_left(&hive, 90);
        relay.poll(&hive).unwrap();
        assert_eq!(hive.get_relay_status().status, "working");
    }

    #[test]
    fn a_quota_hold_that_cannot_be_restored_is_retried_by_the_poll() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        with_quota_left(&hive, 10);
        relay.poll(&hive).unwrap();
        relay.pause(&hive).unwrap();
        hive.set_fail("relay_drain", HiveError::Other("hivectl refused".into()));

        relay.resume(&hive).unwrap();
        assert!(!hive.is_relay_paused());
        assert!(matches!(
            relay.poll(&hive).unwrap(),
            Poll::Stopped {
                relay_stopped: true,
                ..
            }
        ));
    }

    #[test]
    fn a_relay_started_without_relay_pause_cannot_pause() {
        let hive = FakeHiveClient::new();
        let mut caps = hive.capabilities().unwrap();
        caps.hivectl_relay_pause = false;
        hive.set_capabilities(caps);
        let caps = hive.capabilities().unwrap();
        let relay = Relay::start(&hive, &caps, "test-hive", 20).unwrap().0;
        assert!(!relay.can_pause());
    }

    /// The role reaches hivectl with the relay's own name, and shows on
    /// what the window is given for that relay, poll after poll.
    #[test]
    fn a_relay_started_with_a_role_asks_for_it_and_shows_it() {
        let hive = FakeHiveClient::new();
        let caps = hive.capabilities().unwrap();
        let (mut relay, seen) =
            Relay::start_as(&hive, &caps, "test-hive", 20, Some("reviewer")).unwrap();
        assert_eq!(
            hive.relay_starts(),
            [("test-hive".to_string(), Some("reviewer".to_string()))]
        );
        assert_eq!(relay.role(), Some("reviewer"));
        assert_eq!(seen.relay.role.as_deref(), Some("reviewer"));
        match relay.poll(&hive).unwrap() {
            Poll::Running(seen) => assert_eq!(seen.relay.role.as_deref(), Some("reviewer")),
            other => panic!("expected a running relay, got {other:?}"),
        }
    }

    /// The default: no role is asked for and none is shown.
    #[test]
    fn a_relay_started_without_a_role_asks_for_none() {
        let hive = FakeHiveClient::new();
        let caps = hive.capabilities().unwrap();
        let (relay, seen) = Relay::start(&hive, &caps, "test-hive", 20).unwrap();
        assert_eq!(hive.relay_starts(), [("test-hive".to_string(), None)]);
        assert_eq!(relay.role(), None);
        assert_eq!(seen.relay.role, None);
    }

    /// Two relays under one login are two names to hivectl, which keeps a
    /// separate instance directory, lock and session for each name. Each
    /// start carries only its own relay's role.
    #[test]
    fn two_relays_with_different_roles_keep_their_own_name_and_role() {
        let hive = FakeHiveClient::new();
        let caps = hive.capabilities().unwrap();
        let (scanner, _) = Relay::start_as(&hive, &caps, "bees", 20, Some("scanner")).unwrap();
        let (reviewer, _) =
            Relay::start_as(&hive, &caps, "bees-review", 20, Some("reviewer")).unwrap();
        assert_ne!(scanner.profile(), reviewer.profile());
        assert_eq!((scanner.profile(), scanner.role()), ("bees", Some("scanner")));
        assert_eq!(
            (reviewer.profile(), reviewer.role()),
            ("bees-review", Some("reviewer"))
        );
        assert_eq!(
            hive.relay_starts(),
            [
                ("bees".to_string(), Some("scanner".to_string())),
                ("bees-review".to_string(), Some("reviewer".to_string())),
            ]
        );
    }

    fn refused_start(role: Option<&str>, hive_says: &str) -> Reason {
        let hive = FakeHiveClient::new();
        let caps = hive.capabilities().unwrap();
        hive.set_fail(
            "relay_start",
            HiveError::HivectlFailed {
                command: "hivectl relay start test-hive".into(),
                code: 1,
                stderr: format!(
                    "Error: start relay test-hive: the relay supervisor exited\nAuthentication with wss://hub.example/contribute failed: {hive_says}\nerror: Recipe `contribute-hive-instance` failed on line 12 with exit code 1\n"
                ),
            },
        );
        Relay::start_as(&hive, &caps, "test-hive", 20, role).unwrap_err()
    }

    /// A hive that refuses the role says so in plain words, with what to
    /// ask the hive's owner for, instead of the launcher's last line.
    #[test]
    fn a_refused_role_says_why_and_what_to_ask_the_owner_for() {
        let reason = refused_start(
            Some("reviewer"),
            r#"agent role "reviewer" is not enabled for contributor delegation"#,
        );
        assert_eq!(reason.code(), "ROLE_REFUSED");
        assert_eq!(reason.text(), "The hive refused this relay's agent role");
        let action = reason.action().unwrap();
        assert!(action.contains(r#"does not let your relay take the role "reviewer""#), "{action}");
        assert!(action.contains("Ask the hive's owner to allow"), "{action}");
        // The hive answers a reviewer whose trust level is too low, or whose
        // runner limit is used up, with this same sentence.
        assert!(action.contains("your trust level and your limit on relays"), "{action}");
        assert!(!action.contains("Recipe"), "{action}");

        let action = refused_start(
            Some("reviewer"),
            r#"contributor "octocat" has no grant to run agent role "reviewer" in a Clanker; add one to hub.clanker_agent_grants"#,
        );
        assert!(
            action.action().unwrap().contains(r#"Ask the hive's owner to grant "reviewer" to your login"#),
            "{action:?}"
        );

        let action = refused_start(
            Some("reviewer"),
            r#"contributor "octocat" is already running 2 Clanker runner(s) of agent role "reviewer", at or over the max_runners limit of 2 on its hub.clanker_agent_grants entry; stop a runner or ask an operator to raise the limit"#,
        );
        assert!(
            action.action().unwrap().contains("Stop one of them, or ask the owner to raise the limit"),
            "{action:?}"
        );

        let action = refused_start(Some("scanner"), r#"trust tier "newcomer" cannot claim agent role "scanner""#);
        assert!(action.action().unwrap().contains("trust level on this hive is too low"), "{action:?}");

        let action = refused_start(Some("reviwer"), r#"unknown agent role "reviwer""#);
        assert!(action.action().unwrap().contains("Check the spelling"), "{action:?}");
    }

    /// The hive's owner can assign the login a role of their own, which
    /// replaces the one the relay asked for. A refusal then names the
    /// owner's role, and the reason says to ask for "relay decides" rather
    /// than for a grant.
    #[test]
    fn a_refusal_of_a_role_the_owner_assigned_says_to_ask_for_relay_decides() {
        for (asked, chosen) in [
            (Some("reviewer"), r#"You chose the role "reviewer""#),
            (None, "You chose no role"),
        ] {
            let reason = refused_start(
                asked,
                r#"agent role "quality" is not enabled for contributor delegation"#,
            );
            assert_eq!(reason, Reason::assigned_role_refused("quality", asked));
            let action = reason.action().unwrap();
            assert!(action.starts_with(chosen), "{action}");
            assert!(action.contains(r#"the hive used "quality" instead"#), "{action}");
            assert!(action.contains(r#"set "Acting as" for you to "relay decides""#), "{action}");
        }
    }

    /// Any other failed start keeps saying what hivectl said.
    #[test]
    fn a_start_that_fails_for_another_cause_is_not_a_refused_role() {
        let reason = refused_start(Some("reviewer"), "Access has been revoked");
        assert_eq!(reason.code(), "RELAY_START_FAILED");
    }

    #[test]
    fn stop_says_whether_the_relay_stopped() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        assert!(relay.stop(&hive));
        assert_eq!(hive.get_relay_status().status, "stopped");

        hive.set_fail("relay_stop", crate::hive::HiveError::Other("boom".into()));
        assert!(!relay.stop(&hive));
    }

    /// hivectl ends the relay's container and starts a new one, as an update
    /// it makes by itself does, while the supervisor keeps running: a check
    /// in between must not end the lending.
    #[test]
    fn a_relay_that_hivectl_brings_back_is_left_to_come_up() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        let mut restarting = hive.get_relay_status();
        restarting.status = "stopped".into();
        restarting.idle_reason = Some(STILL_STARTING.into());
        hive.set_relay_status(restarting);

        let seen = match relay.poll(&hive).unwrap() {
            Poll::Running(seen) => seen,
            Poll::Stopped { .. } => panic!("a relay that comes back was stopped"),
        };
        assert_eq!(seen.relay.status, state::RelayStatus::Starting);
        assert_eq!(seen.task, None);

        // It came back: the next check reads what it does again.
        let mut back = hive.get_relay_status();
        back.status = "working".into();
        back.idle_reason = None;
        hive.set_relay_status(back);
        let seen = match relay.poll(&hive).unwrap() {
            Poll::Running(seen) => seen,
            Poll::Stopped { .. } => panic!("a relay that came back was stopped"),
        };
        assert_eq!(seen.relay.status, state::RelayStatus::Working);
    }

    /// A start that was given up but could not be stopped is stopped at the
    /// next check, also while its supervisor still brings it up.
    #[test]
    fn a_given_up_start_that_would_not_stop_is_stopped_at_the_check() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        hive.set_fail("relay_stop", crate::hive::HiveError::Other("refused".into()));
        assert!(!relay.stop(&hive));
        let mut restarting = hive.get_relay_status();
        restarting.status = "stopped".into();
        restarting.idle_reason = Some(STILL_STARTING.into());
        hive.set_relay_status(restarting);

        assert!(matches!(relay.poll(&hive), Ok(Poll::Stopped { .. })));
    }

    /// A relay whose supervisor does not bring it back is stopped once the
    /// wait for it is over, and the page says that it stopped.
    #[test]
    fn a_relay_that_does_not_come_back_is_stopped_after_the_wait() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        let mut restarting = hive.get_relay_status();
        restarting.status = "stopped".into();
        restarting.idle_reason = Some(STILL_STARTING.into());
        hive.set_relay_status(restarting);
        assert!(matches!(relay.poll(&hive).unwrap(), Poll::Running(..)));

        hive.wait(RESTART_LIMIT);
        let reason = match relay.poll(&hive).unwrap() {
            Poll::Stopped { reason, relay_stopped: true } => reason,
            other => panic!("the relay was not stopped: {other:?}"),
        };
        assert_eq!(reason, Reason::relay_stopped());
    }

    /// One answer that says nothing about the relay — hivectl could not read
    /// what it does — stops nothing, also when the relay cannot be held: with
    /// the real hivectl that request fails for the same reason the status
    /// could not be read.
    #[test]
    fn an_unreadable_answer_does_not_stop_the_relay_when_the_hold_fails_too() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        let mut unknown = hive.get_relay_status();
        unknown.status = "error".into();
        unknown.idle_reason = Some("status_unavailable".into());
        unknown.current_task = None;
        unknown.quota = None;
        hive.set_relay_status(unknown);
        hive.set_fail("relay_drain", crate::hive::HiveError::Other("no answer".into()));

        let seen = match relay.poll(&hive).unwrap() {
            Poll::Running(seen) => seen,
            Poll::Stopped { .. } => panic!("a relay that could not be read was stopped"),
        };
        assert!(seen.knows_nothing());
        assert_eq!(hive.get_relay_status().status, "error");
    }

    /// A status that says nothing for long enough stops the relay: with
    /// nothing to read, its quota reserve cannot be held, so it must not run
    /// unwatched for ever.
    #[test]
    fn a_status_that_stays_unreadable_stops_the_relay_after_the_wait() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        let mut unknown = hive.get_relay_status();
        unknown.status = "error".into();
        unknown.idle_reason = Some("status_unreadable".into());
        unknown.current_task = None;
        unknown.quota = None;
        hive.set_relay_status(unknown);
        hive.set_fail("relay_drain", crate::hive::HiveError::Other("no answer".into()));
        assert!(matches!(relay.poll(&hive).unwrap(), Poll::Running(..)));

        hive.wait(UNREADABLE_LIMIT);
        let reason = match relay.poll(&hive).unwrap() {
            Poll::Stopped { reason, relay_stopped: true } => reason,
            other => panic!("the relay was not stopped: {other:?}"),
        };
        assert_eq!(reason, Reason::status_unreadable_for_too_long());
    }

    #[test]
    fn a_pause_is_handed_back_a_margin_before_the_hives_hold_deadline() {
        let paused_at = Instant::now();
        let deadline = paused_at + Duration::from_secs(60 * 60);
        let at = |minutes: u64| paused_at + Duration::from_secs(minutes * 60);
        assert!(!hand_back_due(paused_at, Some(deadline), at(54)));
        assert!(hand_back_due(paused_at, Some(deadline), at(55)));
        assert!(hand_back_due(paused_at, Some(deadline), at(61)));
    }

    #[test]
    fn without_a_hold_deadline_a_pause_is_handed_back_after_25_minutes() {
        let paused_at = Instant::now();
        let at = |minutes: u64| paused_at + Duration::from_secs(minutes * 60);
        assert!(!hand_back_due(paused_at, None, at(24)));
        assert!(hand_back_due(paused_at, None, at(25)));
    }

    #[test]
    fn handing_back_releases_the_task_and_stops_the_relay() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        relay.pause(&hive).unwrap();
        assert!(relay.is_paused());

        let outcome = relay.hand_back(&hive);
        assert_eq!(
            outcome,
            HandBack {
                handed_back: true,
                stopped: true
            }
        );
        assert!(!relay.is_paused());
        let status = hive.get_relay_status();
        assert_eq!(status.status, "stopped");
        assert!(status.current_task.is_none());
    }

    #[test]
    fn a_hand_back_that_fails_entirely_keeps_the_pause_for_a_retry() {
        let hive = FakeHiveClient::new();
        let mut relay = started(&hive);
        relay.pause(&hive).unwrap();
        hive.set_fail("relay_hand_back", crate::hive::HiveError::Other("boom".into()));
        hive.set_fail("relay_stop", crate::hive::HiveError::Other("boom".into()));

        let outcome = relay.hand_back(&hive);
        assert!(!outcome.handed_back && !outcome.stopped);
        assert!(relay.is_paused());
    }

    #[test]
    fn a_relay_that_handed_its_task_back_says_so() {
        let hive = FakeHiveClient::new();
        let mut status = hive.get_relay_status();
        status.idle_reason = Some("handed_back".into());
        assert_eq!(status_reason(&status), Some(Reason::handed_back()));
    }

    #[test]
    fn a_relay_that_already_runs_is_adopted_not_doubled() {
        let hive = FakeHiveClient::new();
        hive.join("https://hub.example.com", "test-hive").unwrap();
        // A relay runs for the profile already, the way one that outlived
        // the service does.
        hive.start_relay_externally("test-hive");
        let caps = hive.capabilities().unwrap();

        let (mut relay, observation) = Relay::adopt(&hive, &caps, "test-hive", 20, DEFAULT_TOOL)
            .unwrap()
            .expect("the running relay is adopted");
        assert_eq!(relay.profile(), "test-hive");
        assert_eq!(observation.relay.status, state::RelayStatus::Ready);
        // No second relay was started beside the running one.
        assert_eq!(hive.relay_start_calls(), 0);

        // The adopted relay is supervised: a poll reads its status.
        relay.poll(&hive).unwrap();
        assert!(hive.relay_status_names().contains(&"test-hive".to_string()));
    }

    #[test]
    fn nothing_is_adopted_without_a_relay_to_adopt() {
        let hive = FakeHiveClient::new();
        hive.join("https://hub.example.com", "test-hive").unwrap();
        let caps = hive.capabilities().unwrap();

        // No relay runs for the profile.
        assert!(matches!(
            Relay::adopt(&hive, &caps, "test-hive", 20, DEFAULT_TOOL),
            Ok(None)
        ));
        // No relay runs for a profile that is not even joined.
        hive.start_relay_externally("other-hive");
        assert!(matches!(
            Relay::adopt(&hive, &caps, "test-hive", 20, DEFAULT_TOOL),
            Ok(None)
        ));
    }

    #[test]
    fn a_relay_is_adopted_only_when_hivectl_can_control_relays() {
        let hive = FakeHiveClient::new();
        hive.join("https://hub.example.com", "test-hive").unwrap();
        hive.start_relay_externally("test-hive");
        let mut caps = hive.capabilities().unwrap();
        caps.hivectl_relay_control = false;
        // Without the relay control verbs the relay can be neither
        // supervised nor stopped, so nothing is adopted and an older
        // installation keeps its behavior.
        assert!(matches!(
            Relay::adopt(&hive, &caps, "test-hive", 20, DEFAULT_TOOL),
            Ok(None)
        ));
    }

    #[test]
    fn a_relay_that_cannot_be_supervised_is_not_adopted_but_stopped() {
        let hive = FakeHiveClient::new();
        hive.join("https://hub.example.com", "test-hive").unwrap();
        hive.start_relay_externally("test-hive");
        // The relay left its container: supervising it cannot be guaranteed.
        let mut status = hive.get_relay_status();
        status.isolation = None;
        hive.set_relay_status(status);
        let caps = hive.capabilities().unwrap();

        let reason = Relay::adopt(&hive, &caps, "test-hive", 20, DEFAULT_TOOL).unwrap_err();
        assert_eq!(reason, Reason::runtime_missing());
        assert_eq!(hive.get_relay_status().status, "stopped");
    }

    #[test]
    fn adopt_running_takes_the_first_profile_with_a_relay() {
        let hive = FakeHiveClient::new();
        // Nothing is joined: nothing to adopt.
        assert!(matches!(adopt_running(&hive, 20, None, DEFAULT_TOOL), Ok(None)));

        hive.join("https://hub.example.com", "test-hive").unwrap();
        hive.start_relay_externally("test-hive");
        let AdoptedRelay {
            relay,
            observation,
            hive: hive_ref,
        } = adopt_running(&hive, 20, None, DEFAULT_TOOL)
            .unwrap()
            .expect("the running relay is adopted");
        assert_eq!(relay.profile(), "test-hive");
        assert_eq!(hive_ref.hive_name, "test-hive");
        assert_eq!(observation.relay.status, state::RelayStatus::Ready);
        assert_eq!(hive.relay_start_calls(), 0);
    }

    #[test]
    fn adopt_running_stays_quiet_when_hivectl_cannot_be_read() {
        let hive = FakeHiveClient::new();
        hive.join("https://hub.example.com", "test-hive").unwrap();
        hive.start_relay_externally("test-hive");
        // A startup on a host whose hivectl cannot answer — it is missing,
        // or wedged — stays quiet: there is no relay to find, and the
        // window's own setup checks say why hivectl is unavailable.
        hive.set_fail(
            "capabilities",
            HiveError::HivectlNotFound("no hivectl".into()),
        );
        assert!(matches!(adopt_running(&hive, 20, None, DEFAULT_TOOL), Ok(None)));
        hive.clear_fail("capabilities");
        hive.set_fail(
            "joined_hives",
            HiveError::HivectlFailed {
                command: "hivectl hives list -o json".into(),
                code: 1,
                stderr: "wedged".into(),
            },
        );
        assert!(matches!(adopt_running(&hive, 20, None, DEFAULT_TOOL), Ok(None)));
    }

    #[test]
    fn a_relay_whose_hive_version_cannot_be_read_is_adopted_and_checked_later() {
        let hive = FakeHiveClient::new();
        hive.join("https://hub.example.com", "test-hive").unwrap();
        hive.start_relay_externally("test-hive");
        hive.set_fail(
            "hive_version",
            HiveError::HivectlFailed {
                command: "hivectl version".into(),
                code: 1,
                stderr: "unreadable".into(),
            },
        );
        let caps = hive.capabilities().unwrap();
        let found = Relay::adopt(&hive, &caps, "test-hive", 20, DEFAULT_TOOL);
        let (mut relay, _) = found.unwrap().expect("the relay is adopted");
        assert!(matches!(relay.poll(&hive).unwrap(), Poll::Running(_)));
        hive.set_hive_version(Some("0.9.0"));
        hive.clear_fail("hive_version");
        assert!(matches!(relay.poll(&hive).unwrap(), Poll::Stopped { relay_stopped: true, .. }));
        assert_eq!(hive.get_relay_status().status, "stopped");
    }

    #[test]
    fn an_unreadable_status_adopts_nothing_instead_of_failing() {
        let hive = FakeHiveClient::new();
        hive.join("https://hub.example.com", "test-hive").unwrap();
        hive.start_relay_externally("test-hive");
        let caps = hive.capabilities().unwrap();
        hive.set_fail(
            "relay_status",
            HiveError::HivectlFailed {
                command: "hivectl relay status test-hive -o json".into(),
                code: 1,
                stderr: "wedged".into(),
            },
        );
        assert!(matches!(
            Relay::adopt(&hive, &caps, "test-hive", 20, DEFAULT_TOOL),
            Ok(None)
        ));
    }

    #[test]
    fn a_drain_the_quota_explains_is_adopted_as_foragers_own_hold() {
        let hive = FakeHiveClient::new();
        hive.join("https://hub.example.com", "test-hive").unwrap();
        hive.start_relay_externally("test-hive");
        // The relay reports draining with the quota at the reserve: the
        // service that was lost held it because the quota allowed no new
        // task, the way the poll's own quota hold does.
        let mut status = hive.get_relay_status();
        status.status = "draining".to_string();
        status.quota.as_mut().unwrap().left_percent = Some(10);
        hive.set_relay_status(status);
        let caps = hive.capabilities().unwrap();

        let (mut relay, _observation) = Relay::adopt(&hive, &caps, "test-hive", 20, DEFAULT_TOOL)
            .unwrap()
            .expect("the running relay is adopted");
        assert!(
            !relay.contributor_held(),
            "the drain is not shown as the contributor's choice"
        );
        assert!(relay.held_for_quota, "the drain is kept as Forager's hold");

        // The quota window resets: the poll releases the hold, as it does
        // for a relay it held itself, instead of waiting for the
        // contributor to release a choice they never made.
        let mut status = hive.get_relay_status();
        status.quota.as_mut().unwrap().left_percent = Some(90);
        hive.set_relay_status(status);
        relay.poll(&hive).unwrap();
        assert!(!relay.held_for_quota);
        assert_eq!(hive.get_relay_status().status, "working");
    }

    /// The sign-in that ended is the lent tool's, not Claude Code's.
    #[test]
    fn a_codex_relay_whose_sign_in_ended_says_how_to_sign_in() {
        let hive = FakeHiveClient::new();
        hive.join("https://hub.example.com", "test-hive").unwrap();
        hive.start_relay_externally("test-hive");
        let mut status = hive.get_relay_status();
        status.idle_reason = Some("login_expired".into());
        hive.set_relay_status(status);
        let caps = hive.capabilities().unwrap();
        let reason = |tool| {
            let (_relay, observation) = Relay::adopt(&hive, &caps, "test-hive", 20, tool)
                .unwrap()
                .expect("the running relay is adopted");
            assert_eq!(observation.mode, Mode::NeedsAttention);
            observation.reason
        };
        let codex = Reason::tool_sign_in_needed("codex login --device-auth");
        assert_eq!(reason("codex"), Some(codex));
        assert_eq!(reason(DEFAULT_TOOL), Some(Reason::login_expired(LoginType::Claude)));
    }

    /// The service may restart while an agy relay still waits for its Google
    /// sign-in. Both ways to adopt it keep it, drained: stopping it would
    /// take away the container the contributor signs in in.
    #[test]
    fn an_agy_relay_that_waits_for_its_sign_in_is_adopted_and_held() {
        for at_startup in [true, false] {
            // Drained by the service that was lost, or not yet.
            for reported in ["draining", "ready"] {
                let hive = FakeHiveClient::new();
                hive.join("https://hub.example.com", "test-hive").unwrap();
                hive.start_relay_externally("test-hive");
                let mut status = hive.get_relay_status();
                let reading = status.quota.take();
                status.status = reported.to_string();
                hive.set_relay_status(status);

                let (mut relay, observation) = if at_startup {
                    let found = adopt_running(&hive, 20, None, AGY_TOOL)
                        .unwrap()
                        .expect("the running relay is adopted");
                    (found.relay, found.observation)
                } else {
                    let caps = hive.capabilities().unwrap();
                    Relay::adopt(&hive, &caps, "test-hive", 20, AGY_TOOL)
                        .unwrap()
                        .expect("the running relay is adopted")
                };
                assert_eq!(observation.mode, Mode::NeedsAttention);
                assert_eq!(observation.reason, Some(Reason::agy_sign_in_needed()));
                assert!(relay.held_for_quota);
                assert!(!relay.contributor_held());
                assert_eq!(hive.get_relay_status().status, "draining");

                // Signed in: the poll lets it take a task.
                let mut status = hive.get_relay_status();
                status.quota = reading;
                hive.set_relay_status(status);
                relay.poll(&hive).unwrap();
                assert!(!relay.held_for_quota);
                assert_ne!(hive.get_relay_status().status, "draining");
            }
        }
    }

    #[test]
    fn a_claude_code_relay_without_a_quota_reading_is_stopped_not_adopted() {
        let hive = FakeHiveClient::new();
        hive.join("https://hub.example.com", "test-hive").unwrap();
        hive.start_relay_externally("test-hive");
        let mut status = hive.get_relay_status();
        status.quota = None;
        hive.set_relay_status(status);
        let caps = hive.capabilities().unwrap();

        let reason = Relay::adopt(&hive, &caps, "test-hive", 20, DEFAULT_TOOL).unwrap_err();
        assert_eq!(reason, Reason::quota_unmeasurable());
        assert_eq!(hive.get_relay_status().status, "stopped");
    }

    #[test]
    fn a_drain_with_quota_to_spare_is_adopted_as_the_contributors_choice() {
        let hive = FakeHiveClient::new();
        hive.join("https://hub.example.com", "test-hive").unwrap();
        hive.start_relay_externally("test-hive");
        // The relay reports draining while the quota allows a new task:
        // only the contributor's choice explains it.
        let mut status = hive.get_relay_status();
        status.status = "draining".to_string();
        hive.set_relay_status(status);
        let caps = hive.capabilities().unwrap();

        let (relay, _observation) = Relay::adopt(&hive, &caps, "test-hive", 20, DEFAULT_TOOL)
            .unwrap()
            .expect("the running relay is adopted");
        assert!(relay.contributor_held());
        assert!(!relay.held_for_quota);
    }

    #[test]
    fn adopt_running_prefers_the_chosen_hives_relay_over_list_order() {
        let hive = FakeHiveClient::new();
        hive.add_joined_externally("alpha", "https://hub.example.com");
        hive.add_joined_externally("beta", "https://hub.example.com");
        // A relay runs for both profiles; each reports its own status, so
        // stopping one leaves the other's readable.
        let mut status = hive.get_relay_status();
        status.hive = "alpha".to_string();
        hive.set_named_relay_status("alpha", status.clone());
        status.hive = "beta".to_string();
        hive.set_named_relay_status("beta", status);
        hive.start_relay_externally("alpha");
        hive.start_relay_externally("beta");

        let AdoptedRelay {
            relay,
            hive: hive_ref,
            ..
        } = adopt_running(&hive, 20, Some("beta"), DEFAULT_TOOL)
            .unwrap()
            .expect("a running relay is adopted");
        assert_eq!(relay.profile(), "beta");
        assert_eq!(hive_ref.hive_name, "beta");
        // The further profile's relay is stopped, not left unsupervised.
        assert_eq!(
            hive.relay_status("alpha").unwrap().status,
            "stopped",
            "alpha's relay is stopped"
        );
        assert_eq!(hive.relay_start_calls(), 0);
    }

    #[test]
    fn adopt_running_prefers_the_active_profile_when_no_hive_is_chosen() {
        let hive = FakeHiveClient::new();
        // alpha is listed first, beta is the profile the relay asks for
        // work first: the restore picks beta, and so does the adoption.
        hive.add_joined_externally("alpha", "https://hub.example.com");
        hive.add_joined_externally("beta", "https://hub.example.com");
        hive.set_active_profile("beta");
        let mut status = hive.get_relay_status();
        status.hive = "alpha".to_string();
        hive.set_named_relay_status("alpha", status.clone());
        status.hive = "beta".to_string();
        hive.set_named_relay_status("beta", status);
        hive.start_relay_externally("alpha");
        hive.start_relay_externally("beta");

        let AdoptedRelay { relay, .. } = adopt_running(&hive, 20, None, DEFAULT_TOOL)
            .unwrap()
            .expect("a running relay is adopted");
        assert_eq!(relay.profile(), "beta");
        assert_eq!(
            hive.relay_status("alpha").unwrap().status,
            "stopped",
            "alpha's relay is stopped"
        );
    }
}
