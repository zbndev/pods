//! Support tests: the pure classification under the watcher, whose proof is the end to end suite.

use super::*;

fn address(last: u8) -> BdAddr {
    BdAddr::from([0x02, 0x00, 0x00, 0x00, 0x00, last])
}

fn pods(last: u8, connected: bool) -> Properties {
    Properties {
        address: Some(address(last)),
        kind: Some(Kind::Pods),
        connected: Some(connected),
        paired: Some(true),
        bonded: None,
    }
}

fn device(path: &str, properties: Properties) -> Change {
    Change::Device {
        path: path.to_owned(),
        properties,
    }
}

fn connected(value: bool) -> Properties {
    Properties {
        connected: Some(value),
        ..Properties::default()
    }
}

/// The events as text, since `DeviceEvent` carries addresses that print redacted.
fn named(events: &[DeviceEvent]) -> Vec<String> {
    events
        .iter()
        .map(|event| match event {
            DeviceEvent::Up(device) => format!("up {:?}", device.octets()[5]),
            DeviceEvent::Down(device) => format!("down {:?}", device.octets()[5]),
            DeviceEvent::Gone(device) => format!("gone {:?}", device.octets()[5]),
            DeviceEvent::Lost => "lost".to_owned(),
            DeviceEvent::CallFailed(call) => format!("call failed {:?}", call.action),
            DeviceEvent::DisconnectReason(device, reason) => {
                format!("disconnected {device:?} {reason:?}")
            }
        })
        .collect()
}

const FIRST: &str = "/org/bluez/hci0/dev_02_00_00_00_00_01";
const SECOND_ADAPTER: &str = "/org/bluez/hci1/dev_02_00_00_00_00_01";

#[test]
fn a_device_without_the_uuid_is_not_a_candidate() {
    let mut candidates = Candidates::default();
    let headset = Properties {
        kind: Some(Kind::Other),
        ..pods(1, true)
    };
    assert!(candidates.apply(device(FIRST, headset)).is_empty());
    assert!(!candidates.holds(FIRST));
    assert!(candidates.apply(device(FIRST, connected(false))).is_empty());
    assert!(
        candidates
            .apply(Change::Swept(vec![(FIRST.to_owned(), headset)]))
            .is_empty()
    );
    assert!(!candidates.holds(FIRST));
}

#[test]
fn uuids_arriving_after_connected_make_it_up() {
    let mut candidates = Candidates::default();
    let paired = Properties {
        kind: Some(Kind::Other),
        ..pods(1, true)
    };
    assert!(candidates.apply(device(FIRST, paired)).is_empty());
    assert_eq!(
        named(&candidates.apply(device(FIRST, pods(1, true)))),
        ["up 1"]
    );
    assert!(candidates.apply(device(FIRST, connected(true))).is_empty());
    assert_eq!(
        named(&candidates.apply(device(FIRST, connected(false)))),
        ["down 1"]
    );
}

#[test]
fn a_removed_candidate_is_gone() {
    let mut candidates = Candidates::default();
    assert_eq!(
        named(&candidates.apply(device(FIRST, pods(1, false)))),
        ["down 1"]
    );
    let removed = Change::Removed {
        path: FIRST.to_owned(),
    };
    assert_eq!(named(&candidates.apply(removed.clone())), ["gone 1"]);
    assert!(candidates.apply(removed).is_empty());
}

#[test]
fn a_sweep_that_drops_a_candidate_reports_it_gone() {
    let mut candidates = Candidates::default();
    let second = "/org/bluez/hci0/dev_02_00_00_00_00_02";
    candidates.apply(device(FIRST, pods(1, true)));
    candidates.apply(device(second, pods(2, false)));
    let swept = Change::Swept(vec![(second.to_owned(), pods(2, false))]);
    assert_eq!(named(&candidates.apply(swept)), ["gone 1", "down 2"]);
    assert!(!candidates.holds(FIRST));
}

#[test]
fn a_seventeenth_candidate_is_not_kept() {
    let mut candidates = Candidates::default();
    let paths: Vec<String> = (1..=17)
        .map(|last| format!("/org/bluez/hci0/dev_{last}"))
        .collect();
    for (last, path) in (1..).zip(&paths[..KNOWN_MAX]) {
        assert_eq!(candidates.apply(device(path, pods(last, false))).len(), 1);
    }
    assert!(
        candidates
            .apply(device(&paths[KNOWN_MAX], pods(17, true)))
            .is_empty()
    );
    assert!(!candidates.holds(&paths[KNOWN_MAX]));
    let swept = (1..)
        .zip(&paths)
        .map(|(last, path)| (path.clone(), pods(last, false)));
    assert_eq!(
        candidates.apply(Change::Swept(swept.collect())).len(),
        KNOWN_MAX
    );
}

#[test]
fn an_address_that_does_not_parse_is_skipped() {
    let properties = HashMap::from([
        (
            "Address".to_owned(),
            OwnedVariant::try_from(Variant::from("not an address")).unwrap(),
        ),
        (
            "UUIDs".to_owned(),
            OwnedVariant::try_from(Variant::from(vec![AAP_UUID])).unwrap(),
        ),
        ("Connected".to_owned(), OwnedVariant::from(true)),
    ]);
    let read = Properties::read(&properties);
    assert_eq!(
        read,
        Properties {
            address: None,
            kind: Some(Kind::Pods),
            connected: Some(true),
            paired: None,
            bonded: None,
        }
    );
    let mut candidates = Candidates::default();
    assert!(candidates.apply(device(FIRST, read)).is_empty());
    assert!(!candidates.holds(FIRST));
}

#[test]
fn one_address_under_two_paths_is_down_only_when_neither_is_connected() {
    let mut candidates = Candidates::default();
    assert_eq!(
        named(&candidates.apply(device(FIRST, pods(1, true)))),
        ["up 1"]
    );
    assert!(
        candidates
            .apply(device(SECOND_ADAPTER, pods(1, false)))
            .is_empty()
    );
    assert!(
        candidates
            .apply(device(SECOND_ADAPTER, connected(true)))
            .is_empty()
    );
    assert!(candidates.apply(device(FIRST, connected(false))).is_empty());
    assert_eq!(
        named(&candidates.apply(device(SECOND_ADAPTER, connected(false)))),
        ["down 1"]
    );
    let swept = vec![
        (FIRST.to_owned(), pods(1, false)),
        (SECOND_ADAPTER.to_owned(), pods(1, true)),
    ];
    assert_eq!(named(&candidates.apply(Change::Swept(swept))), ["up 1"]);
    let first = Change::Removed {
        path: FIRST.to_owned(),
    };
    assert!(candidates.apply(first).is_empty());
    let second = Change::Removed {
        path: SECOND_ADAPTER.to_owned(),
    };
    assert_eq!(named(&candidates.apply(second)), ["gone 1"]);
    assert_eq!(named(&candidates.apply(Change::Lost)), ["lost"]);
}

/// Powerbeats Pro, product `0x200B`.
const BEATS: &str = "bluetooth:v004Cp200Bd0001";

fn beats(last: u8, connected: bool) -> Properties {
    Properties {
        kind: Some(Kind::Beats),
        ..pods(last, connected)
    }
}

#[test]
fn only_a_beats_modalias_under_the_uuid_is_beats() {
    for (lists_aap, modalias, expected) in [
        (true, Some(BEATS), Kind::Beats),
        (true, Some("bluetooth:v004Cp201Dd0001"), Kind::Beats),
        (true, Some("bluetooth:v004Cp2027d0000"), Kind::Pods),
        (true, Some("bluetooth:v004Cp20FFd0000"), Kind::Pods),
        (true, Some("bluetooth:v0059p200Bd0001"), Kind::Pods),
        (true, Some("bluetooth:v004Cp200B"), Kind::Pods),
        (true, None, Kind::Pods),
        (false, Some(BEATS), Kind::Other),
        (false, None, Kind::Other),
    ] {
        assert_eq!(
            kind(lists_aap, modalias),
            expected,
            "{lists_aap} {modalias:?}"
        );
    }
}

#[test]
fn the_modalias_is_read_and_another_type_reads_as_absent() {
    let with = |modalias: OwnedVariant| {
        HashMap::from([
            (
                "UUIDs".to_owned(),
                OwnedVariant::try_from(Variant::from(vec![AAP_UUID])).unwrap(),
            ),
            ("Modalias".to_owned(), modalias),
        ])
    };
    let named_beats = with(OwnedVariant::try_from(Variant::from(BEATS)).unwrap());
    assert_eq!(Properties::read(&named_beats).kind, Some(Kind::Beats));
    let wrong_type = with(OwnedVariant::from(7_u32));
    assert_eq!(Properties::read(&wrong_type).kind, Some(Kind::Pods));
    let no_uuids = HashMap::from([(
        "Modalias".to_owned(),
        OwnedVariant::try_from(Variant::from(BEATS)).unwrap(),
    )]);
    assert_eq!(Properties::read(&no_uuids).kind, None);
}

#[test]
fn beats_are_never_a_candidate_and_a_kept_one_that_turns_beats_is_gone() {
    let mut candidates = Candidates::default();
    assert!(candidates.apply(device(FIRST, beats(1, true))).is_empty());
    let swept = vec![(FIRST.to_owned(), beats(1, true))];
    assert!(candidates.apply(Change::Swept(swept)).is_empty());
    assert!(!candidates.holds(FIRST));
    assert_eq!(
        named(&candidates.apply(device(FIRST, pods(1, true)))),
        ["up 1"]
    );
    assert_eq!(
        named(&candidates.apply(device(FIRST, beats(1, true)))),
        ["gone 1"]
    );
}

#[test]
fn only_a_change_that_carries_beats_names_them() {
    assert!(device(FIRST, beats(1, false)).names_beats());
    let swept = vec![
        (FIRST.to_owned(), pods(1, false)),
        (SECOND_ADAPTER.to_owned(), beats(2, false)),
    ];
    assert!(Change::Swept(swept).names_beats());
    assert!(!device(FIRST, pods(1, false)).names_beats());
    assert!(!device(FIRST, connected(true)).names_beats());
    assert!(!Change::Swept(vec![(FIRST.to_owned(), pods(1, true))]).names_beats());
    assert!(
        !Change::Removed {
            path: FIRST.to_owned()
        }
        .names_beats()
    );
    assert!(!Change::Lost.names_beats());
}

#[test]
fn unpaired_or_missing_paired_devices_are_rejected() {
    let mut candidates = Candidates::default();
    for paired in [Some(false), None] {
        let unpaired = Properties {
            paired,
            ..pods(1, true)
        };
        assert!(candidates.apply(device(FIRST, unpaired)).is_empty());
        assert!(!candidates.holds(FIRST));
        assert!(
            candidates
                .apply(Change::Swept(vec![(FIRST.to_owned(), unpaired)]))
                .is_empty()
        );
        assert!(!candidates.holds(FIRST));
    }
}

#[test]
fn non_bonded_devices_are_rejected_while_absent_bonded_is_accepted() {
    let mut candidates = Candidates::default();
    let unbonded = Properties {
        paired: Some(true),
        bonded: Some(false),
        ..pods(1, true)
    };
    assert!(candidates.apply(device(FIRST, unbonded)).is_empty());
    assert!(!candidates.holds(FIRST));
    assert!(
        candidates
            .apply(Change::Swept(vec![(FIRST.to_owned(), unbonded)]))
            .is_empty()
    );
    assert!(!candidates.holds(FIRST));

    // BlueZ <= 5.64 omits Bonded; Paired alone admits the candidate.
    let legacy = Properties {
        paired: Some(true),
        bonded: None,
        ..pods(1, true)
    };
    assert_eq!(named(&candidates.apply(device(FIRST, legacy))), ["up 1"]);
    assert!(candidates.holds(FIRST));

    let bonded = Properties {
        paired: Some(true),
        bonded: Some(true),
        ..pods(1, false)
    };
    assert_eq!(
        named(&candidates.apply(Change::Swept(vec![(FIRST.to_owned(), bonded)]))),
        ["down 1"]
    );
    assert!(candidates.holds(FIRST));
}

#[test]
fn paired_and_bonded_transitions_promote_and_remove_candidates() {
    let mut candidates = Candidates::default();
    let unpaired = Properties {
        paired: Some(false),
        ..pods(1, true)
    };
    assert!(candidates.apply(device(FIRST, unpaired)).is_empty());
    assert_eq!(
        named(&candidates.apply(device(FIRST, pods(1, true)))),
        ["up 1"]
    );
    // Partial signal naming only Connected keeps the already-paired candidate.
    assert_eq!(
        named(&candidates.apply(device(FIRST, connected(false)))),
        ["down 1"]
    );
    let lost_pairing = Properties {
        paired: Some(false),
        ..Properties::default()
    };
    assert_eq!(
        named(&candidates.apply(device(FIRST, lost_pairing))),
        ["gone 1"]
    );
    assert!(!candidates.holds(FIRST));

    // Bonded: false -> true promotes; Bonded: true -> false removes.
    let unbonded = Properties {
        paired: Some(true),
        bonded: Some(false),
        ..pods(1, false)
    };
    assert!(candidates.apply(device(FIRST, unbonded)).is_empty());
    let bonded = Properties {
        paired: Some(true),
        bonded: Some(true),
        ..pods(1, false)
    };
    assert_eq!(named(&candidates.apply(device(FIRST, bonded))), ["down 1"]);
    let lost_bonding = Properties {
        bonded: Some(false),
        ..Properties::default()
    };
    assert_eq!(
        named(&candidates.apply(device(FIRST, lost_bonding))),
        ["gone 1"]
    );
    assert!(!candidates.holds(FIRST));
}

#[test]
fn unpairing_one_adapter_keeps_another_paired_adapter_until_both_drop() {
    let mut candidates = Candidates::default();
    assert_eq!(
        named(&candidates.apply(device(FIRST, pods(1, true)))),
        ["up 1"]
    );
    assert!(
        candidates
            .apply(device(SECOND_ADAPTER, pods(1, false)))
            .is_empty()
    );
    let lost_pairing = Properties {
        paired: Some(false),
        ..Properties::default()
    };
    assert_eq!(
        named(&candidates.apply(device(FIRST, lost_pairing))),
        ["down 1"]
    );
    assert!(!candidates.holds(FIRST));
    assert!(candidates.holds(SECOND_ADAPTER));
    assert_eq!(
        named(&candidates.apply(device(SECOND_ADAPTER, lost_pairing))),
        ["gone 1"]
    );
}

#[test]
fn paired_and_bonded_are_read_and_other_types_read_as_absent() {
    let properties = HashMap::from([
        ("Paired".to_owned(), OwnedVariant::from(true)),
        ("Bonded".to_owned(), OwnedVariant::from(false)),
    ]);
    let read = Properties::read(&properties);
    assert_eq!(read.paired, Some(true));
    assert_eq!(read.bonded, Some(false));

    let wrong = HashMap::from([
        ("Paired".to_owned(), OwnedVariant::from(1_u32)),
        ("Bonded".to_owned(), OwnedVariant::from(0_u32)),
    ]);
    let read = Properties::read(&wrong);
    assert_eq!(read.paired, None);
    assert_eq!(read.bonded, None);
}
