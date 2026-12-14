//! A worn set whose link is up with no card in the audio server is asked to connect once, after a grace.

use std::rc::Rc;
use std::time::{Duration, Instant};

use pods_fake::Profile;
use pods_samples::Placed::{InCase, InEar};
use zbus::OwnedVariant;

use crate::support::audio::wire::card_named;
use crate::support::audio::{Asked, FakeAudio, FakeProfile};
use crate::support::bluez::DeviceMethod;
use crate::support::rig::{Device, Rig, assert_gap};
use crate::support::uplink::keep_off;
use crate::support::{HANG_LIMIT, pause, wait_for, wait_within};

/// The daemon's `AUDIO_ASK_GRACE_MS`: how long the card must stay missing before the ask.
const AUDIO_ASK_GRACE: Duration = Duration::from_secs(8);

/// The handshake and the first card read before the grace starts, with room for a loaded host.
const ASK_SLACK: Duration = Duration::from_secs(3);

/// Past the latest moment an ask could still come.
const PAST_GRACE: Duration = AUDIO_ASK_GRACE.saturating_add(ASK_SLACK);

const ASK_LINE: &str = "link: connect for audio";

const A2DP: FakeProfile = FakeProfile {
    name: "a2dp-sink",
    available: true,
    sinks: 1,
    sources: 0,
};

const HEADSET: FakeProfile = FakeProfile {
    name: "headset-head-unit",
    available: true,
    sinks: 1,
    sources: 1,
};

/// The daemon with the fake audio server, no card in it, and pods placed as `profile` says, not linked yet.
fn rig_without_card(profile: Profile) -> (Rig, Device, Rc<FakeAudio>) {
    let mut rig = Rig::new();
    // The microphone stays off so no uplink or profile write joins the calls these tests count.
    keep_off(rig.session());
    let audio = rig.start_audio();
    let device = rig.add_pods(profile);
    rig.start();
    (rig, device, audio)
}

/// BlueZ reports the pods connected without a call from the daemon; gives when, once the state is filled.
fn link(rig: &Rig, device: &Device) -> Instant {
    let linked = Instant::now();
    rig.link_up(device);
    rig.wait_filled();
    linked
}

fn connects(rig: &Rig, device: &Device) -> usize {
    let connect = device.call(DeviceMethod::Connect);
    let calls = rig.bluez().calls();
    calls.iter().filter(|call| **call == connect).count()
}

/// Waits for the `count`th `Connect` on any device and gives when it reached the fake.
fn wait_connect(rig: &Rig, count: usize, within: Duration) -> Instant {
    wait_within(&format!("Connect number {count}"), within, || {
        rig.bluez()
            .call_times(&DeviceMethod::Connect)
            .get(count.saturating_sub(1))
            .copied()
    })
}

/// Waits for the first card read and for the driver to apply the card fact it told, which goes out before the client list read.
fn wait_card_read(rig: &Rig, audio: &FakeAudio) {
    wait_for("the client list read after the first card read", || {
        audio.requests().contains(&Asked::ClientList).then_some(())
    });
    rig.wait_queued_inputs_applied();
}

fn asks_logged(rig: &mut Rig) -> usize {
    let log = rig.daemon().log();
    log.lines().filter(|line| *line == ASK_LINE).count()
}

#[test]
fn a_worn_set_linked_without_a_card_is_asked_once_after_the_grace() {
    let (mut rig, device, _audio) = rig_without_card(Profile::default());
    let linked = link(&rig, &device);
    rig.wait_audio_server("up");
    let asked = wait_connect(&rig, 1, PAST_GRACE.saturating_add(HANG_LIMIT));
    assert_gap(
        "the ask after the link",
        linked,
        asked,
        &(AUDIO_ASK_GRACE..=PAST_GRACE),
    );
    assert_eq!(rig.bluez().calls(), [device.call(DeviceMethod::Connect)]);
    // A whole grace more with the card still missing brings no second ask.
    pause(PAST_GRACE);
    assert_eq!(rig.bluez().calls(), [device.call(DeviceMethod::Connect)]);
    assert_eq!(rig.status()["connect_calls_total"], 1);
    assert_eq!(rig.status()["connect_failures_total"], 0);
    assert_eq!(asks_logged(&mut rig), 1);
    rig.finish();
}

#[test]
fn only_the_linked_set_is_asked() {
    let mut rig = Rig::new();
    keep_off(rig.session());
    rig.start_audio();
    let first = rig.add_pods(Profile::default());
    let second = rig.add_pods(Profile::default());
    rig.start();
    link(&rig, &first);
    wait_connect(&rig, 1, PAST_GRACE.saturating_add(HANG_LIMIT));
    pause(ASK_SLACK);
    assert_eq!(rig.bluez().calls(), [first.call(DeviceMethod::Connect)]);
    assert_eq!(connects(&rig, &second), 0);
    rig.finish();
}

#[test]
fn a_card_there_from_the_start_asks_nothing() {
    let (rig, device, audio) = rig_without_card(Profile::default());
    audio.add_card(&card_named(device.address), &[A2DP, HEADSET], A2DP.name);
    link(&rig, &device);
    rig.wait_audio_server("up");
    pause(PAST_GRACE);
    assert_eq!(rig.bluez().calls(), []);
    rig.finish();
}

#[test]
fn a_card_that_comes_during_the_grace_asks_nothing() {
    let (rig, device, audio) = rig_without_card(Profile::default());
    link(&rig, &device);
    wait_card_read(&rig, &audio);
    pause(AUDIO_ASK_GRACE / 2);
    audio.add_card(&card_named(device.address), &[A2DP, HEADSET], A2DP.name);
    pause(PAST_GRACE);
    assert_eq!(rig.bluez().calls(), []);
    rig.finish();
}

#[test]
fn a_card_profile_switch_during_a_long_link_asks_nothing() {
    let (rig, device, audio) = rig_without_card(Profile::default());
    let card = card_named(device.address);
    audio.add_card(&card, &[A2DP, HEADSET], A2DP.name);
    link(&rig, &device);
    rig.wait_audio_server("up");
    let started = Instant::now();
    while started.elapsed() < PAST_GRACE {
        audio.set_profile_as_user(&card, HEADSET.name);
        pause(Duration::from_secs(1));
        audio.set_profile_as_user(&card, A2DP.name);
        pause(Duration::from_secs(1));
    }
    assert_eq!(rig.bluez().calls(), []);
    rig.finish();
}

#[test]
fn nothing_is_asked_while_no_audio_server_answers() {
    let mut rig = Rig::new();
    keep_off(rig.session());
    let device = rig.add_pods(Profile::default());
    rig.start();
    link(&rig, &device);
    rig.wait_audio_server("down");
    pause(PAST_GRACE);
    assert_eq!(rig.bluez().calls(), []);
    rig.finish();
}

#[test]
fn nothing_is_asked_while_the_card_list_is_unread() {
    let (rig, device, audio) = rig_without_card(Profile::default());
    audio.hold_at_card_list();
    link(&rig, &device);
    wait_for("the card read with its reply held", || {
        audio.requests().contains(&Asked::CardList).then_some(())
    });
    pause(PAST_GRACE);
    assert_eq!(rig.bluez().calls(), []);
    rig.finish();
}

#[test]
fn a_set_not_worn_at_the_grace_is_asked_once_a_bud_is_worn() {
    let (rig, device, _audio) = rig_without_card(Profile {
        primary: InCase,
        secondary: InCase,
        ..Profile::default()
    });
    link(&rig, &device);
    rig.wait_audio_server("up");
    pause(PAST_GRACE);
    assert_eq!(rig.bluez().calls(), []);
    let worn = Instant::now();
    device.pods.set_ear(InEar, InCase);
    let asked = wait_connect(&rig, 1, HANG_LIMIT);
    assert_gap(
        "the ask after a bud went in",
        worn,
        asked,
        &(Duration::ZERO..=ASK_SLACK),
    );
    pause(ASK_SLACK);
    assert_eq!(rig.bluez().calls(), [device.call(DeviceMethod::Connect)]);
    rig.finish();
}

#[test]
fn a_failed_ask_is_not_made_again() {
    let (mut rig, device, _audio) = rig_without_card(Profile::default());
    link(&rig, &device);
    rig.wait_audio_server("up");
    rig.bluez().fail_device_calls(true);
    wait_connect(&rig, 1, PAST_GRACE.saturating_add(HANG_LIMIT));
    rig.wait_status("the failed ask counted", |status| {
        status["connect_failures_total"] == 1
    });
    rig.bluez().fail_device_calls(false);
    pause(PAST_GRACE);
    assert_eq!(rig.bluez().calls(), [device.call(DeviceMethod::Connect)]);
    assert_eq!(rig.status()["connect_calls_total"], 1);
    assert_eq!(asks_logged(&mut rig), 1);
    rig.finish();
}

#[test]
fn nothing_is_asked_while_a_disconnect_waits_for_bluez() {
    let (rig, device, _audio) = rig_without_card(Profile::default());
    link(&rig, &device);
    rig.wait_audio_server("up");
    rig.bluez().hold_replies(true);
    let output = rig.client(&["do", "disconnect"]);
    assert!(output.status.success(), "pods do disconnect: {output:?}");
    pause(PAST_GRACE);
    assert_eq!(rig.bluez().calls(), [device.call(DeviceMethod::Disconnect)]);
    rig.finish();
}

#[test]
fn nothing_is_asked_after_a_disconnect_bluez_refused() {
    let (rig, device, audio) = rig_without_card(Profile::default());
    link(&rig, &device);
    wait_card_read(&rig, &audio);
    rig.bluez().fail_calls(true);
    let output = rig.client(&["do", "disconnect"]);
    assert!(output.status.success(), "pods do disconnect: {output:?}");
    rig.wait_status("the refused disconnect counted", |status| {
        status["disconnect_failures_total"] == 1
    });
    rig.bluez().fail_calls(false);
    pause(PAST_GRACE);
    rig.wait_queued_inputs_applied();
    assert_eq!(rig.bluez().calls(), [device.call(DeviceMethod::Disconnect)]);
    let status = rig.status();
    assert_eq!(status["connect_calls_total"], 0);
    assert_eq!(status["connected"], true);
    rig.finish();
}

#[test]
fn a_second_link_session_asks_again() {
    let (mut rig, device, _audio) = rig_without_card(Profile::default());
    link(&rig, &device);
    wait_connect(&rig, 1, PAST_GRACE.saturating_add(HANG_LIMIT));
    rig.link_down(&device);
    rig.wait_entered("grace", 1);
    let relinked = link(&rig, &device);
    let asked = wait_connect(&rig, 2, PAST_GRACE.saturating_add(HANG_LIMIT));
    assert_gap(
        "the second ask after the second link",
        relinked,
        asked,
        &(AUDIO_ASK_GRACE..=PAST_GRACE),
    );
    assert_eq!(connects(&rig, &device), 2);
    assert_eq!(asks_logged(&mut rig), 2);
    rig.finish();
}

#[test]
fn a_stop_during_the_grace_asks_nothing() {
    let (mut rig, device, _audio) = rig_without_card(Profile::default());
    link(&rig, &device);
    rig.wait_audio_server("up");
    pause(AUDIO_ASK_GRACE / 2);
    let status = rig.stop(HANG_LIMIT);
    assert!(status.success(), "{status}: {}", rig.daemon().log());
    assert_eq!(rig.bluez().calls(), []);
    assert_eq!(asks_logged(&mut rig), 0);
    rig.finish();
}

#[test]
fn connect_for_audio_blocks_when_pairing_drops_before_call() {
    let (mut rig, device, _audio) = rig_without_card(Profile::default());
    link(&rig, &device);
    rig.wait_audio_server("up");
    rig.bluez()
        .set_silent(&device.path, "Paired", &OwnedVariant::from(false));
    wait_within(
        "the blocked audio connect failure",
        PAST_GRACE.saturating_add(HANG_LIMIT),
        || {
            let status = rig.status();
            let logged = rig
                .daemon()
                .log()
                .lines()
                .any(|line| line == "bluez: Connect failed: BlueZ did not confirm pairing");
            (status["connect_failures_total"] == 1 && logged).then_some(())
        },
    );
    assert_eq!(rig.bluez().calls(), []);
    assert_eq!(rig.status()["connect_calls_total"], 1);
    rig.finish();
}
