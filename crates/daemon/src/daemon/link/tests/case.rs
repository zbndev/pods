//! Support tests: the driver fills a blank case from a fresh kept reading, before an advert's nibble and at publish, keeps it on show past the hour, and keeps each reading the pods send.

use pods_core::case_memory::{CaseMemory, TTL_SECS};
use pods_core::link::{Event, SavedKeys};
use pods_core::policy::{Fact, Sighting};
use pods_core::state::State;
use pods_proto::addr::BdAddr;
use pods_proto::battery::{Batteries, Charge};
use pods_proto::keys::{Key, ProximityKeys};
use pods_proto::proximity::AdvertData;
use pods_samples::advert::{HEADER_LEN, Keys, SEALED_LEN, advert_of};
use pods_samples::{IDENTITY_KEY, PAYLOAD_KEY};
use tokio::sync::{mpsc, watch};

use super::super::{Driver, Outlets, REQUEST_QUEUE, queue};
use super::{device, refusing, unread_outlets};
use crate::daemon::case_file::unix_now;
use crate::daemon::hub::Hub;

const KEPT: Charge = Charge {
    level: 83,
    charging: false,
};

/// Our pods worn, the case nibble at 80 percent and not charging.
const NIBBLE_80_HEADER: [u8; HEADER_LEN] = [
    0x07, 0x19, 0x01, 0x27, 0x20, 0x62, 0x88, 0x08, 0x00, 0x00, 0x04,
];
/// The case nibble of 80 percent and charging.
const NIBBLE_80_CHARGING: u8 = 0x48;
/// The case nibble of 90 percent and not charging, in another ten than the kept 83.
const NIBBLE_90: u8 = 0x09;
/// The unknown 15 tenths, an advert with no case field.
const NO_NIBBLE: u8 = 0x0f;
const NIBBLE_AT: usize = 7;
/// Primary 80 charging, secondary 60, and the case unknown, as worn pods seal it.
const NO_CASE_PAYLOAD: [u8; SEALED_LEN] =
    [0x00, 0xd0, 0x3c, 0x7f, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// The same buds with the case at 83 and not charging, as pods in the case seal it.
const EXACT_83_PAYLOAD: [u8; SEALED_LEN] =
    [0x00, 0xd0, 0x3c, 0x53, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const RANDOM: [u8; 3] = [0x40, 0x00, 0x01];
const OTHER_IDENTITY: [u8; 16] = [0x11; 16];

/// A driver nobody runs, holding `kept` as the last case reading.
fn driver(kept: Option<CaseMemory>) -> (Driver, Hub, watch::Receiver<Option<CaseMemory>>) {
    keyed_driver(kept, None)
}

/// A driver nobody runs, holding `kept` and the sample keys bound to `device()` when `keys` is set.
fn keyed_driver(
    kept: Option<CaseMemory>,
    keys: Option<SavedKeys>,
) -> (Driver, Hub, watch::Receiver<Option<CaseMemory>>) {
    let (link, _inputs) = queue();
    let hub = Hub::new(link.clone(), State::default());
    let (requests, _unread) = mpsc::channel(REQUEST_QUEUE);
    let (case, memory) = watch::channel(kept);
    let outlets = Outlets {
        keepalive: watch::channel(None).0,
        case,
        ..unread_outlets()
    };
    let driver = Driver::new(hub.clone(), link, requests, refusing(), outlets, keys);
    (driver, hub, memory)
}

fn seen_at(seen: u64) -> CaseMemory {
    CaseMemory {
        device: device(),
        charge: KEPT,
        seen,
    }
}

fn ours(case: Option<Charge>) -> State {
    State {
        advert_device: Some(device()),
        batteries: Batteries {
            case,
            ..Batteries::default()
        },
        ..State::default()
    }
}

#[test]
fn a_blank_case_takes_a_fresh_kept_reading_of_the_same_device() {
    let now = unix_now();
    let theirs = CaseMemory {
        device: BdAddr::from([0x11; 6]),
        ..seen_at(now)
    };
    let rows = [
        ("fresh", Some(seen_at(now)), Some(KEPT)),
        ("past the hour", Some(seen_at(now - TTL_SECS - 60)), None),
        ("another device", Some(theirs), None),
        ("nothing kept", None, None),
    ];
    for (row, kept, wanted) in rows {
        let (mut driver, hub, _memory) = driver(kept);
        driver.publish(ours(None));
        assert_eq!(hub.state().batteries.case, wanted, "{row}");
    }
}

#[test]
fn only_a_percent_the_pods_send_is_kept() {
    let seen = unix_now() - 60;
    let (mut driver, _hub, memory) = driver(Some(seen_at(seen)));
    driver.publish(ours(None));
    driver.publish(ours(Some(Charge {
        level: 84,
        charging: true,
    })));
    assert!(
        !memory.has_changed().unwrap(),
        "a state with no reading from the pods rewrote the memory"
    );
}

fn sample_keys() -> SavedKeys {
    SavedKeys {
        keys: ProximityKeys {
            identity: Key::from_bytes(IDENTITY_KEY),
            payload: Key::from_bytes(PAYLOAD_KEY),
        },
        device: Some(device()),
    }
}

/// An advert from pods of `identity` with `header` and `payload`.
fn advert(identity: [u8; 16], header: [u8; HEADER_LEN], payload: [u8; SEALED_LEN]) -> Fact {
    let keys = Keys {
        identity,
        payload: PAYLOAD_KEY,
    };
    let advert = advert_of(header, payload, &keys, RANDOM);
    Fact::Advert(Sighting {
        address: advert.address.parse().unwrap(),
        data: AdvertData::Pods(advert.data),
    })
}

/// The worn advert with no decrypted case, from pods of `identity`.
fn nibble_only(identity: [u8; 16]) -> Fact {
    advert(identity, NIBBLE_80_HEADER, NO_CASE_PAYLOAD)
}

#[test]
fn the_first_advert_after_a_restart_keeps_the_exact_case_over_the_nibble() {
    let (mut driver, hub, memory) = keyed_driver(Some(seen_at(unix_now())), Some(sample_keys()));
    driver.observe(nibble_only(IDENTITY_KEY));
    assert_eq!(hub.state().batteries.case, Some(KEPT));
    assert_eq!(memory.borrow().map(|kept| kept.charge), Some(KEPT));
}

#[test]
fn an_advert_from_other_pods_leaves_the_case_blank() {
    let kept = seen_at(unix_now());
    let (mut driver, hub, memory) = keyed_driver(Some(kept), Some(sample_keys()));
    driver.observe(nibble_only(OTHER_IDENTITY));
    assert_eq!(hub.state().batteries.case, None);
    assert_eq!(
        *memory.borrow(),
        Some(kept),
        "another advert forgot the record"
    );
}

/// The advert of worn pods with neither a case nibble nor a decrypted case.
fn no_case_field() -> Fact {
    let mut header = NIBBLE_80_HEADER;
    header[NIBBLE_AT] = NO_NIBBLE;
    advert(IDENTITY_KEY, header, NO_CASE_PAYLOAD)
}

/// The Unix second the driver's stepped clock reads before the hour passes.
const NOW: u64 = 1_000_000_000;

/// A record exactly an hour old restored on show, then the driver's clock stepped one second past the hour.
fn restored_then_past_the_hour() -> (Driver, Hub, watch::Receiver<Option<CaseMemory>>) {
    let kept = seen_at(NOW - TTL_SECS);
    let (mut driver, hub, memory) = keyed_driver(Some(kept), Some(sample_keys()));
    driver.unix_now = || NOW;
    driver.observe(no_case_field());
    assert_eq!(hub.state().batteries.case, Some(KEPT), "within the hour");
    driver.unix_now = || NOW + 1;
    assert!(!kept.fresh(NOW + 1), "the clock is still inside the hour");
    (driver, hub, memory)
}

#[test]
fn a_restored_reading_stays_on_show_past_the_hour_with_no_input() {
    let (mut driver, hub, memory) = restored_then_past_the_hour();
    driver.step(Event::Tick);
    assert_eq!(hub.state().batteries.case, Some(KEPT));
    assert!(
        !memory.has_changed().unwrap(),
        "the restore dated the record"
    );
}

#[test]
fn a_restored_reading_stays_on_show_past_the_hour_after_an_advert_with_no_case() {
    let (mut driver, hub, memory) = restored_then_past_the_hour();
    driver.observe(no_case_field());
    assert_eq!(hub.state().batteries.case, Some(KEPT));
    assert!(
        !memory.has_changed().unwrap(),
        "the restore dated the record"
    );
}

#[test]
fn a_record_past_the_hour_at_the_restore_restores_nothing() {
    let expired = seen_at(unix_now() - TTL_SECS - 1);
    let (mut driver, hub, _memory) = keyed_driver(Some(expired), Some(sample_keys()));
    driver.observe(no_case_field());
    assert_eq!(hub.state().batteries.case, None);
}

#[test]
fn a_relink_past_the_hour_leaves_the_case_blank() {
    let (mut driver, hub, _memory) = restored_then_past_the_hour();
    // A link that comes up again publishes the blank case the machine reset.
    driver.publish(ours(None));
    assert_eq!(hub.state().batteries.case, None);
}

#[test]
fn a_nibble_turning_the_flag_shows_it_and_leaves_the_kept_time() {
    let kept = seen_at(unix_now() - 60);
    let (mut driver, hub, memory) = keyed_driver(Some(kept), Some(sample_keys()));
    let mut header = NIBBLE_80_HEADER;
    header[NIBBLE_AT] = NIBBLE_80_CHARGING;
    driver.observe(advert(IDENTITY_KEY, header, NO_CASE_PAYLOAD));
    let shown = Charge {
        charging: true,
        ..KEPT
    };
    assert_eq!(hub.state().batteries.case, Some(shown));
    assert!(
        !memory.has_changed().unwrap(),
        "the nibble dated the kept reading"
    );
    assert_eq!(*memory.borrow(), Some(kept));
}

#[test]
fn a_nibble_in_another_ten_forgets_the_kept_record() {
    let (mut driver, hub, memory) = keyed_driver(Some(seen_at(unix_now())), Some(sample_keys()));
    let mut header = NIBBLE_80_HEADER;
    header[NIBBLE_AT] = NIBBLE_90;
    driver.observe(advert(IDENTITY_KEY, header, NO_CASE_PAYLOAD));
    let nibble = Charge {
        level: 90,
        charging: false,
    };
    assert_eq!(hub.state().batteries.case, Some(nibble));
    assert_eq!(*memory.borrow(), None, "the ruled out record is still kept");
}

#[test]
fn the_same_reading_from_the_pods_dates_an_expired_memory_again() {
    let before = unix_now();
    let expired = seen_at(before - TTL_SECS - 60);
    let (mut driver, hub, memory) = keyed_driver(Some(expired), Some(sample_keys()));
    driver.observe(advert(IDENTITY_KEY, NIBBLE_80_HEADER, EXACT_83_PAYLOAD));
    assert_eq!(hub.state().batteries.case, Some(KEPT));
    let kept = memory.borrow().unwrap();
    assert_eq!(kept.charge, KEPT);
    assert!(kept.seen >= before, "the memory kept its expired time");
}
