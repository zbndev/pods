//! Recovery after an unexpected drop while worn: its backoff, its cap and what cancels it.

use std::time::Duration;

use pods_proto::addr::BdAddr;

use super::super::{MonitorFact, WORN_DROP_BACKOFF_MS};
use super::{device, keys, link_down, listening, out_of_ear, see_advert, up, worn_with_connection};
use crate::link::{SavedKeys, Signal};
use crate::policy::{Fact, Policy};
use crate::state::State;

const DISCONNECTED: u8 = 0x00;
/// A connection the advert reports, to this host or another.
const CONNECTED: u8 = 0x04;
const FIRST_WAIT_MS: u64 = WORN_DROP_BACKOFF_MS[0];
const LAST_WAIT_MS: u64 = WORN_DROP_BACKOFF_MS[2];
const OTHER: [u8; 6] = [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x02];

fn drop_at(policy: &mut Policy, ms: u64) {
    policy.worn_drop(device(), Duration::from_millis(ms));
}

/// Whether a worn advert with `connection` dials at `ms`.
fn dials(policy: &mut Policy, state: &mut State, connection: u8, ms: u64) -> bool {
    see_advert(policy, state, worn_with_connection(connection), ms)
}

#[test]
fn a_worn_drop_reconnects_with_backoff_and_stops_after_three_attempts() {
    let (mut policy, mut state) = listening();
    drop_at(&mut policy, 0);
    let mut now = 0;
    for wait in WORN_DROP_BACKOFF_MS {
        now += wait;
        assert!(!dials(&mut policy, &mut state, DISCONNECTED, now - 1));
        assert!(dials(&mut policy, &mut state, DISCONNECTED, now));
    }
    drop_at(&mut policy, now);
    now += LAST_WAIT_MS;
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, now));
    // A link that comes up gives the next drop every attempt again.
    drop(policy.step(&state, Fact::Link(up()), Duration::from_millis(now)));
    drop(policy.step(&state, Fact::Link(link_down()), Duration::from_millis(now)));
    drop_at(&mut policy, now);
    now += FIRST_WAIT_MS;
    assert!(dials(&mut policy, &mut state, DISCONNECTED, now));
}

#[test]
fn a_connection_that_fails_before_the_link_is_up_keeps_the_attempts_spent() {
    let (mut policy, mut state) = listening();
    let mut now = 0;
    for wait in WORN_DROP_BACKOFF_MS {
        // The hold until a late reason arrives, as the driver sets it.
        policy.manual_disconnect();
        drop_at(&mut policy, now);
        now += wait;
        assert!(!dials(&mut policy, &mut state, DISCONNECTED, now - 1));
        assert!(dials(&mut policy, &mut state, DISCONNECTED, now));
        assert!(!dials(&mut policy, &mut state, CONNECTED, now));
    }
    policy.manual_disconnect();
    drop_at(&mut policy, now);
    now += LAST_WAIT_MS;
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, now));
}

#[test]
fn a_due_attempt_the_link_refuses_is_asked_once_per_wait() {
    let (mut policy, mut state) = listening();
    drop_at(&mut policy, 0);
    let mut asked = |ms| {
        let sighting = worn_with_connection(DISCONNECTED);
        policy
            .advert(&mut state, &sighting, None, Duration::from_millis(ms))
            .is_some()
    };
    assert!(asked(FIRST_WAIT_MS));
    assert!(!asked(FIRST_WAIT_MS + 1));
    assert!(!asked(2 * FIRST_WAIT_MS - 1));
    assert!(asked(2 * FIRST_WAIT_MS));
}

#[test]
fn buds_out_cancel_the_recovery_and_give_back_the_attempts() {
    let (mut policy, mut state) = listening();
    drop_at(&mut policy, 0);
    assert!(dials(&mut policy, &mut state, DISCONNECTED, FIRST_WAIT_MS));
    let mut now = FIRST_WAIT_MS;
    assert!(!see_advert(&mut policy, &mut state, out_of_ear(false), now));
    now += LAST_WAIT_MS;
    // Worn again past the cooldown: the wear edge dials, and no recovery follows it.
    assert!(dials(&mut policy, &mut state, DISCONNECTED, now));
    now += LAST_WAIT_MS;
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, now));
    drop_at(&mut policy, now);
    now += FIRST_WAIT_MS;
    assert!(dials(&mut policy, &mut state, DISCONNECTED, now));
}

#[test]
fn another_host_or_a_manual_disconnect_cancels_the_recovery() {
    let (mut policy, mut state) = listening();
    drop_at(&mut policy, 0);
    assert!(!dials(&mut policy, &mut state, CONNECTED, FIRST_WAIT_MS));
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, LAST_WAIT_MS));

    let (mut policy, mut state) = listening();
    drop_at(&mut policy, 0);
    policy.manual_disconnect();
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, FIRST_WAIT_MS));
}

#[test]
fn unchanged_adverts_drive_recovery_from_the_clock_until_spent_or_interrupted() {
    let (mut policy, mut state) = listening();
    drop_at(&mut policy, 0);
    // No post-drop advert yet: the clock does not dial absent pods.
    assert_eq!(policy.deadline(), None);
    assert_eq!(
        policy.worn_drop_due(&state, Duration::from_millis(FIRST_WAIT_MS)),
        None
    );

    // One early worn, disconnected advert confirms the state; no further adverts follow.
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, 500));
    // `Signal::Lost` clears `state.ear` at the end of grace; the confirmed advert still drives the clock.
    state.reset_device();
    let mut now = 0u64;
    for wait in WORN_DROP_BACKOFF_MS {
        now = now.saturating_add(wait);
        assert_eq!(policy.deadline(), Some(Duration::from_millis(now)));
        assert_eq!(
            policy.worn_drop_due(&state, Duration::from_millis(now.saturating_sub(1))),
            None
        );
        assert_eq!(
            policy.worn_drop_due(&state, Duration::from_millis(now)),
            Some(device())
        );
        policy.connect_attempted(Duration::from_millis(now));
    }
    assert_eq!(policy.deadline(), None);
    assert_eq!(
        policy.worn_drop_due(
            &state,
            Duration::from_millis(now.saturating_add(LAST_WAIT_MS))
        ),
        None
    );

    // A monitor interruption clears clock confirmation until a fresh advert arrives.
    let (mut policy, mut state) = listening();
    drop_at(&mut policy, 0);
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, 500));
    assert_eq!(
        policy.deadline(),
        Some(Duration::from_millis(FIRST_WAIT_MS))
    );
    drop(policy.step(
        &state,
        Fact::Monitor(MonitorFact::Interrupted),
        Duration::from_millis(1_000),
    ));
    assert_eq!(policy.deadline(), None);
    assert_eq!(
        policy.worn_drop_due(&state, Duration::from_millis(FIRST_WAIT_MS)),
        None
    );
}

#[test]
fn removing_the_device_cancels_the_recovery_and_gives_back_the_attempts() {
    let (mut policy, mut state) = listening();
    drop_at(&mut policy, 0);
    assert!(dials(&mut policy, &mut state, DISCONNECTED, FIRST_WAIT_MS));

    policy.cancel_recovery_for(BdAddr::from(OTHER));
    let second_deadline = Duration::from_millis(FIRST_WAIT_MS + WORN_DROP_BACKOFF_MS[1]);
    assert_eq!(policy.deadline(), Some(second_deadline));

    policy.cancel_recovery_for(device());
    assert_eq!(policy.deadline(), None);
    assert_eq!(policy.worn_drop_due(&state, second_deadline), None);

    // Attempts reset on removal, so a later drop starts back at the first wait.
    let again = FIRST_WAIT_MS + WORN_DROP_BACKOFF_MS[1];
    drop_at(&mut policy, again);
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, again + 500));
    assert_eq!(
        policy.deadline(),
        Some(Duration::from_millis(again + FIRST_WAIT_MS))
    );

    policy.cancel_recovery();
    assert_eq!(policy.deadline(), None);
    assert_eq!(
        policy.worn_drop_due(&state, Duration::from_millis(again + FIRST_WAIT_MS)),
        None
    );
}

/// The hold until a late reason arrives, then the only advert of the drop.
fn held_with_one_advert() -> (Policy, State) {
    let (mut policy, mut state) = listening();
    policy.manual_disconnect();
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, 500));
    assert_eq!(policy.deadline(), None, "a hold waits on no clock");
    (policy, state)
}

#[test]
fn an_advert_before_a_late_reason_drives_the_recovery_from_the_clock() {
    let (mut policy, state) = held_with_one_advert();
    drop_at(&mut policy, 1_000);
    let due = 1_000 + FIRST_WAIT_MS;
    assert_eq!(policy.deadline(), Some(Duration::from_millis(due)));
    assert_eq!(
        policy.worn_drop_due(&state, Duration::from_millis(due - 1)),
        None
    );
    assert_eq!(
        policy.worn_drop_due(&state, Duration::from_millis(due)),
        Some(device())
    );
}

type Cancel = fn(&mut Policy, &mut State);

#[test]
fn what_cancels_a_recovery_also_drops_an_advert_seen_before_the_reason() {
    fn fact(policy: &mut Policy, state: &State, fact: Fact) {
        drop(policy.step(state, fact, Duration::from_millis(600)));
    }
    let cancels: [(&str, Cancel); 11] = [
        ("buds out", |policy, state| {
            assert!(!see_advert(policy, state, out_of_ear(false), 600));
        }),
        ("another connection", |policy, state| {
            assert!(!dials(policy, state, CONNECTED, 600));
        }),
        ("a disconnect command", |policy, _| {
            policy.manual_disconnect();
        }),
        ("a monitor interruption", |policy, state| {
            fact(policy, state, Fact::Monitor(MonitorFact::Interrupted));
        }),
        ("no monitor", |policy, state| {
            fact(policy, state, Fact::Monitor(MonitorFact::Unavailable));
        }),
        ("a link up", |policy, state| {
            fact(policy, state, Fact::Link(up()));
            fact(policy, state, Fact::Link(link_down()));
        }),
        ("new keys", |policy, state| {
            let other = SavedKeys {
                device: Some(BdAddr::from(OTHER)),
                ..keys()
            };
            fact(policy, state, Fact::Link(Signal::Keys(other)));
            fact(policy, state, Fact::Link(Signal::Keys(keys())));
        }),
        ("a cancelled recovery", |policy, _| policy.cancel_recovery()),
        ("the device removed", |policy, _| {
            policy.cancel_recovery_for(device());
        }),
        ("an exit", |policy, state| fact(policy, state, Fact::Exit)),
        ("a drop of another device", |policy, _| {
            policy.worn_drop(BdAddr::from(OTHER), Duration::from_millis(600));
        }),
    ];
    for (what, cancel) in cancels {
        let (mut policy, mut state) = held_with_one_advert();
        cancel(&mut policy, &mut state);
        drop_at(&mut policy, 1_000);
        assert_eq!(policy.deadline(), None, "{what}");
    }

    let (mut policy, _state) = held_with_one_advert();
    policy.cancel_recovery_for(BdAddr::from(OTHER));
    drop_at(&mut policy, 1_000);
    assert!(policy.deadline().is_some(), "another device removed");
}

/// Whether the clock dials at `ms`, and not one millisecond before; a dial spends an attempt.
fn clock_dials(policy: &mut Policy, state: &State, ms: u64) -> bool {
    assert_eq!(
        policy.worn_drop_due(state, Duration::from_millis(ms.saturating_sub(1))),
        None
    );
    let due = policy.worn_drop_due(state, Duration::from_millis(ms));
    if due.is_some() {
        policy.connect_attempted(Duration::from_millis(ms));
    }
    due == Some(device())
}

/// A drop at 0 that one advert confirmed, with BlueZ connected again.
fn suspended_after_one_advert() -> (Policy, State) {
    let (mut policy, mut state) = listening();
    drop_at(&mut policy, 0);
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, 500));
    policy.suspend_recovery(device());
    (policy, state)
}

#[test]
fn a_suspended_recovery_never_wakes_and_resumes_with_the_attempts_left() {
    let (mut policy, mut state) = suspended_after_one_advert();
    // The ears are unknown after a reset, and no advert follows.
    state.reset_device();
    let mut now = 500;
    for wait in WORN_DROP_BACKOFF_MS {
        policy.suspend_recovery(device());
        assert!(policy.has_suspended_recovery(device()));
        now += LAST_WAIT_MS;
        assert_eq!(policy.deadline(), None);
        assert!(!clock_dials(&mut policy, &state, now));

        policy.resume_recovery(BdAddr::from(OTHER), Duration::from_millis(now), false);
        assert!(policy.has_suspended_recovery(device()), "another device");
        policy.resume_recovery(device(), Duration::from_millis(now), false);
        assert!(!policy.has_suspended_recovery(device()));
        now += wait;
        assert_eq!(policy.deadline(), Some(Duration::from_millis(now)));
        assert!(clock_dials(&mut policy, &state, now), "after {wait} ms");
    }
    policy.suspend_recovery(device());
    policy.resume_recovery(device(), Duration::from_millis(now), false);
    assert_eq!(policy.deadline(), None, "every attempt is spent");
    assert!(!clock_dials(&mut policy, &state, now + LAST_WAIT_MS));
}

#[test]
fn a_connected_advert_while_suspended_only_asks_for_a_new_confirmation() {
    let (mut policy, mut state) = suspended_after_one_advert();
    assert!(!dials(&mut policy, &mut state, CONNECTED, LAST_WAIT_MS));
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, LAST_WAIT_MS));
    assert!(policy.has_suspended_recovery(device()));

    policy.resume_recovery(device(), Duration::from_millis(LAST_WAIT_MS), false);
    // An advert read while BlueZ still held the device does not confirm the next drop.
    assert_eq!(policy.deadline(), None);
    let due = LAST_WAIT_MS + FIRST_WAIT_MS;
    assert!(!dials(&mut policy, &mut state, DISCONNECTED, due - 500));
    assert_eq!(policy.deadline(), Some(Duration::from_millis(due)));
    assert!(clock_dials(&mut policy, &state, due));
}

#[test]
fn what_ends_a_suspended_recovery_leaves_nothing_to_resume() {
    let ends: [(&str, Cancel); 7] = [
        ("buds out", |policy, state| {
            assert!(!see_advert(policy, state, out_of_ear(false), 600));
        }),
        ("a disconnect command", |policy, _| {
            policy.manual_disconnect();
        }),
        ("the device removed", |policy, _| {
            policy.cancel_recovery_for(device());
        }),
        ("BlueZ lost", |policy, _| policy.cancel_recovery()),
        ("a link up", |policy, state| {
            for signal in [up(), link_down()] {
                drop(policy.step(state, Fact::Link(signal), Duration::from_millis(600)));
            }
        }),
        ("an exit", |policy, state| {
            drop(policy.step(state, Fact::Exit, Duration::from_millis(600)));
        }),
        ("another device connected", |policy, _| {
            policy.suspend_recovery(BdAddr::from(OTHER));
        }),
    ];
    for (what, end) in ends {
        let (mut policy, mut state) = suspended_after_one_advert();
        end(&mut policy, &mut state);
        assert!(!policy.has_suspended_recovery(device()), "{what}");
        policy.resume_recovery(device(), Duration::from_millis(1_000), false);
        assert_eq!(policy.deadline(), None, "{what}");
    }
}

#[test]
fn a_held_suspended_recovery_is_confirmed_by_the_last_advert_only() {
    for (adverts, confirmed) in [
        ([DISCONNECTED].as_slice(), true),
        (&[DISCONNECTED, CONNECTED], false),
        (&[CONNECTED, DISCONNECTED], true),
    ] {
        let (mut policy, mut state) = listening();
        drop_at(&mut policy, 0);
        policy.suspend_recovery(device());
        policy.hold_for_disconnect();
        for connection in adverts {
            assert!(!dials(&mut policy, &mut state, *connection, LAST_WAIT_MS));
        }
        assert!(policy.manual_disconnect_held(), "{adverts:?}");
        assert_eq!(policy.deadline(), None, "{adverts:?}");
        assert!(!clock_dials(&mut policy, &state, LAST_WAIT_MS));

        policy.resume_recovery(device(), Duration::from_millis(LAST_WAIT_MS), true);
        assert!(!policy.manual_disconnect_held(), "{adverts:?}");
        let due = LAST_WAIT_MS + FIRST_WAIT_MS;
        assert_eq!(policy.deadline().is_some(), confirmed, "{adverts:?}");
        assert_eq!(clock_dials(&mut policy, &state, due), confirmed);
    }
}

#[test]
fn a_hold_for_a_late_reason_keeps_the_confirmation_and_the_attempts() {
    let (mut policy, mut state) = suspended_after_one_advert();
    policy.connect_attempted(Duration::from_millis(500));
    policy.hold_for_disconnect();
    state.reset_device();
    policy.resume_recovery(device(), Duration::from_millis(1_000), true);
    let due = 1_000 + WORN_DROP_BACKOFF_MS[1];
    assert_eq!(policy.deadline(), Some(Duration::from_millis(due)));
    assert!(clock_dials(&mut policy, &state, due));
}
