//! Support tests: which drops while worn hold reconnects, by the reason BlueZ gives and when it arrives.

use std::time::Duration;

use pods_core::command::Command;
use pods_core::link::ladder::HELD_DELAYS_MS;
use pods_core::link::{DeviceAction, End, Event, Phase, SavedKeys};
use pods_core::policy::{Fact, MonitorFact, Sighting, WORN_DROP_BACKOFF_MS};
use pods_core::state::State;
use pods_proto::addr::BdAddr;
use pods_proto::keys::{Key, ProximityKeys};
use pods_proto::proximity::AdvertData;
use pods_samples::advert::{HEADER_LEN, Keys, SEALED_LEN, advert_of};
use pods_samples::{IDENTITY_KEY, PAYLOAD_KEY};
use tokio::sync::{mpsc, oneshot};

use super::super::disconnects::DISCONNECT_REASON_WINDOW_MS;
use super::super::{DeviceEvent, DisconnectReason, Driver, Input, REQUEST_QUEUE, Request, queue};
use super::{device, refusing, unread_outlets};
use crate::daemon::hub::Hub;

/// Our pods worn; the last byte is the connection they report.
const WORN_HEADER: [u8; HEADER_LEN] = [
    0x07, 0x19, 0x01, 0x27, 0x20, 0x62, 0x88, 0x08, 0x00, 0x00, 0x00,
];
const CONNECTION_AT: usize = 10;
const STATUS_AT: usize = 5;
const LID_AT: usize = 8;
/// Both buds out of the ears, outside the case and then in the closed case.
const OUT_STATUS: u8 = 0x20;
const IN_CASE_STATUS: u8 = 0x60;
const LID_CLOSED: u8 = 0x08;
/// How long both buds must be out before a hold ends.
const HOLD_CLEAR_MS: u64 = 10_000;
const DISCONNECTED: u8 = 0x00;
const CONNECTED: u8 = 0x04;
const PAYLOAD: [u8; SEALED_LEN] = [0x00, 0xd0, 0x3c, 0x28, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const RANDOM: [u8; 3] = [0x40, 0x00, 0x01];
const OTHER: [u8; 6] = [0x11; 6];

use DisconnectReason::{Drop, Hold};
use Step::{
    BudsInCase, BudsOut, Disconnect, Down, Gone, Lost, Pass, Reason, ReasonOfOther, Up, UpOfOther,
    WindowPasses, WornAdvert,
};

#[derive(Debug, Clone, Copy)]
enum Step {
    Up,
    UpOfOther,
    Down,
    Gone,
    Lost,
    Reason(DisconnectReason),
    ReasonOfOther(DisconnectReason),
    WindowPasses,
    Pass(u64),
    /// Worn and disconnected.
    WornAdvert,
    BudsOut,
    BudsInCase,
    /// The command `pods disconnect` sends.
    Disconnect,
}

/// A driver nobody runs, keyed to `device()` and listening to adverts, with the requests it makes.
fn listening_driver() -> (Driver, mpsc::Receiver<Request>) {
    let (link, _inputs) = queue();
    let hub = Hub::new(link.clone(), State::default());
    let (requests, made) = mpsc::channel(REQUEST_QUEUE);
    let keys = SavedKeys {
        keys: ProximityKeys {
            identity: Key::from_bytes(IDENTITY_KEY),
            payload: Key::from_bytes(PAYLOAD_KEY),
        },
        device: Some(device()),
    };
    let mut driver = Driver::new(
        hub,
        link,
        requests,
        refusing(),
        unread_outlets(),
        Some(keys),
    );
    driver.observe(Fact::Monitor(MonitorFact::Registered));
    (driver, made)
}

fn worn_advert(driver: &mut Driver, connection: u8) {
    let mut header = WORN_HEADER;
    header[CONNECTION_AT] = connection;
    advertise(driver, header);
}

fn advertise(driver: &mut Driver, header: [u8; HEADER_LEN]) {
    let keys = Keys {
        identity: IDENTITY_KEY,
        payload: PAYLOAD_KEY,
    };
    let advert = advert_of(header, PAYLOAD, &keys, RANDOM);
    driver.take(Input::Advert(Sighting {
        address: advert.address.parse().unwrap(),
        data: AdvertData::Pods(advert.data),
    }));
}

/// Moves the driver's clock on by `ms`.
fn pass(driver: &mut Driver, ms: u64) {
    driver.started = driver
        .started
        .checked_sub(Duration::from_millis(ms))
        .unwrap();
}

fn act(driver: &mut Driver, step: Step) {
    let event = match step {
        Up => DeviceEvent::Up(device()),
        UpOfOther => DeviceEvent::Up(BdAddr::from(OTHER)),
        Down => DeviceEvent::Down(device()),
        Gone => DeviceEvent::Gone(device()),
        Lost => DeviceEvent::Lost,
        Reason(reason) => DeviceEvent::DisconnectReason(device(), reason),
        ReasonOfOther(reason) => DeviceEvent::DisconnectReason(BdAddr::from(OTHER), reason),
        WindowPasses => return pass(driver, DISCONNECT_REASON_WINDOW_MS + 1),
        Pass(ms) => return pass(driver, ms),
        WornAdvert => return worn_advert(driver, DISCONNECTED),
        BudsOut => {
            let mut header = WORN_HEADER;
            header[STATUS_AT] = OUT_STATUS;
            return advertise(driver, header);
        }
        BudsInCase => {
            let mut header = WORN_HEADER;
            header[STATUS_AT] = IN_CASE_STATUS;
            header[LID_AT] = LID_CLOSED;
            return advertise(driver, header);
        }
        Disconnect => {
            let (reply, _answer) = oneshot::channel();
            return driver.take(Input::Command {
                command: Command::Disconnect,
                reply,
            });
        }
    };
    driver.take(Input::Device(event));
}

fn dialed(requests: &mut mpsc::Receiver<Request>) -> bool {
    let mut dialed = false;
    while let Ok(request) = requests.try_recv() {
        dialed |=
            matches!(request, Request::Call { call, .. } if call.action == DeviceAction::Connect);
    }
    dialed
}

#[test]
fn only_a_drop_reason_of_the_same_disconnect_lifts_the_hold() {
    let rows: [(&str, &[Step], bool); 16] = [
        ("no reason", &[Down], true),
        ("drop first", &[Reason(Drop), Down], false),
        ("drop late", &[Down, Reason(Drop)], false),
        ("hold first", &[Reason(Hold), Down], true),
        ("hold late", &[Down, Reason(Hold)], true),
        ("hold, then drop", &[Reason(Hold), Down, Reason(Drop)], true),
        (
            "late hold, then drop",
            &[Down, Reason(Hold), Reason(Drop)],
            true,
        ),
        (
            "drop long before",
            &[Reason(Drop), WindowPasses, Down],
            true,
        ),
        ("drop long after", &[Down, WindowPasses, Reason(Drop)], true),
        ("another device first", &[ReasonOfOther(Drop), Down], true),
        ("another device late", &[Down, ReasonOfOther(Drop)], true),
        (
            "drop before a new connection",
            &[Reason(Drop), Up, Down],
            true,
        ),
        ("drop after BlueZ left", &[Down, Lost, Reason(Drop)], true),
        ("pods disconnect", &[Disconnect, Down, Reason(Drop)], true),
        (
            "pods disconnect before a late drop",
            &[Down, Disconnect, Reason(Drop)],
            true,
        ),
        (
            "pods disconnect during a recovery",
            &[Reason(Drop), Down, Disconnect],
            true,
        ),
    ];
    for (row, steps, held) in rows {
        let (mut driver, _requests) = listening_driver();
        worn_advert(&mut driver, DISCONNECTED);
        act(&mut driver, Up);
        for step in steps {
            act(&mut driver, *step);
        }
        assert_eq!(driver.policy.manual_disconnect_held(), held, "{row}");
    }
}

/// BlueZ connects each time and the channel never opens, with the reason on either side of the drop.
#[test]
fn connections_that_never_bring_the_link_up_spend_the_attempts() {
    for order in [[Reason(Drop), Down], [Down, Reason(Drop)]] {
        let (mut driver, mut requests) = listening_driver();
        worn_advert(&mut driver, DISCONNECTED);
        let mut fail = |driver: &mut Driver, wait| {
            act(driver, Up);
            worn_advert(driver, CONNECTED);
            for step in order {
                act(driver, step);
            }
            driver.take(Input::Ended(End::ConnectFailed));
            pass(driver, wait);
            worn_advert(driver, DISCONNECTED);
            dialed(&mut requests)
        };
        for wait in WORN_DROP_BACKOFF_MS {
            assert!(fail(&mut driver, wait), "{order:?} after {wait} ms");
        }
        assert!(!fail(&mut driver, WORN_DROP_BACKOFF_MS[2]), "{order:?}");
    }
}

/// Fails the channel still opening, so BlueZ alone decides what the link does next.
fn channel_fails(driver: &mut Driver) {
    driver.take(Input::Ended(End::ConnectFailed));
}

/// The clock alone, past the longest wait of a recovery.
fn dials_from_the_clock(driver: &mut Driver, requests: &mut mpsc::Receiver<Request>) -> bool {
    pass(driver, WORN_DROP_BACKOFF_MS[2]);
    driver.tick();
    dialed(requests)
}

#[test]
fn a_connected_device_stops_the_recovery_through_parked() {
    let (mut driver, mut requests) = listening_driver();
    worn_advert(&mut driver, DISCONNECTED);
    for step in [Up, Reason(Drop), Down] {
        act(&mut driver, step);
    }
    channel_fails(&mut driver);
    worn_advert(&mut driver, DISCONNECTED);
    assert!(driver.policy.deadline().is_some(), "the recovery waits");

    act(&mut driver, Up);
    for _ in 0..=HELD_DELAYS_MS.len() {
        assert_eq!(driver.policy.deadline(), None);
        channel_fails(&mut driver);
        assert!(!dials_from_the_clock(&mut driver, &mut requests));
    }
    assert!(matches!(driver.machine.phase(), Phase::Parked { .. }));
    for _ in WORN_DROP_BACKOFF_MS {
        assert_eq!(driver.policy.deadline(), None);
        assert!(!dials_from_the_clock(&mut driver, &mut requests));
    }
}

#[test]
fn one_advert_before_a_late_reason_is_enough_to_reconnect() {
    let (mut driver, mut requests) = listening_driver();
    worn_advert(&mut driver, DISCONNECTED);
    act(&mut driver, Up);
    act(&mut driver, Down);
    channel_fails(&mut driver);
    worn_advert(&mut driver, DISCONNECTED);
    act(&mut driver, Reason(Drop));
    assert!(dials_from_the_clock(&mut driver, &mut requests));
}

#[test]
fn an_advert_from_before_the_drop_confirms_nothing() {
    let (mut driver, mut requests) = listening_driver();
    worn_advert(&mut driver, DISCONNECTED);
    act(&mut driver, Up);
    act(&mut driver, Disconnect);
    act(&mut driver, Down);
    channel_fails(&mut driver);
    act(&mut driver, Up);
    // Still held by the command, and stale, as BlueZ has the device connected.
    worn_advert(&mut driver, DISCONNECTED);
    act(&mut driver, Reason(Drop));
    act(&mut driver, Down);
    channel_fails(&mut driver);
    assert!(!driver.policy.manual_disconnect_held());
    assert!(!dials_from_the_clock(&mut driver, &mut requests));
    worn_advert(&mut driver, DISCONNECTED);
    assert!(dialed(&mut requests));
}

/// A worn drop, one advert after it, and the first dial from the clock; `known` keeps the ears past the end of the channel.
fn dialed_once(known: bool) -> (Driver, mpsc::Receiver<Request>) {
    let (mut driver, mut requests) = listening_driver();
    worn_advert(&mut driver, DISCONNECTED);
    for step in [Up, Reason(Drop), Down] {
        act(&mut driver, step);
    }
    if known {
        channel_fails(&mut driver);
        worn_advert(&mut driver, DISCONNECTED);
    } else {
        worn_advert(&mut driver, DISCONNECTED);
        channel_fails(&mut driver);
    }
    assert_eq!(driver.hub.state().ear.any_in_ear(), known);
    assert!(dials_from_the_clock(&mut driver, &mut requests), "first");
    (driver, requests)
}

#[test]
fn a_dial_that_restores_only_bluez_leaves_the_later_attempts() {
    for known in [false, true] {
        for order in [[Reason(Drop), Down], [Down, Reason(Drop)]] {
            let row = format!("ears known {known}, {order:?}");
            let (mut driver, mut requests) = dialed_once(known);
            for wait in &WORN_DROP_BACKOFF_MS[1..] {
                act(&mut driver, Up);
                assert_eq!(driver.policy.deadline(), None, "{row}");
                for step in order {
                    act(&mut driver, step);
                }
                channel_fails(&mut driver);
                pass(&mut driver, wait - 1_000);
                driver.tick();
                assert!(!dialed(&mut requests), "{row}: before {wait} ms");
                pass(&mut driver, 1_000);
                driver.tick();
                assert!(dialed(&mut requests), "{row}: after {wait} ms");
            }
            act(&mut driver, Up);
            for step in order {
                act(&mut driver, step);
            }
            channel_fails(&mut driver);
            assert!(!dials_from_the_clock(&mut driver, &mut requests), "{row}");
        }
    }
}

#[test]
fn only_a_drop_reason_resumes_a_suspended_recovery() {
    let rows: [(&str, &[Step]); 11] = [
        ("hold first", &[Up, Reason(Hold), Down]),
        ("hold late", &[Up, Down, Reason(Hold)]),
        ("hold, then drop", &[Up, Down, Reason(Hold), Reason(Drop)]),
        (
            "hold late, then a drop of the next connection",
            &[Up, Down, Reason(Hold), Up, Reason(Drop), Down],
        ),
        ("no reason", &[Up, Down]),
        ("drop long after", &[Up, Down, WindowPasses, Reason(Drop)]),
        ("another device late", &[Up, Down, ReasonOfOther(Drop)]),
        ("pods disconnect", &[Up, Disconnect, Reason(Drop), Down]),
        (
            "pods disconnect before a late drop",
            &[Up, Down, Disconnect, Reason(Drop)],
        ),
        ("removed", &[Up, Gone, Up, Reason(Drop), Down]),
        ("BlueZ left", &[Up, Lost, Up, Reason(Drop), Down]),
    ];
    for known in [false, true] {
        for (row, steps) in rows {
            let (mut driver, mut requests) = dialed_once(known);
            for step in steps {
                act(&mut driver, *step);
            }
            channel_fails(&mut driver);
            assert_eq!(driver.policy.deadline(), None, "{row}, ears known {known}");
            assert!(
                !dials_from_the_clock(&mut driver, &mut requests),
                "{row}, ears known {known}"
            );
        }
    }
}

/// The link machine refuses every wear dial while another device has the link, so a resumed clock would wake forever.
#[test]
fn a_device_connected_beside_another_resumes_nothing() {
    let (mut driver, mut requests) = dialed_once(false);
    for step in [UpOfOther, Up, WornAdvert, Reason(Drop), Down] {
        act(&mut driver, step);
        assert_eq!(driver.policy.deadline(), None, "{step:?}");
    }
    assert!(!dials_from_the_clock(&mut driver, &mut requests));
}

/// A confirmed worn drop that BlueZ reconnected before the first dial, so no cooldown hides a later one.
fn reconnected_before_a_dial() -> (Driver, mpsc::Receiver<Request>) {
    let (mut driver, mut requests) = listening_driver();
    worn_advert(&mut driver, DISCONNECTED);
    for step in [Up, Reason(Drop), Down] {
        act(&mut driver, step);
    }
    channel_fails(&mut driver);
    for step in [WornAdvert, Up] {
        act(&mut driver, step);
    }
    assert!(!dialed(&mut requests));
    (driver, requests)
}

#[test]
fn buds_out_and_in_keep_the_hold_of_a_reconnected_drop() {
    let rows: [(&str, &[Step]); 5] = [
        ("hold first", &[Reason(Hold), Down, BudsOut, Pass(1_500)]),
        ("hold late", &[Down, Reason(Hold), BudsOut, Pass(1_500)]),
        (
            "hold after buds out",
            &[Down, BudsOut, Pass(1_500), Reason(Hold)],
        ),
        ("no reason", &[Down, BudsOut, Pass(1_500)]),
        (
            "drop long after",
            &[Down, BudsOut, WindowPasses, Reason(Drop)],
        ),
    ];
    for (row, steps) in rows {
        let (mut driver, mut requests) = reconnected_before_a_dial();
        for step in steps {
            act(&mut driver, *step);
        }
        channel_fails(&mut driver);
        act(&mut driver, WornAdvert);
        assert!(!dialed(&mut requests), "{row}: the wear edge dialed");
        assert!(driver.policy.manual_disconnect_held(), "{row}");
        assert_eq!(driver.policy.deadline(), None, "{row}");
        assert!(!dials_from_the_clock(&mut driver, &mut requests), "{row}");
    }
}

#[test]
fn a_late_hold_reason_neither_extends_nor_restores_the_hold() {
    let rows: [(&str, &[Step]); 2] = [
        (
            "out for the whole wait",
            &[
                Down,
                BudsOut,
                Pass(1_500),
                Reason(Hold),
                Pass(HOLD_CLEAR_MS - 1_500),
            ],
        ),
        ("in the case", &[Down, BudsInCase, Reason(Hold)]),
    ];
    for (row, steps) in rows {
        let (mut driver, mut requests) = reconnected_before_a_dial();
        for step in steps {
            act(&mut driver, *step);
        }
        channel_fails(&mut driver);
        act(&mut driver, WornAdvert);
        assert!(!driver.policy.manual_disconnect_held(), "{row}");
        assert!(dialed(&mut requests), "{row}: a new wear edge dials");
    }
}

#[test]
fn a_drop_reported_again_by_a_sweep_keeps_the_first_window() {
    let rows: [(&str, &[Step], bool); 4] = [
        (
            "drop after the first window",
            &[Down, Pass(1_500), Down, Pass(1_000), Reason(Drop)],
            false,
        ),
        (
            "sweep after a drop that came too late",
            &[Down, Pass(2_100), Reason(Drop), Pass(100), Down],
            false,
        ),
        (
            "drop inside the first window",
            &[Down, Pass(1_500), Down, Pass(400), Reason(Drop)],
            true,
        ),
        (
            "drop of the next connection",
            &[Down, WindowPasses, Up, Reason(Drop), Down],
            true,
        ),
    ];
    for known in [false, true] {
        for (row, steps, resumes) in rows {
            let row = format!("{row}, ears known {known}");
            let (mut driver, mut requests) = dialed_once(known);
            act(&mut driver, Up);
            for step in steps {
                act(&mut driver, *step);
                channel_fails(&mut driver);
            }
            assert_eq!(driver.policy.deadline().is_some(), resumes, "{row}");
            assert_eq!(driver.policy.manual_disconnect_held(), !resumes, "{row}");
            assert_eq!(
                dials_from_the_clock(&mut driver, &mut requests),
                resumes,
                "{row}"
            );
        }
    }
}

/// The link up and worn, then BlueZ reports the device gone without a reason, and the grace runs.
fn dropped_into_grace() -> (Driver, mpsc::Receiver<Request>) {
    let (mut driver, requests) = listening_driver();
    act(&mut driver, Up);
    driver.step(Event::ChannelOpened);
    for sdu in [
        pods_samples::handshake_ack(),
        pods_samples::features_ack(),
        pods_samples::ear(),
    ] {
        driver.packet(&sdu);
    }
    assert!(driver.hub.state().connected && driver.hub.state().ear.any_in_ear());
    act(&mut driver, Down);
    driver.take(Input::Ended(End::Closed));
    driver.observe(Fact::Monitor(MonitorFact::Registered));
    assert!(matches!(driver.machine.phase(), Phase::Grace { .. }));
    (driver, requests)
}

#[test]
fn another_device_connected_in_the_grace_ends_the_wait_for_a_reason() {
    for (steps, recovers) in [
        ([Reason(Drop), WornAdvert].as_slice(), true),
        (&[UpOfOther, Reason(Drop), WornAdvert], false),
    ] {
        let (mut driver, mut requests) = dropped_into_grace();
        for step in steps {
            act(&mut driver, *step);
        }
        assert_eq!(driver.policy.deadline().is_some(), recovers, "{steps:?}");
        assert_eq!(
            dials_from_the_clock(&mut driver, &mut requests),
            recovers,
            "{steps:?}"
        );
    }
}

#[test]
fn a_stale_held_advert_does_not_arm_a_suspended_retry() {
    for (label, steps) in [
        ("reason before down", [Reason(Drop), Down].as_slice()),
        ("down before reason", &[Down, Reason(Drop)]),
    ] {
        let (mut driver, mut requests) = reconnected_before_a_dial();
        act(&mut driver, Down);
        channel_fails(&mut driver);
        act(&mut driver, WindowPasses);
        act(&mut driver, Up);
        worn_advert(&mut driver, CONNECTED);
        worn_advert(&mut driver, DISCONNECTED);
        for step in steps {
            act(&mut driver, *step);
        }
        channel_fails(&mut driver);
        assert_eq!(driver.policy.deadline(), None, "{label}");
        assert!(!dials_from_the_clock(&mut driver, &mut requests), "{label}");

        // A fresh post-drop advert arms the resumed recovery cleanly.
        act(&mut driver, WornAdvert);
        assert!(driver.policy.deadline().is_some(), "{label} fresh advert");
        assert!(
            dials_from_the_clock(&mut driver, &mut requests),
            "{label} fresh advert"
        );
    }
}
