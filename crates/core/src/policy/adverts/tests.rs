//! Support tests: when the advert monitor is wanted, and the rule that applies an advert, as tables.

mod worn_drop;

use std::time::Duration;

use pods_proto::battery::{Batteries, Charge};
use pods_proto::ear::EarReport;
use pods_proto::keys::Key;
use pods_proto::model::Model;
use pods_proto::proximity::{AdvertData, advert_data};
use pods_samples::advert::{HEADER_LEN, Keys, SEALED_LEN, advert_of, case_advert_of};
use pods_samples::{IDENTITY_KEY, PAYLOAD_KEY};

use super::{CASE_ADVERT_FRESH_MS, MonitorFact, Sighting};
use crate::link::{SavedKeys, Signal};
use crate::policy::sleep::RESUME_SETTLE_MS;
use crate::policy::tests::{device, sample_keys as keys};
use crate::policy::{Effect, Fact, Policy, SleepEdge};
use crate::state::{AdvertIntake, LidState, State};

/// Paired AirPods Pro 3, the left bud primary and in the case, the right one in an ear, the case at 70 percent and charging, the lid open.
const HEADER: [u8; HEADER_LEN] = [
    0x07, 0x19, 0x01, 0x27, 0x20, 0x62, 0x88, 0x47, 0x00, 0x00, 0x00,
];
/// The same advert from an AirPods Max on the Lightning port.
const MAX_HEADER: [u8; HEADER_LEN] = [
    0x07, 0x19, 0x01, 0x0a, 0x20, 0x62, 0x88, 0x47, 0x00, 0x00, 0x04,
];
/// Primary 80 charging, secondary 60, case 40.
const PAYLOAD: [u8; SEALED_LEN] = [0x00, 0xd0, 0x3c, 0x28, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const RANDOM: [u8; 3] = [0x40, 0x00, 0x01];
const OTHER_IDENTITY: [u8; 16] = [0x11; 16];
const CONNECTION_AT: usize = 10;
/// Primary left, this bud in the case, and neither bud worn.
const IN_CASE_STATUS: u8 = 0x60;

fn sighting_from(header: [u8; HEADER_LEN], identity: [u8; 16]) -> Sighting {
    let made = Keys {
        identity,
        payload: PAYLOAD_KEY,
    };
    let advert = advert_of(header, PAYLOAD, &made, RANDOM);
    Sighting {
        address: advert.address.parse().unwrap(),
        data: AdvertData::Pods(advert.data),
    }
}

fn ours() -> Sighting {
    sighting_from(HEADER, IDENTITY_KEY)
}

fn worn_with_connection(connection: u8) -> Sighting {
    let mut header = HEADER;
    header[CONNECTION_AT] = connection;
    sighting_from(header, IDENTITY_KEY)
}

fn out_of_ear(in_case: bool) -> Sighting {
    let mut header = HEADER;
    header[5] = if in_case { IN_CASE_STATUS } else { 0x20 };
    if in_case {
        header[8] = 0x08;
    }
    sighting_from(header, IDENTITY_KEY)
}

#[test]
fn an_active_device_accepts_only_its_own_adverts() {
    for (saved, accepted) in [(Some(device()), true), (None, false)] {
        let mut policy = Policy::new(Some(SavedKeys {
            keys: keys().keys,
            device: saved,
        }));
        let mut state = State::default();
        let before = state.clone();
        assert_eq!(
            policy.advert(&mut state, &ours(), Some(device()), Duration::ZERO),
            None
        );
        assert_eq!(state != before, accepted);
        assert_eq!(state.advert_device, saved);
    }
}

#[test]
fn a_wear_edge_asks_once_and_steady_wear_never_repeats() {
    let (mut policy, mut state) = listening();
    let mut see = |advert, ms| see_advert(&mut policy, &mut state, advert, ms);
    assert!(!see(ours(), 0), "no out-of-ear advert yet");
    assert!(!see(out_of_ear(false), 1));
    assert!(see(ours(), 2), "the wear edge asks to connect");
    assert!(!see(ours(), 30_002), "steady wear is not a new edge");
}

#[test]
fn only_a_disconnected_wear_edge_asks_to_connect() {
    let (mut policy, mut state) = listening();
    let now = Duration::ZERO;
    for connection in [0x04, 0x05, 0x06, 0x07, 0x09, 0xff, 0x00] {
        assert!(
            policy
                .advert(&mut state, &out_of_ear(false), None, now)
                .is_none()
        );
        assert_eq!(
            policy.advert(&mut state, &worn_with_connection(connection), None, now),
            (connection == 0x00).then_some(device()),
            "wear edge with connection byte {connection:#04x}"
        );
        assert!(state.ear.any_in_ear());
    }
}

#[test]
fn legacy_keys_read_adverts_without_asking_to_connect() {
    let legacy = SavedKeys {
        device: None,
        ..keys()
    };
    let mut policy = Policy::new(Some(legacy));
    let mut state = applied(&policy, &Fact::Monitor(MonitorFact::Registered));
    let mut see = |advert, ms| see_advert(&mut policy, &mut state, advert, ms);
    assert!(!see(out_of_ear(false), 0));
    assert!(!see(ours(), 1), "no saved device to connect");
    assert!(state.ear.any_in_ear(), "the advert is still read");
}

#[test]
fn wear_edges_are_throttled_until_thirty_seconds_after_the_attempt() {
    let (mut policy, mut state) = listening();
    let mut see = |advert, ms| see_advert(&mut policy, &mut state, advert, ms);
    assert!(!see(out_of_ear(false), 0));
    assert!(see(ours(), 1), "the first edge asks to connect");
    assert!(!see(out_of_ear(false), 29_999));
    assert!(!see(ours(), 30_000), "one millisecond before cooldown");
    assert!(!see(ours(), 30_001), "the blocked edge is spent");
    assert!(!see(out_of_ear(false), 30_001));
    assert!(see(ours(), 30_001), "a new edge at the cooldown boundary");
}

/// The log effects of the policy's step on one advert, after the advert is read as the driver reads it.
fn logs_after(policy: &mut Policy, state: &mut State, sighting: Sighting, ms: u64) -> Vec<Effect> {
    let _dialed = see_advert(policy, state, sighting, ms);
    policy
        .step(state, Fact::Advert(sighting), Duration::from_millis(ms))
        .into_iter()
        .filter(|effect| matches!(effect, Effect::Log(_)))
        .collect()
}

#[test]
fn a_wear_edge_that_dials_nothing_logs_its_reason_once() {
    let line = |reason: &str| vec![Effect::Log(format!("link: worn, no connect: {reason}"))];
    let (mut policy, mut state) = listening();
    assert_eq!(
        logs_after(&mut policy, &mut state, out_of_ear(false), 0),
        []
    );
    assert_eq!(
        logs_after(&mut policy, &mut state, ours(), 1),
        [],
        "the edge dials"
    );
    assert_eq!(
        logs_after(&mut policy, &mut state, out_of_ear(false), 2),
        []
    );
    assert_eq!(
        logs_after(&mut policy, &mut state, ours(), 3),
        line("cooldown")
    );
    assert_eq!(
        logs_after(&mut policy, &mut state, ours(), 4),
        [],
        "steady wear logs nothing"
    );
    policy.manual_disconnect();
    assert_eq!(
        logs_after(&mut policy, &mut state, out_of_ear(false), 31_000),
        []
    );
    assert_eq!(
        logs_after(&mut policy, &mut state, ours(), 31_001),
        line("held after a disconnect")
    );
    assert_eq!(
        logs_after(&mut policy, &mut state, out_of_ear(true), 31_002),
        [],
        "the case clears the hold"
    );
    assert_eq!(
        logs_after(&mut policy, &mut state, worn_with_connection(0x05), 31_003),
        line("the advert does not report disconnection")
    );
}

#[test]
fn a_manual_disconnect_holds_until_the_case() {
    let (mut policy, mut state) = listening();
    policy.manual_disconnect();
    let mut see = |advert, ms| {
        policy
            .advert(&mut state, &advert, None, Duration::from_millis(ms))
            .is_some()
    };
    assert!(!see(out_of_ear(false), 0));
    assert!(!see(ours(), 1), "an early edge is held");
    assert!(!see(out_of_ear(true), 2));
    assert!(see(ours(), 3), "the case clears the hold");
}

#[test]
fn a_manual_disconnect_needs_ten_continuous_seconds_both_out() {
    let (mut policy, mut state) = listening();
    policy.manual_disconnect();
    let mut see = |advert, ms| {
        policy
            .advert(&mut state, &advert, None, Duration::from_millis(ms))
            .is_some()
    };
    assert!(!see(out_of_ear(false), 0));
    assert!(
        !see(ours(), 9_999),
        "one millisecond short resets the interval"
    );
    assert!(!see(out_of_ear(false), 10_000));
    assert!(!see(ours(), 19_999), "the first interval does not count");
    assert!(!see(out_of_ear(false), 20_000));
    assert!(see(ours(), 30_000), "ten seconds out clears the hold");
}

#[test]
fn the_link_ignores_wear_adverts_until_down_then_requires_a_new_edge() {
    let (mut policy, mut state) = listening();
    let start = Duration::ZERO;
    drop(policy.step(&state, Fact::Link(up()), start));
    assert!(
        policy
            .advert(&mut state, &out_of_ear(false), None, start)
            .is_none()
    );
    assert!(policy.advert(&mut state, &ours(), None, start).is_none());
    drop(policy.step(&state, Fact::Link(link_down()), start));
    assert!(policy.advert(&mut state, &ours(), None, start).is_none());
    assert!(
        policy
            .advert(&mut state, &out_of_ear(false), None, start)
            .is_none()
    );
    assert!(policy.advert(&mut state, &ours(), None, start).is_some());
}

fn in_open_case(both_charging: bool) -> Sighting {
    let mut header = HEADER;
    header[5] = IN_CASE_STATUS;
    let mut payload = PAYLOAD;
    if both_charging {
        payload[2] |= 0x80;
    }
    let made = Keys {
        identity: IDENTITY_KEY,
        payload: PAYLOAD_KEY,
    };
    let advert = advert_of(header, payload, &made, RANDOM);
    Sighting {
        address: advert.address.parse().unwrap(),
        data: AdvertData::Pods(advert.data),
    }
}

#[test]
fn an_open_case_clears_the_hold_only_with_both_buds_charging() {
    for (both_charging, cleared) in [(true, true), (false, false)] {
        let (mut policy, mut state) = listening();
        policy.manual_disconnect();
        let mut see = |advert, ms| {
            policy
                .advert(&mut state, &advert, None, Duration::from_millis(ms))
                .is_some()
        };
        assert!(!see(out_of_ear(false), 0));
        assert!(!see(in_open_case(both_charging), 1));
        assert_eq!(see(ours(), 2), cleared, "both charging: {both_charging}");
    }
}

#[test]
fn a_monitor_gap_forgets_the_wear_seen_before_it() {
    for gap in [MonitorFact::Unavailable, MonitorFact::Interrupted] {
        let (mut policy, mut state) = listening();
        assert!(
            policy
                .advert(&mut state, &out_of_ear(false), None, Duration::ZERO)
                .is_none()
        );
        let gap = Fact::Monitor(gap);
        policy.apply(&mut state, &gap);
        drop(policy.step(&state, gap, Duration::ZERO));
        policy.apply(&mut state, &Fact::Monitor(MonitorFact::Registered));
        assert!(
            policy
                .advert(&mut state, &ours(), None, Duration::from_millis(1))
                .is_none(),
            "no edge across the gap"
        );
    }
}

#[test]
fn a_link_between_out_and_worn_adverts_is_not_a_wear_edge() {
    let (mut policy, mut state) = listening();
    let now = Duration::ZERO;
    assert!(
        policy
            .advert(&mut state, &out_of_ear(false), None, now)
            .is_none()
    );
    let link = Fact::Link(up());
    policy.apply(&mut state, &link);
    drop(policy.step(&state, link, now));
    drop(policy.step(&state, Fact::Link(link_down()), now));
    policy.apply(&mut state, &Fact::Monitor(MonitorFact::Registered));
    assert!(
        policy.advert(&mut state, &ours(), None, now).is_none(),
        "no edge across a link"
    );
}

#[test]
fn a_payload_key_change_between_adverts_is_not_a_wear_edge() {
    let (mut policy, mut state) = listening();
    let now = Duration::ZERO;
    assert!(
        policy
            .advert(&mut state, &out_of_ear(false), None, now)
            .is_none()
    );
    let renewed = Keys {
        identity: IDENTITY_KEY,
        payload: [0x22; 16],
    };
    let mut proximity_keys = keys();
    proximity_keys.keys.payload = Key::from_bytes(renewed.payload);
    drop(policy.step(&state, Fact::Link(Signal::Keys(proximity_keys)), now));
    let worn = advert_of(HEADER, PAYLOAD, &renewed, RANDOM);
    let sighting = Sighting {
        address: worn.address.parse().unwrap(),
        data: AdvertData::Pods(worn.data),
    };
    assert!(
        policy.advert(&mut state, &sighting, None, now).is_none(),
        "no edge across a key change"
    );
}

#[test]
fn a_link_after_a_manual_disconnect_ends_the_hold() {
    let (mut policy, mut state) = listening();
    policy.manual_disconnect();
    assert!(
        policy
            .advert(&mut state, &out_of_ear(false), None, Duration::ZERO)
            .is_none()
    );
    assert!(
        policy
            .advert(&mut state, &ours(), None, Duration::ZERO)
            .is_none()
    );
    let link = Fact::Link(up());
    policy.apply(&mut state, &link);
    drop(policy.step(&state, link, Duration::ZERO));
    drop(policy.step(&state, Fact::Link(link_down()), Duration::ZERO));
    policy.apply(&mut state, &Fact::Monitor(MonitorFact::Registered));
    assert!(
        policy
            .advert(&mut state, &out_of_ear(false), None, Duration::ZERO)
            .is_none()
    );
    assert!(
        policy
            .advert(&mut state, &ours(), None, Duration::from_millis(1))
            .is_some(),
        "the hold ended with the link"
    );
}

fn listening() -> (Policy, State) {
    let policy = Policy::new(Some(keys()));
    let state = applied(&policy, &Fact::Monitor(MonitorFact::Registered));
    (policy, state)
}

fn see_advert(policy: &mut Policy, state: &mut State, sighting: Sighting, ms: u64) -> bool {
    let now = Duration::from_millis(ms);
    let connect = policy.advert(state, &sighting, None, now).is_some();
    if connect {
        policy.connect_attempted(now);
    }
    connect
}

fn charge(level: u8, charging: bool) -> Charge {
    Charge { level, charging }
}

fn up() -> Signal {
    Signal::Up { device: device() }
}

fn link_down() -> Signal {
    Signal::Down
}

/// The state after `policy` applies `fact` to a fresh one.
fn applied(policy: &Policy, fact: &Fact) -> State {
    let mut state = State::default();
    policy.apply(&mut state, fact);
    state
}

fn advertised(mut policy: Policy, sighting: Sighting) -> State {
    let mut state = State::default();
    assert!(
        policy
            .advert(&mut state, &sighting, None, Duration::ZERO)
            .is_none()
    );
    state
}

/// The C++ let the clear nibble's 70 overwrite the decrypted 40; the decrypted percent is the exact one.
#[test]
fn an_advert_from_our_pods_sets_what_the_cpp_sets_but_the_exact_case() {
    let state = advertised(Policy::new(Some(keys())), ours());
    let wanted = State {
        model: Model::AirPodsPro3,
        batteries: Batteries {
            left: Some(charge(80, true)),
            right: Some(charge(60, false)),
            case: Some(charge(40, false)),
            headset: None,
        },
        primary: Some(pods_proto::battery::Component::Left),
        ear: EarReport::from_in_ear(false, true),
        lid_state: LidState::Open,
        advert_device: Some(device()),
        ..State::default()
    };
    assert_eq!(state, wanted);
}

#[test]
fn an_advert_that_does_not_resolve_parse_or_find_keys_changes_nothing() {
    let mut header = HEADER;
    header[0] = 0x10;
    let mut linked = Policy::new(Some(keys()));
    drop(linked.step(&State::default(), Fact::Link(up()), Duration::ZERO));
    let rows = [
        (
            "another identity key",
            Policy::new(Some(keys())),
            sighting_from(HEADER, OTHER_IDENTITY),
        ),
        (
            "not a proximity advert",
            Policy::new(Some(keys())),
            sighting_from(header, IDENTITY_KEY),
        ),
        ("no keys held", Policy::default(), ours()),
        ("the link up", linked, ours()),
    ];
    for (row, policy, sighting) in rows {
        assert_eq!(advertised(policy, sighting), State::default(), "{row}");
    }
}

/// The case's opened block: the lid shut, the case at 70, both buds at 84 and charging, then its variant and counter.
const CASE_BLOCK: [u8; SEALED_LEN] = [
    0x18, 0x20, 0x0a, 0x46, 0xd4, 0xd4, 0x5b, 0x02, 0, 0, 0, 0, 0xdf, 0xdd, 0x3f, 0,
];
/// The case's absent marker for a bud that is not docked.
const NOT_DOCKED: u8 = 0xff;
/// A static random address, the kind the case sends from, which no identity key resolves.
const CASE_ADDRESS: &str = "CC:00:00:00:00:01";

fn case_sighting(block: [u8; SEALED_LEN], payload: [u8; 16]) -> Sighting {
    let made = Keys {
        identity: IDENTITY_KEY,
        payload,
    };
    Sighting {
        address: CASE_ADDRESS.parse().unwrap(),
        data: advert_data(&case_advert_of(block, &made)).unwrap(),
    }
}

#[test]
fn the_cases_own_advert_sets_the_case_and_the_docked_buds_and_dials_nothing() {
    let (mut policy, mut state) = listening();
    assert!(!see_advert(
        &mut policy,
        &mut state,
        case_sighting(CASE_BLOCK, PAYLOAD_KEY),
        0
    ));
    assert_eq!(policy.take_case_reading(), Some(charge(70, false)));
    assert_eq!(policy.take_case_reading(), None, "taken once");
    assert_eq!(
        state.batteries,
        Batteries {
            left: Some(charge(84, true)),
            right: Some(charge(84, true)),
            case: Some(charge(70, false)),
            headset: None,
        }
    );
    assert_eq!(state.lid_state, LidState::Closed);
    assert_eq!(state.advert_device, Some(device()));
    assert_eq!(state.ear, EarReport::default(), "the case reports no ears");
    assert_eq!(state.model, Model::Unknown, "the case names no model");
}

#[test]
fn a_case_without_docked_buds_leaves_the_bud_readings_alone() {
    let mut worn = CASE_BLOCK;
    worn[4] = NOT_DOCKED;
    worn[5] = NOT_DOCKED;
    let (mut policy, mut state) = listening();
    see_advert(&mut policy, &mut state, ours(), 0);
    see_advert(&mut policy, &mut state, case_sighting(worn, PAYLOAD_KEY), 1);
    assert_eq!(state.batteries.left, Some(charge(80, true)));
    assert_eq!(state.batteries.right, Some(charge(60, false)));
    assert_eq!(state.batteries.case, Some(charge(70, false)));
}

#[test]
fn another_cases_advert_changes_nothing() {
    let theirs = case_sighting(CASE_BLOCK, [0x22; 16]);
    assert_eq!(
        advertised(Policy::new(Some(keys())), theirs),
        State::default()
    );
}

#[test]
fn a_pods_advert_out_of_the_case_keeps_the_lid_the_case_reported() {
    let (mut policy, mut state) = listening();
    see_advert(
        &mut policy,
        &mut state,
        case_sighting(CASE_BLOCK, PAYLOAD_KEY),
        0,
    );
    assert_eq!(state.lid_state, LidState::Closed);
    see_advert(&mut policy, &mut state, out_of_ear(false), 2_000);
    assert_eq!(
        state.lid_state,
        LidState::Closed,
        "the case reported two seconds ago"
    );
    let mut open = CASE_BLOCK;
    open[2] = 0x02;
    see_advert(
        &mut policy,
        &mut state,
        case_sighting(open, PAYLOAD_KEY),
        4_000,
    );
    assert_eq!(state.lid_state, LidState::Open);
    see_advert(&mut policy, &mut state, out_of_ear(false), 4_500);
    assert_eq!(state.lid_state, LidState::Open);
}

#[test]
fn the_pods_report_the_case_again_once_its_advert_expires() {
    let (mut policy, mut state) = listening();
    see_advert(
        &mut policy,
        &mut state,
        case_sighting(CASE_BLOCK, PAYLOAD_KEY),
        0,
    );
    assert_eq!(policy.take_case_reading(), Some(charge(70, false)));
    see_advert(
        &mut policy,
        &mut state,
        ours(),
        CASE_ADVERT_FRESH_MS.saturating_sub(1),
    );
    assert_eq!(state.lid_state, LidState::Closed);
    assert_eq!(state.batteries.case, Some(charge(70, false)));
    assert_eq!(policy.take_case_reading(), None);
    let expires = Duration::from_millis(CASE_ADVERT_FRESH_MS);
    assert_eq!(
        policy.recent_case_charge(device(), expires.saturating_sub(Duration::from_millis(1))),
        Some(charge(70, false)),
    );
    assert_eq!(policy.recent_case_charge(device(), expires), None);
    see_advert(&mut policy, &mut state, ours(), CASE_ADVERT_FRESH_MS);
    assert_eq!(state.lid_state, LidState::Open);
    assert_eq!(state.batteries.case, Some(charge(40, false)));
    assert_eq!(policy.take_case_reading(), Some(charge(40, false)));
    see_advert(
        &mut policy,
        &mut state,
        out_of_ear(false),
        CASE_ADVERT_FRESH_MS,
    );
    assert_eq!(state.lid_state, LidState::Unknown);
}

#[test]
fn the_clear_nibble_fills_a_case_the_payload_cannot_read_without_blurring_a_reading_in_the_same_ten()
 {
    let mut unread = PAYLOAD;
    unread[3] = 0x7f;
    let rows = [
        ("nothing held", 0x47, None, Some(charge(70, true))),
        (
            "held 73 keeps its percent",
            0x47,
            Some(charge(73, false)),
            Some(charge(73, true)),
        ),
        (
            "held 79 keeps its percent",
            0x07,
            Some(charge(79, true)),
            Some(charge(79, false)),
        ),
        (
            "held 66 is in the ten below",
            0x47,
            Some(charge(66, false)),
            Some(charge(70, true)),
        ),
        (
            "held 83 is in the ten above",
            0x47,
            Some(charge(83, false)),
            Some(charge(70, true)),
        ),
        (
            "an unknown nibble leaves it",
            0x0f,
            Some(charge(83, false)),
            Some(charge(83, false)),
        ),
    ];
    for (row, nibble, held, wanted) in rows {
        let mut header = HEADER;
        header[7] = nibble;
        let made = Keys {
            identity: IDENTITY_KEY,
            payload: PAYLOAD_KEY,
        };
        let advert = advert_of(header, unread, &made, RANDOM);
        let sighting = Sighting {
            address: advert.address.parse().unwrap(),
            data: AdvertData::Pods(advert.data),
        };
        let mut state = State::default();
        state.batteries.case = held;
        let mut policy = Policy::new(Some(keys()));
        assert!(
            policy
                .advert(&mut state, &sighting, None, Duration::ZERO)
                .is_none()
        );
        assert_eq!(state.batteries.case, wanted, "{row}");
        assert_eq!(policy.take_case_reading(), None, "{row}");
    }
}

#[test]
fn only_the_decrypted_case_is_a_reading_and_it_is_taken_once() {
    let mut policy = Policy::new(Some(keys()));
    let mut state = State::default();
    assert!(
        policy
            .advert(&mut state, &ours(), None, Duration::ZERO)
            .is_none()
    );
    assert_eq!(policy.take_case_reading(), Some(charge(40, false)));
    assert_eq!(policy.take_case_reading(), None);
}

#[test]
fn a_headset_takes_its_one_battery_and_no_case() {
    let state = advertised(
        Policy::new(Some(keys())),
        sighting_from(MAX_HEADER, IDENTITY_KEY),
    );
    assert_eq!(state.model, Model::AirPodsMaxLightning);
    let headset_only = Batteries {
        headset: Some(charge(80, true)),
        ..Batteries::default()
    };
    assert_eq!(state.batteries, headset_only);
}

#[test]
fn the_monitor_starts_with_keys_even_if_the_link_is_up() {
    let state = State::default();
    assert_eq!(Policy::new(Some(keys())).start(), [Effect::Monitor]);
    assert_eq!(Policy::default().start(), []);
    for link_up in [false, true] {
        let mut policy = Policy::default();
        if link_up {
            drop(policy.step(&state, Fact::Link(up()), Duration::ZERO));
        }
        let reply = || Fact::Link(Signal::Keys(keys()));
        assert_eq!(
            policy.step(&state, reply(), Duration::ZERO),
            [Effect::StoreKeys(keys()), Effect::Monitor],
        );
        assert_eq!(
            policy.step(&state, reply(), Duration::ZERO),
            [Effect::StoreKeys(keys())],
        );
    }
}

#[test]
fn a_wake_asks_for_the_monitor_again_only_while_it_is_wanted() {
    let settle = Duration::from_millis(RESUME_SETTLE_MS);
    let before = settle.saturating_sub(Duration::from_millis(1));
    for (held, wanted) in [
        (Some(keys()), vec![Effect::Wake, Effect::Monitor]),
        (None, vec![Effect::Wake]),
    ] {
        let mut policy = Policy::new(held);
        drop(policy.step(
            &State::default(),
            Fact::Sleep(SleepEdge::Woke),
            Duration::ZERO,
        ));
        assert_eq!(policy.step(&State::default(), Fact::Tick, before), []);
        assert_eq!(policy.step(&State::default(), Fact::Tick, settle), wanted);
    }
}

#[test]
fn monitor_intake_is_reported_only_after_keys_have_been_held() {
    let intake = |policy: &Policy, fact: Fact| applied(policy, &fact).advert_intake;
    let keyed = Policy::new(Some(keys()));
    assert_eq!(
        intake(&keyed, Fact::Monitor(MonitorFact::Registered)),
        AdvertIntake::Listening
    );
    assert_eq!(
        intake(&keyed, Fact::Monitor(MonitorFact::Unavailable)),
        AdvertIntake::Unavailable
    );
    let unavailable = State {
        advert_intake: AdvertIntake::Unavailable,
        ..State::default()
    };
    let mut unkeyed = unavailable.clone();
    Policy::default().apply(&mut unkeyed, &Fact::Monitor(MonitorFact::Registered));
    assert_eq!(unkeyed, unavailable);
}
