//! What waiting for a relay's first quota reading leaves behind: the relay
//! held for the quota, never paused by the wait itself, and a pause the
//! contributor made while Forager waited kept as it was.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError, RelayQuota};
use forager_core::reason::Reason;
use forager_core::service::relay::Relay;
use forager_core::state::Mode;
use std::time::Duration;

const RESERVE: u8 = 20;

fn quota(left: Option<u8>) -> RelayQuota {
    RelayQuota {
        source: "automatic".into(),
        left_percent: left,
        reserve_percent: Some(RESERVE),
        reset_seconds: Some(3600),
        tool: Some("claude".into()),
        ..RelayQuota::default()
    }
}

fn start(
    fake: &FakeHiveClient,
) -> Result<(Relay, forager_core::service::relay::Observation), Reason> {
    let caps = fake.capabilities().unwrap();
    Relay::start(fake, &caps, "test-hive", RESERVE)
}

/// A late reading at the reserve holds the relay, and the hold must survive
/// the first poll after Start: the pause the wait asked for to make the
/// relay rewrite its status is given back, so the poll reads a hold, not a
/// pause only Resume would clear. The hold opens again once the quota
/// allows work.
#[test]
fn a_late_reading_at_the_reserve_holds_the_relay_through_the_polls_after_it() {
    let fake = FakeHiveClient::new();
    fake.set_late_reading(Duration::from_secs(2), quota(Some(0)));

    let (mut relay, seen) = start(&fake).unwrap();
    assert_eq!(seen.reason, Some(Reason::quota_reserve_reached()));
    assert_eq!(seen.mode, Mode::Idle);

    // The poll after Start reads the relay Forager holds, not one it paused.
    relay.poll(&fake).unwrap();
    assert!(!relay.is_paused(), "the hold for the quota read as a pause of the contributor's");
    assert_eq!(fake.get_relay_status().status, "draining");

    // Once the quota allows work again, the hold opens.
    let mut status = fake.get_relay_status();
    status.quota = Some(quota(Some(80)));
    fake.set_relay_status(status);
    relay.poll(&fake).unwrap();
    assert_eq!(fake.get_relay_status().status, "working");
    assert!(!relay.is_paused());
}

/// A pause the contributor makes with hivectl while Forager waits for the
/// first reading is kept: the reading it makes the relay write starts the
/// relay as paused, and no poll resumes it, for only Resume may.
#[test]
fn a_contributor_pause_during_the_wait_is_kept() {
    let fake = FakeHiveClient::new();
    fake.set_late_reading(Duration::from_secs(8), quota(Some(80)));
    fake.set_contributor_pause_during_wait(Duration::from_secs(11));

    let (mut relay, seen) = start(&fake).unwrap();
    assert_eq!(seen.quota.map(|quota| quota.percent_remaining), Some(80));
    assert_eq!(seen.mode, Mode::Paused);
    assert_eq!(seen.reason, Some(Reason::paused()));
    assert!(relay.is_paused(), "the contributor's pause was not recorded");
    assert_eq!(fake.get_relay_status().status, "paused");
    assert_eq!(fake.open_waits(), 0, "the relay could take a task while Forager waited");

    // The quota allows work, but the pause is not Forager's to undo.
    relay.poll(&fake).unwrap();
    assert_eq!(fake.get_relay_status().status, "paused");
    assert!(relay.is_paused());
}

/// A pause asked for to make the relay rewrite its status that cannot be
/// given back stops the relay: one Forager cannot unpause is not one it can
/// supervise.
#[test]
fn a_pause_that_cannot_be_given_back_stops_the_relay() {
    let fake = FakeHiveClient::new();
    fake.set_late_reading(Duration::from_secs(2), quota(Some(80)));
    fake.set_fail("relay_resume", HiveError::Other("boom".into()));

    let reason = start(&fake).unwrap_err();
    assert_eq!(reason.code(), "RELAY_START_FAILED");
    assert_eq!(fake.get_relay_status().status, "stopped");
}
