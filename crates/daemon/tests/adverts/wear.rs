//! Connect-when-worn through the daemon and fake BlueZ.

use std::fmt::Write as _;
use std::fs;
use std::time::Duration;

use pods_fake::{Fault, Profile};
use pods_samples::advert::{Advert, HEADER_LEN};
use pods_samples::{Placed, ear, features_ack, handshake_ack};
use zbus::OwnedVariant;

use super::support::advert::{HEADER, PAYLOAD, keyed, ours};
use super::support::bluez::monitor::{Advertiser, registration};
use super::support::bluez::{Call, DeviceMethod};
use super::support::rig::{Device, Rig, connected, total};
use super::support::sleep::logged;
use super::support::{HANG_LIMIT, Proto1, do_request, outcome, pause, wait_for, wait_within};
use super::tests::{
    CASE_AT, LOW_CASE_HEADER, LOW_CASE_PAYLOAD, QUIET, filled, picked, wait_intake,
};

const BOTH_OUT_HEADER: [u8; HEADER_LEN] = [
    0x07, 0x19, 0x01, 0x27, 0x20, 0x20, 0x88, 0x47, 0x00, 0x00, 0x04,
];
const IN_CASE_HEADER: [u8; HEADER_LEN] = [
    0x07, 0x19, 0x01, 0x27, 0x20, 0x60, 0x88, 0x47, 0x08, 0x00, 0x04,
];
const CONNECTION_AT: usize = 10;
/// The daemon's 30 s `CALL_TIMEOUT_MS`, past which a call BlueZ never answers fails.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

#[test]
fn a_wear_edge_connects_the_paired_device_through_bluez() {
    let mut rig = keyed();
    let device = wear_pods(&mut rig);
    rig.start();
    wait_intake(&rig, "listening");
    let advert = ours(disconnected_worn_header(), PAYLOAD);
    let advertiser = rig.bluez().advertise(&advert.address, &advert.data);
    rig.wait_status("the advert in the status", |status| {
        picked(status) == filled()
    });
    rig.no_dial_for(QUIET);
    assert_eq!(rig.bluez().calls(), registration(rig.adapter()));
    advertiser.update(&ours(BOTH_OUT_HEADER, PAYLOAD).data);
    rig.wait_status("both buds out of ear", |status| {
        status["right"]["in_ear"] == false
    });
    advertiser.update(&advert.data);
    let connect = wait_for("BlueZ Connect after the wear edge", || wear_call(&rig));
    assert_eq!(connect.object, device.path.0);
    rig.wait_filled();
    assert_eq!(logged(&mut rig, "link: connect when worn"), 1);
    rig.finish();
}

#[test]
fn wear_does_not_connect_a_different_paired_device_after_restart() {
    let mut rig = Rig::new();
    rig.bluez().add_monitor_manager(rig.adapter());
    let first = rig.add_pods(Profile {
        keys: Some((pods_samples::IDENTITY_KEY, pods_samples::PAYLOAD_KEY)),
        ..Profile::default()
    });
    let _second = rig.add_pods(Profile::default());
    rig.start();
    rig.link_up(&first);
    rig.wait_filled();
    let bound = format!("\"device\":\"{}\"", hex(&first.address.octets()));
    wait_for("the first pair's keys bound to it", || {
        let text = fs::read_to_string(rig.session().keys_file()).ok()?;
        text.contains(&bound).then_some(())
    });
    assert!(rig.stop(HANG_LIMIT).success());
    rig.bluez().remove(&first.path);
    rig.start();
    wait_intake(&rig, "listening");

    let out = marked_out();
    let advertiser = rig.bluez().advertise(&out.address, &out.data);
    rig.wait_status("the first pair's out-of-ear advert", |status| {
        status["case"]["level"] == 10
    });
    advertiser.update(&ours(disconnected_worn_header(), PAYLOAD).data);
    rig.wait_status("the first pair's worn advert", |status| {
        status["right"]["in_ear"] == true
    });
    pause(QUIET);
    assert!(
        wear_call(&rig).is_none(),
        "wear must not connect a different paired device"
    );
    assert_eq!(
        logged(
            &mut rig,
            "link: worn, no connect: the link is busy or BlueZ does not know the device"
        ),
        1
    );
    assert!(rig.stop(HANG_LIMIT).success());
    rig.finish();
}

#[test]
fn a_wear_edge_connects_the_keyed_device_with_a_second_pair_paired() {
    let mut rig = keyed();
    let device = wear_pods(&mut rig);
    let _second = rig.add_pods(Profile::default());
    rig.start();
    wait_intake(&rig, "listening");
    let out = marked_out();
    let advertiser = rig.bluez().advertise(&out.address, &out.data);
    rig.wait_status("the out-of-ear advert", |status| {
        picked(status)["case"]["level"] == 10
    });
    advertiser.update(&ours(disconnected_worn_header(), PAYLOAD).data);
    let connect = wait_for(
        "BlueZ Connect to the keyed pair after the wear edge",
        || wear_call(&rig),
    );
    assert_eq!(connect.object, device.path.0);
    rig.finish();
}

#[test]
fn legacy_keys_read_adverts_without_connecting() {
    let mut rig = keyed();
    let _device = rig.add_pods(Profile::default());
    rig.start();
    wait_intake(&rig, "listening");

    let out = marked_out();
    let advertiser = rig.bluez().advertise(&out.address, &out.data);
    rig.wait_status("the legacy keys resolve an out-of-ear advert", |status| {
        status["case"]["level"] == 10
    });
    advertiser.update(&ours(disconnected_worn_header(), PAYLOAD).data);
    rig.wait_status("the legacy keys resolve a worn advert", |status| {
        status["right"]["in_ear"] == true
    });
    pause(QUIET);
    assert!(
        wear_call(&rig).is_none(),
        "legacy keys have no saved device"
    );
    rig.finish();
}

fn disconnected_worn_header() -> [u8; HEADER_LEN] {
    let mut header = HEADER;
    header[CONNECTION_AT] = 0x00;
    header
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::new();
    for byte in bytes {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

fn wear_call(rig: &Rig) -> Option<Call> {
    rig.bluez()
        .calls()
        .into_iter()
        .find(|call| call.method == DeviceMethod::Connect)
}

#[test]
fn a_wear_edge_does_not_connect_an_unpaired_device() {
    let mut rig = keyed();
    let device = wear_pods(&mut rig);
    rig.bluez()
        .set(&device.path, "Paired", OwnedVariant::from(false));
    rig.start();
    wait_intake(&rig, "listening");
    let out = ours(BOTH_OUT_HEADER, PAYLOAD);
    let advertiser = rig.bluez().advertise(&out.address, &out.data);
    rig.wait_status("both buds out of ear", |status| {
        status["right"]["available"] == true && status["right"]["in_ear"] == false
    });
    advertiser.update(&ours(disconnected_worn_header(), PAYLOAD).data);
    rig.wait_logged("link: worn, no connect: the link is busy or BlueZ does not know the device");
    pause(QUIET);
    assert!(wear_call(&rig).is_none());
    assert_eq!(logged(&mut rig, "link: connect when worn"), 0);
    // A busy link shares the log line above; only an unknown device answers `no_device`.
    let mut client = Proto1::connect(rig.session());
    assert_eq!(outcome(&client.ask(&do_request(1, "connect"))), "no_device");
    assert!(wear_call(&rig).is_none());
    rig.finish();
}

#[test]
fn a_wear_edge_blocks_connect_when_pairing_drops_before_call() {
    let mut rig = keyed();
    let device = wear_pods(&mut rig);
    rig.start();
    wait_intake(&rig, "listening");
    let out = ours(BOTH_OUT_HEADER, PAYLOAD);
    let advertiser = rig.bluez().advertise(&out.address, &out.data);
    rig.wait_status("both buds out of ear", |status| {
        status["right"]["available"] == true && status["right"]["in_ear"] == false
    });
    rig.bluez()
        .set_silent(&device.path, "Paired", &OwnedVariant::from(false));
    advertiser.update(&ours(disconnected_worn_header(), PAYLOAD).data);
    rig.wait_logged("bluez: Connect failed: BlueZ did not confirm pairing");
    pause(QUIET);
    assert_eq!(
        logged(
            &mut rig,
            "bluez: Connect failed: BlueZ did not confirm pairing"
        ),
        1
    );
    assert!(wear_call(&rig).is_none());
    assert_eq!(logged(&mut rig, "link: connect when worn"), 0);
    rig.finish();
}

#[test]
fn a_wear_edge_blocks_connect_when_bonding_drops_before_call() {
    let mut rig = keyed();
    let device = wear_pods(&mut rig);
    rig.start();
    wait_intake(&rig, "listening");
    let out = ours(BOTH_OUT_HEADER, PAYLOAD);
    let advertiser = rig.bluez().advertise(&out.address, &out.data);
    rig.wait_status("both buds out of ear", |status| {
        status["right"]["available"] == true && status["right"]["in_ear"] == false
    });
    rig.bluez()
        .set_silent(&device.path, "Bonded", &OwnedVariant::from(false));
    advertiser.update(&ours(disconnected_worn_header(), PAYLOAD).data);
    rig.wait_logged("bluez: Connect failed: BlueZ did not confirm bonding");
    pause(QUIET);
    assert_eq!(
        logged(
            &mut rig,
            "bluez: Connect failed: BlueZ did not confirm bonding"
        ),
        1
    );
    assert!(wear_call(&rig).is_none());
    assert_eq!(logged(&mut rig, "link: connect when worn"), 0);
    rig.finish();
}

// Keep the pairing-read tests under their wear suite names.
include!("pairing_reads.rs");

#[test]
fn disconnect_sources_hold_auto_connect_until_the_case() {
    use DisconnectSource::{BluezFirst, ChannelFirst, Command};
    #[derive(Clone, Copy, Debug)]
    enum DisconnectSource {
        Command,
        BluezFirst,
        ChannelFirst,
    }

    for source in [Command, BluezFirst, ChannelFirst] {
        let mut rig = keyed();
        let device = wear_pods(&mut rig);
        rig.start();
        rig.link_up(&device);
        rig.wait_filled();
        assert!(rig.status()["left"]["in_ear"] == true || rig.status()["right"]["in_ear"] == true);
        if matches!(source, Command) {
            rig.disconnect();
        } else {
            if matches!(source, ChannelFirst) {
                rig.close_channel(&device);
                rig.wait_logged("link: up to backoff");
            }
            rig.bluez()
                .set(&device.path, "Connected", OwnedVariant::from(false));
            if matches!(source, ChannelFirst) {
                rig.wait_logged("link: backoff to grace");
            }
        }
        wait_intake(&rig, "listening");
        let out = ours(BOTH_OUT_HEADER, PAYLOAD);
        let advertiser = rig.bluez().advertise(&out.address, &out.data);
        rig.wait_status("the out-of-ear advert", |status| {
            picked(status)["case"]["level"] == 70 && status["right"]["in_ear"] == false
        });
        let worn = ours(disconnected_worn_header(), PAYLOAD);
        advertiser.update(&worn.data);
        rig.wait_status("the worn advert", |status| {
            status["right"]["in_ear"] == true
        });
        if matches!(source, ChannelFirst) {
            pause(QUIET);
        } else {
            rig.no_dial_for(QUIET);
        }
        assert!(
            wear_call(&rig).is_none(),
            "{source:?} disconnect must hold the wear edge"
        );
        advertiser.update(&ours(IN_CASE_HEADER, PAYLOAD).data);
        rig.wait_status("the case advert", |status| status["lid_state"] == 1);
        advertiser.update(&worn.data);
        wait_for("the wear edge after the case", || wear_call(&rig));
        rig.finish();
    }
}

#[test]
fn a_disconnect_during_the_handshake_holds_auto_connect_until_the_case() {
    let mut rig = keyed();
    let device = in_the_handshake(&mut rig);
    // BlueZ reports the requested drop only after the features acknowledgement.
    hold_disconnect(&rig, &device);
    device.pods.send(&features_ack());
    rig.wait_logged("link: features to up");
    rig.link_down(&device);
    rig.wait_entered("idle", 1);
    let (advertiser, worn) = out_then_worn(&rig);
    assert_eq!(
        total(&rig.status(), "connect_calls_total"),
        0,
        "a disconnect during the handshake must hold the wear edge"
    );
    advertiser.update(&ours(IN_CASE_HEADER, PAYLOAD).data);
    rig.wait_status("the case advert", |status| status["lid_state"] == 1);
    advertiser.update(&worn.data);
    wait_for("the wear edge after the case", || wear_call(&rig));
    rig.finish();
}

#[test]
fn a_disconnect_that_fails_before_the_handshake_ends_holds_nothing() {
    let mut rig = keyed();
    let device = in_the_handshake(&mut rig);
    rig.bluez().fail_calls(true);
    take_disconnect(&rig);
    rig.wait_status("the failed disconnect counted", |status| {
        total(status, "disconnect_failures_total") == 1
    });
    rig.bluez().fail_calls(false);
    device.pods.send(&features_ack());
    rig.wait_logged("link: features to up");
    rig.link_down(&device);
    rig.wait_entered("grace", 1);
    let _advertiser = out_then_worn(&rig);
    wait_for("the wear edge after a failed disconnect", || {
        wear_call(&rig)
    });
    rig.finish();
}

#[test]
#[ignore = "half a minute at real time; the slow job runs it"]
fn a_disconnect_that_fails_after_the_handshake_holds_until_the_case() {
    let mut rig = keyed();
    let device = in_the_handshake(&mut rig);
    hold_disconnect(&rig, &device);
    device.pods.send(&features_ack());
    rig.wait_logged("link: features to up");
    let failed = wait_within(
        "the held disconnect counted as failed",
        CALL_TIMEOUT.saturating_add(HANG_LIMIT),
        || {
            let status = rig.status();
            (total(&status, "disconnect_failures_total") == 1).then_some(status)
        },
    );
    assert!(connected(&failed), "the link stays up after the failure");
    rig.link_down(&device);
    rig.wait_entered("grace", 1);
    let (advertiser, worn) = out_then_worn(&rig);
    assert_eq!(
        total(&rig.status(), "connect_calls_total"),
        0,
        "a failed disconnect holds as one that fails while up"
    );
    advertiser.update(&ours(IN_CASE_HEADER, PAYLOAD).data);
    rig.wait_status("the case advert", |status| status["lid_state"] == 1);
    advertiser.update(&worn.data);
    wait_for("the wear edge after the case", || wear_call(&rig));
    rig.finish();
}

#[test]
fn a_case_advert_during_the_handshake_releases_the_disconnect_hold() {
    let mut rig = keyed();
    let device = in_the_handshake(&mut rig);
    hold_disconnect(&rig, &device);
    let case = ours(IN_CASE_HEADER, PAYLOAD);
    let advertiser = rig.bluez().advertise(&case.address, &case.data);
    rig.wait_status("the case advert", |status| status["lid_state"] == 1);
    advertiser.lose();
    device.pods.send(&features_ack());
    rig.wait_logged("link: features to up");
    rig.link_down(&device);
    rig.wait_entered("idle", 1);
    let _advertiser = out_then_worn(&rig);
    wait_for("the wear edge after the case released the hold", || {
        wear_call(&rig)
    });
    rig.finish();
}

#[test]
fn ten_seconds_out_before_the_link_comes_back_release_the_disconnect_hold() {
    /// Past core's 10 s `MANUAL_HOLD_CLEAR_MS`, so the out-of-ear time clears the hold.
    const PAST_HOLD: Duration = Duration::from_secs(11);

    let mut rig = keyed();
    let device = wear_pods(&mut rig);
    rig.start();
    rig.link_up(&device);
    rig.wait_filled();
    hold_disconnect(&rig, &device);
    // With the disconnect pending, a closed channel waits in backoff and adverts are read.
    rig.close_channel(&device);
    rig.accept(&device);
    wait_intake(&rig, "listening");
    let out = marked_out();
    let advertiser = rig.bluez().advertise(&out.address, &out.data);
    rig.wait_status("the out-of-ear advert", |status| {
        status["case"]["level"] == 10
    });
    pause(PAST_HOLD);
    advertiser.update(&ours(BOTH_OUT_HEADER, PAYLOAD).data);
    rig.wait_status("the out-of-ear advert past the hold", |status| {
        picked(status)["case"]["level"] == 70
    });
    advertiser.lose();
    let output = rig.client(&["do", "connect"]);
    assert!(output.status.success(), "do connect: {output:?}");
    rig.wait_filled();
    rig.link_down(&device);
    rig.wait_entered("idle", 1);
    let _advertiser = out_then_worn(&rig);
    wait_for("the wear edge after ten seconds out", || wear_call(&rig));
    rig.finish();
}

#[test]
fn a_desktop_disconnect_of_worn_pods_during_the_handshake_holds_the_keyed_pair() {
    for channel_first in [false, true] {
        let mut rig = keyed();
        let (first, keyed_pair) = two_pairs_in_the_handshake(&mut rig);
        first.pods.send(&ear());
        rig.wait_status("the first pair's worn report", |status| {
            status["right"]["in_ear"] == true
        });
        if channel_first {
            rig.hang_up_channel(&first);
            rig.wait_logged("link: features to backoff");
        }
        rig.bluez()
            .set(&first.path, "Connected", OwnedVariant::from(false));
        rig.wait_entered("idle", 1);
        let (advertiser, worn) = out_then_worn(&rig);
        assert_eq!(
            total(&rig.status(), "connect_calls_total"),
            0,
            "channel first {channel_first}: dropping worn pods from the desktop must hold the wear edge"
        );
        advertiser.update(&ours(IN_CASE_HEADER, PAYLOAD).data);
        rig.wait_status("the case advert", |status| status["lid_state"] == 1);
        advertiser.update(&worn.data);
        let connect = wait_for("the wear edge after the case", || wear_call(&rig));
        assert_eq!(connect.object, keyed_pair.path.0);
        rig.finish();
    }
}

#[test]
fn a_disconnect_during_the_handshake_holds_the_keyed_pair_until_its_case() {
    let mut rig = keyed();
    let (first, keyed_pair) = two_pairs_in_the_handshake(&mut rig);
    // BlueZ reports the requested drop only after the features acknowledgement.
    hold_disconnect(&rig, &first);
    first.pods.send(&features_ack());
    rig.wait_logged("link: features to up");
    rig.link_down(&first);
    rig.wait_entered("idle", 1);
    let (advertiser, worn) = out_then_worn(&rig);
    assert_eq!(
        total(&rig.status(), "connect_calls_total"),
        0,
        "a disconnect during the handshake must hold the keyed pair's wear edge"
    );
    advertiser.update(&ours(IN_CASE_HEADER, PAYLOAD).data);
    rig.wait_status("the case advert", |status| status["lid_state"] == 1);
    advertiser.update(&worn.data);
    let connect = wait_for("the wear edge after the case", || wear_call(&rig));
    assert_eq!(connect.object, keyed_pair.path.0);
    rig.finish();
}

/// Pods without keys linked and left waiting for the features acknowledgement, and a second pair the keys name.
fn two_pairs_in_the_handshake(rig: &mut Rig) -> (Device, Device) {
    let first = rig.add_pods(Profile::default());
    first.pods.fault(Fault::NeverAcknowledge);
    let keyed_pair = wear_pods(rig);
    rig.start();
    wait_intake(rig, "listening");
    rig.link_up(&first);
    rig.wait_logged("link: opening to handshake");
    first.pods.send(&handshake_ack());
    rig.wait_logged("link: handshake to features");
    (first, keyed_pair)
}

/// Keyed pods that answer nothing on their own, linked and left waiting for the features acknowledgement.
fn in_the_handshake(rig: &mut Rig) -> Device {
    let device = wear_pods(rig);
    device.pods.fault(Fault::NeverAcknowledge);
    rig.start();
    wait_intake(rig, "listening");
    rig.link_up(&device);
    rig.wait_logged("link: opening to handshake");
    device.pods.send(&handshake_ack());
    rig.wait_logged("link: handshake to features");
    device
}

fn take_disconnect(rig: &Rig) {
    let output = rig.client(&["do", "disconnect"]);
    assert!(output.status.success(), "do disconnect: {output:?}");
}

/// Takes `do disconnect` with fake BlueZ holding its reply until the call has reached it, so the test drops the link itself.
fn hold_disconnect(rig: &Rig, device: &Device) {
    rig.bluez().hold_replies(true);
    take_disconnect(rig);
    let held = device.call(DeviceMethod::Disconnect);
    wait_for("the held disconnect at the fake BlueZ", || {
        rig.bluez().calls().contains(&held).then_some(())
    });
    rig.bluez().hold_replies(false);
}

/// Reads a new out-of-ear advert, then the worn one.
fn out_then_worn(rig: &Rig) -> (Advertiser, Advert) {
    wait_intake(rig, "listening");
    let out = ours(BOTH_OUT_HEADER, PAYLOAD);
    let advertiser = rig.bluez().advertise(&out.address, &out.data);
    rig.wait_status("the out-of-ear advert", |status| {
        picked(status)["case"]["level"] == 70 && status["right"]["in_ear"] == false
    });
    let worn = ours(disconnected_worn_header(), PAYLOAD);
    advertiser.update(&worn.data);
    rig.wait_status("the worn advert", |status| {
        status["right"]["in_ear"] == true
    });
    (advertiser, worn)
}

/// Both buds out with the case at 10 percent, a level the linked pods never report.
fn marked_out() -> Advert {
    let mut header = BOTH_OUT_HEADER;
    header[CASE_AT] = LOW_CASE_HEADER[CASE_AT];
    ours(header, LOW_CASE_PAYLOAD)
}

pub(super) fn wear_pods(rig: &mut Rig) -> Device {
    let device = rig.add_pods(Profile::default());
    rig.session().store_sample_keys(Some(device.address));
    device
}

fn unworn_link(rig: &mut Rig) -> Device {
    let device = wear_pods(rig);
    rig.start();
    rig.link_up(&device);
    rig.wait_filled();
    device.pods.set_ear(Placed::OutOfEar, Placed::OutOfEar);
    rig.wait_status("both buds out", |status| {
        status["left"]["in_ear"] == false && status["right"]["in_ear"] == false
    });
    device
}

fn connects(rig: &Rig) -> usize {
    rig.bluez()
        .calls()
        .into_iter()
        .filter(|call| call.method == DeviceMethod::Connect)
        .count()
}

#[test]
fn an_unworn_disconnect_holds_only_from_the_command() {
    for from_command in [true, false] {
        let mut rig = keyed();
        let device = unworn_link(&mut rig);
        if from_command {
            rig.disconnect();
        } else {
            rig.bluez()
                .set(&device.path, "Connected", OwnedVariant::from(false));
        }
        wait_intake(&rig, "listening");
        let out = marked_out();
        let advertiser = rig.bluez().advertise(&out.address, &out.data);
        rig.wait_status("the out-of-ear advert", |status| {
            picked(status)["case"]["level"] == 10
        });
        advertiser.update(&ours(disconnected_worn_header(), PAYLOAD).data);
        if from_command {
            rig.wait_status("the worn advert", |status| {
                status["right"]["in_ear"] == true
            });
            rig.no_dial_for(QUIET);
            assert!(wear_call(&rig).is_none(), "the command holds");
        } else {
            wait_for("the wear edge after an unworn drop", || wear_call(&rig));
        }
        rig.finish();
    }
}

#[test]
fn a_monitor_release_keeps_the_manual_disconnect_hold() {
    /// Past core's 10 s `MANUAL_HOLD_CLEAR_MS`, so a kept out-of-ear time would clear the hold.
    const PAST_HOLD: Duration = Duration::from_secs(11);

    let mut rig = keyed();
    let _device = unworn_link(&mut rig);
    rig.disconnect();
    wait_intake(&rig, "listening");
    let out = marked_out();
    let advertiser = rig.bluez().advertise(&out.address, &out.data);
    rig.wait_status("the out-of-ear advert", |status| {
        status["case"]["level"] == 10
    });

    rig.bluez().stall_monitor_registration(true);
    rig.bluez().release_monitors();
    rig.bluez().wait_monitors(0, HANG_LIMIT);
    pause(PAST_HOLD);
    rig.bluez().stall_monitor_registration(false);
    rig.bluez().wait_monitors(1, HANG_LIMIT);
    wait_intake(&rig, "listening");

    let worn = ours(disconnected_worn_header(), PAYLOAD);
    advertiser.update(&worn.data);
    wait_for("the worn advert or a Connect after release", || {
        (rig.status()["right"]["in_ear"] == true || wear_call(&rig).is_some()).then_some(())
    });
    pause(QUIET);
    assert!(
        wear_call(&rig).is_none(),
        "the monitor gap released the hold"
    );

    advertiser.update(&out.data);
    rig.wait_status("the next out-of-ear advert", |status| {
        status["right"]["in_ear"] == false
    });
    advertiser.update(&worn.data);
    rig.wait_status("the next worn advert", |status| {
        status["right"]["in_ear"] == true
    });
    pause(QUIET);
    assert!(
        wear_call(&rig).is_none(),
        "the first worn advert released the hold"
    );

    advertiser.update(&ours(IN_CASE_HEADER, PAYLOAD).data);
    rig.wait_status("the case advert", |status| status["lid_state"] == 1);
    advertiser.update(&worn.data);
    wait_for("the wear edge after the case", || wear_call(&rig));
    rig.finish();
}

#[test]
fn a_second_wear_edge_inside_the_cooldown_does_not_connect() {
    let mut rig = keyed();
    let device = wear_pods(&mut rig);
    rig.start();
    wait_intake(&rig, "listening");
    let out = marked_out();
    let advertiser = rig.bluez().advertise(&out.address, &out.data);
    rig.wait_status("the out-of-ear advert", |status| {
        picked(status)["case"]["level"] == 10
    });
    let worn = ours(disconnected_worn_header(), PAYLOAD);
    advertiser.update(&worn.data);
    wait_for("the first wear edge", || wear_call(&rig));
    rig.wait_filled();
    drop(advertiser);
    device.pods.set_ear(Placed::OutOfEar, Placed::OutOfEar);
    rig.wait_status("both buds out", |status| {
        status["left"]["in_ear"] == false && status["right"]["in_ear"] == false
    });
    rig.bluez()
        .set(&device.path, "Connected", OwnedVariant::from(false));
    wait_intake(&rig, "listening");
    let advertiser = rig.bluez().advertise(&out.address, &out.data);
    rig.wait_status("the second out-of-ear advert", |status| {
        picked(status)["case"]["level"] == 10
    });
    advertiser.update(&worn.data);
    wait_for("the second worn advert or a second Connect", || {
        (rig.status()["right"]["in_ear"] == true || connects(&rig) > 1).then_some(())
    });
    rig.no_dial_for(QUIET);
    assert_eq!(connects(&rig), 1, "the second edge is inside the cooldown");
    assert_eq!(logged(&mut rig, "link: worn, no connect: cooldown"), 1);
    rig.finish();
}
