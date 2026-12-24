//! Unexpected drops while worn reconnect with backoff when BlueZ 5.83+ reports a non-local reason.

use std::time::{Duration, Instant};

use pods_core::policy::{WORN_DROP_BACKOFF_MS, WORN_NO_CONNECT_LINE};
use pods_samples::advert::HEADER_LEN;
use pods_trap::Answer;
use rustix::io::Errno;
use zbus::OwnedVariant;

use super::support::advert::{HEADER, PAYLOAD, keyed, ours};
use super::support::bluez::monitor::Advertiser;
use super::support::bluez::{Call, DeviceMethod};
use super::support::rig::{Device, HELD_LADDER, Rig};
use super::support::{HANG_LIMIT, pause, wait_for, wait_within};
use super::tests::{CASE_AT, QUIET, wait_intake};
use super::wear::wear_pods;

const CONNECTION_AT: usize = 10;
const DISCONNECTED: u8 = 0x00;
const OTHER_HOST: u8 = 0x04;
const REASON_REMOTE: &str = "org.bluez.Reason.Remote";
const REASON_LOCAL: &str = "org.bluez.Reason.Local";
const HALF_BACKOFF: Duration = Duration::from_millis(WORN_DROP_BACKOFF_MS[0] / 2);
/// Past the end of the backoff, whose clock starts just before the test's.
const BACKOFF_MARGIN: Duration = Duration::from_millis(250);
/// Past the first wait, and long enough for a call made at its end to show.
const PAST_BACKOFF: Duration = Duration::from_millis(WORN_DROP_BACKOFF_MS[0])
    .saturating_add(BACKOFF_MARGIN)
    .saturating_add(QUIET);
/// The daemon's `DISCONNECT_REASON_WINDOW_MS`.
const REASON_WINDOW: Duration = Duration::from_secs(2);

fn worn_header(connection: u8, case_nibble: u8) -> [u8; HEADER_LEN] {
    let mut header = HEADER;
    header[CONNECTION_AT] = connection;
    header[CASE_AT] = case_nibble;
    header
}

fn connect_calls(rig: &Rig) -> Vec<Call> {
    rig.bluez()
        .calls()
        .into_iter()
        .filter(|call| call.method == DeviceMethod::Connect)
        .collect()
}

/// Refreshes the worn advert halfway through the backoff, which must dial nothing, then past its end.
fn refresh_through_backoff(rig: &Rig, advertiser: &Advertiser) {
    pause(HALF_BACKOFF);
    advertiser.update(&ours(worn_header(DISCONNECTED, 0x05), PAYLOAD).data);
    pause(QUIET);
    assert!(connect_calls(rig).is_empty(), "dialed before the backoff");
    pause(HALF_BACKOFF.saturating_add(BACKOFF_MARGIN));
    advertiser.update(&ours(worn_header(DISCONNECTED, 0x06), PAYLOAD).data);
}

fn linked_worn() -> (Rig, Device) {
    let mut rig = keyed();
    let device = wear_pods(&mut rig);
    rig.start();
    rig.link_up(&device);
    rig.wait_filled();
    (rig, device)
}

fn remote_reason(rig: &Rig, device: &Device) {
    rig.bluez().emit_disconnected(
        &device.path,
        REASON_REMOTE,
        "Connection terminated by remote host",
    );
}

fn connected_false(rig: &Rig, device: &Device) {
    rig.bluez()
        .set(&device.path, "Connected", OwnedVariant::from(false));
}

/// BlueZ can connect the device, but its control channel never opens.
fn refuse_channels(rig: &Rig, device: &Device) {
    rig.answer(
        device,
        Answer::Refuse {
            after: Duration::ZERO,
            errno: Errno::CONNREFUSED,
        },
    );
}

/// Advertises the right bud alone in an ear and waits for the daemon to read it; both were in while linked.
fn advertise_worn(rig: &Rig, connection: u8) -> Advertiser {
    let worn = ours(worn_header(connection, 0x07), PAYLOAD);
    let advertiser = rig.bluez().advertise(&worn.address, &worn.data);
    rig.wait_status("the worn advert after the drop", |status| {
        status["left"]["in_ear"] == false && status["right"]["in_ear"] == true
    });
    advertiser
}

fn wait_connect(rig: &Rig, device: &Device, what: &str) {
    let calls = wait_for(what, || {
        let calls = connect_calls(rig);
        (!calls.is_empty()).then_some(calls)
    });
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].object, device.path.0);
}

fn assert_never_asked(rig: &mut Rig, what: &str) {
    assert!(connect_calls(rig).is_empty(), "{what}: dialed");
    let log = rig.daemon().log();
    assert!(
        !log.lines()
            .any(|line| line.starts_with(WORN_NO_CONNECT_LINE)),
        "{what}: logged a worn-drop retry:\n{log}"
    );
}

/// A confirmed worn drop, then BlueZ connected again while every control channel is refused.
fn reconnected_without_a_channel() -> (Rig, Advertiser) {
    let (rig, device) = linked_worn();
    remote_reason(&rig, &device);
    connected_false(&rig, &device);
    wait_intake(&rig, "listening");
    let advertiser = advertise_worn(&rig, DISCONNECTED);
    refuse_channels(&rig, &device);
    rig.link_up(&device);
    (rig, advertiser)
}

#[test]
fn a_worn_remote_drop_reconnects_after_backoff_without_a_wear_edge() {
    let (rig, device) = linked_worn();
    remote_reason(&rig, &device);
    connected_false(&rig, &device);
    wait_intake(&rig, "listening");

    let advertiser = advertise_worn(&rig, DISCONNECTED);
    refresh_through_backoff(&rig, &advertiser);
    wait_connect(&rig, &device, "BlueZ Connect after worn drop backoff");
    rig.wait_filled();
    rig.finish();
}

#[test]
fn a_worn_remote_drop_handles_disconnected_signal_after_connected_false() {
    let (rig, device) = linked_worn();
    connected_false(&rig, &device);
    remote_reason(&rig, &device);
    wait_intake(&rig, "listening");

    let advertiser = advertise_worn(&rig, DISCONNECTED);
    refresh_through_backoff(&rig, &advertiser);
    wait_connect(&rig, &device, "BlueZ Connect after a late reason");
    rig.wait_filled();
    rig.finish();
}

#[test]
fn a_worn_local_disconnect_still_holds_reconnect() {
    let (rig, device) = linked_worn();
    rig.bluez().emit_disconnected(
        &device.path,
        REASON_LOCAL,
        "Connection terminated by local host",
    );
    connected_false(&rig, &device);
    // A drop reason lifts only a hold still without a reason, so a dial here means `Local` was not taken.
    remote_reason(&rig, &device);
    wait_intake(&rig, "listening");

    let advertiser = advertise_worn(&rig, DISCONNECTED);
    refresh_through_backoff(&rig, &advertiser);
    pause(QUIET);
    assert!(
        connect_calls(&rig).is_empty(),
        "reconnected after local disconnect"
    );
    rig.finish();
}

#[test]
fn a_worn_drop_connected_to_another_host_does_not_reconnect() {
    let (rig, device) = linked_worn();
    remote_reason(&rig, &device);
    connected_false(&rig, &device);
    wait_intake(&rig, "listening");

    let advertiser = advertise_worn(&rig, OTHER_HOST);
    refresh_through_backoff(&rig, &advertiser);
    pause(QUIET);
    assert!(
        connect_calls(&rig).is_empty(),
        "reconnected after another host took the AirPods"
    );
    rig.finish();
}

#[test]
fn a_refused_disconnect_after_a_worn_drop_stops_the_reconnect() {
    let (rig, device) = linked_worn();
    remote_reason(&rig, &device);
    connected_false(&rig, &device);
    wait_intake(&rig, "listening");

    let output = rig.client(&["do", "disconnect"]);
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "The AirPods are not connected.\n"
    );
    let advertiser = advertise_worn(&rig, DISCONNECTED);
    refresh_through_backoff(&rig, &advertiser);
    pause(QUIET);
    assert!(
        connect_calls(&rig).is_empty(),
        "reconnected after the user asked to disconnect"
    );
    rig.finish();
}

#[test]
fn a_worn_remote_drop_reconnects_when_advert_bytes_never_change() {
    let (rig, device) = linked_worn();
    remote_reason(&rig, &device);
    connected_false(&rig, &device);
    wait_intake(&rig, "listening");

    let _advertiser = advertise_worn(&rig, DISCONNECTED);
    assert!(connect_calls(&rig).is_empty(), "dialed before backoff");

    // Identical bytes repeated with no change; the clock must wake and dial once the backoff elapses.
    wait_connect(&rig, &device, "BlueZ Connect with unchanged bytes");
    rig.wait_filled();
    rig.finish();
}

#[test]
fn removing_the_device_during_backoff_cancels_the_clock_retry() {
    let (mut rig, device) = linked_worn();
    remote_reason(&rig, &device);
    connected_false(&rig, &device);
    wait_intake(&rig, "listening");

    let _advertiser = advertise_worn(&rig, DISCONNECTED);

    // Unpairing or removing the AirPods must stop the clock timer rather than waking every backoff.
    rig.bluez().remove(&device.path);
    pause(PAST_BACKOFF);
    assert_never_asked(&mut rig, "the device was removed");
    rig.finish();
}

#[test]
fn a_reason_after_the_only_advert_still_reconnects_from_the_clock() {
    let (rig, device) = linked_worn();
    let dropped = Instant::now();
    connected_false(&rig, &device);
    wait_intake(&rig, "listening");
    let _advertiser = advertise_worn(&rig, DISCONNECTED);
    remote_reason(&rig, &device);
    assert!(
        dropped.elapsed() < REASON_WINDOW,
        "the reason came too late to be paired with the drop"
    );
    wait_connect(&rig, &device, "BlueZ Connect from the clock");
    rig.wait_filled();
    rig.finish();
}

#[test]
fn a_connected_device_without_a_channel_stops_the_clock_retry() {
    let (mut rig, _advertiser) = reconnected_without_a_channel();
    rig.wait_entered("backoff", 1);
    pause(PAST_BACKOFF);
    assert_never_asked(&mut rig, "the held ladder has the link");
    rig.finish();
}

#[test]
#[ignore = "waits for the full held retry ladder"]
fn a_parked_device_never_wakes_the_clock_retry() {
    let (mut rig, _advertiser) = reconnected_without_a_channel();
    let within = HELD_LADDER
        .iter()
        .sum::<Duration>()
        .saturating_add(HANG_LIMIT);
    wait_within("the link to park", within, || {
        (rig.entered("parked") > 0).then_some(())
    });
    pause(PAST_BACKOFF.saturating_mul(2));
    assert_never_asked(&mut rig, "the link is parked");
    rig.finish();
}

#[test]
#[ignore = "waits for the second backoff"]
fn a_dial_that_opens_no_channel_is_followed_by_the_next_one() {
    let second_wait = Duration::from_millis(WORN_DROP_BACKOFF_MS[1]);
    let (mut rig, device) = linked_worn();
    remote_reason(&rig, &device);
    connected_false(&rig, &device);
    wait_intake(&rig, "listening");
    let _advertiser = advertise_worn(&rig, DISCONNECTED);
    refuse_channels(&rig, &device);
    wait_connect(&rig, &device, "the first BlueZ Connect");
    rig.wait_entered("backoff", 1);

    // BlueZ alone was back, and the advert bytes never change again.
    let dropped = Instant::now();
    remote_reason(&rig, &device);
    connected_false(&rig, &device);
    rig.accept(&device);
    wait_within(
        "the second BlueZ Connect",
        second_wait.saturating_add(HANG_LIMIT),
        || (connect_calls(&rig).len() == 2).then_some(()),
    );
    assert!(dropped.elapsed() >= second_wait, "dialed before the wait");
    rig.wait_filled();
    rig.finish();
}
