//! A span decided on the recorder list held across a pause of the source ends when that list empties, and not at an older empty list, through the daemon.

use std::path::Path;

use crate::support::audio::protocol::CommandTag;
use pods_core::policy::route::ROUTE_WAIT_MS;

use super::*;

use super::super::support::audio::{Asked, RecorderId};
use super::super::support::dictation::LEFT;
use super::super::support::recording::LEFT as SOURCE_LEFT;
use super::super::support::uplink::wait_mic;

const PLAYBACK_SPAN: Duration = Duration::from_secs(30);
const GRAPH_RUNNING: Duration = Duration::from_millis(100);
const DICTATION_LISTED: &str = "mic: recorders (dictation 1, other 0)";
const CALL_LISTED: &str = "mic: recorders (dictation 0, other 1)";
const DICTATION_ROUTE: &str = "mic: route dictation (1 recorders)";
const CALL_ROUTE: &str = "mic: route uplink (1 recorders)";
const SERVER_DOWN: &str = "audio: the audio server is down";
const FIRST_TRY: &str = "dictation: start sent (try 1)";

/// How many lines of the daemon's log start with `start`.
fn logged(log: &Path, start: &str) -> usize {
    let log = fs::read_to_string(log).unwrap();
    log.lines().filter(|line| line.starts_with(start)).count()
}

/// How many times the daemon has asked the fake audio server for the recorder list.
fn list_reads(fixture: &Fixture) -> usize {
    let asked = fixture.audio.requests();
    let reads = asked.iter().filter(|asked| **asked == Asked::RecorderList);
    reads.count()
}

/// Removes `listed` and holds back the empty list read for it; returns the list reads before that one.
fn hold_the_empty_list(fixture: &Fixture, listed: RecorderId) -> usize {
    let reads = list_reads(fixture);
    let held = CommandTag::GetSourceOutputInfoList;
    fixture.audio.hold_at_reply(held);
    fixture.audio.remove_recorder(listed);
    wait_for("the read of the empty list", || {
        (list_reads(fixture) > reads).then_some(())
    });
    reads
}

/// Delivers the held list, then returns once the daemon read the list again and applied what it was told.
fn deliver_the_late_list(fixture: &Fixture, log_path: &Path, reads: usize) {
    let log = fs::read_to_string(log_path).unwrap();
    // A read held past the call timeout loses the server, and the list is then never delivered.
    assert!(!log.contains(SERVER_DOWN), "the list was held too long");
    fixture.audio.hold_replies(false);
    wait_for("the list read after the late one", || {
        (list_reads(fixture) > reads.saturating_add(1)).then_some(())
    });
    fixture.rig.wait_queued_inputs_applied();
    // A server lost after the first check is logged before a new connection reads the list.
    let log = fs::read_to_string(log_path).unwrap();
    assert!(!log.contains(SERVER_DOWN), "the list was held too long");
}

// Sample input: `mic: route uplink (1 recorders)`.
fn second_route(log: &str) -> Option<(usize, &str)> {
    log.lines()
        .enumerate()
        .filter(|(_, line)| line.starts_with("mic: route "))
        .nth(1)
}

#[test]
fn a_call_after_dictation_routes_from_its_delayed_list() {
    retry_rig_miss(call_after_dictation);
}

fn call_after_dictation() -> Option<CaptureError> {
    let mut fixture = Fixture::new();
    let log_path = fixture.rig.daemon().log.clone();
    let log = || fs::read_to_string(&log_path).unwrap();
    let listed = fixture.list(CAPTURE);
    fixture.rig.wait_logged(DICTATION_LISTED);
    let recorder = fixture.capture();
    fixture.streaming(1);

    fixture.audio.hold_replies(true);
    fixture.audio.remove_recorder(listed);
    drop(recorder.finish());
    fixture.stopped(1);
    fixture.list(Listed::Program);
    let started = Instant::now();
    let call = fixture.call();
    let linked = wait_for(
        "the second recorder to link before its list arrives",
        || {
            let snapshot = log();
            (snapshot
                .lines()
                .filter(|line| *line == "mic: recorder linked")
                .count()
                == 2)
                .then_some(snapshot)
        },
    );
    let waited = started.elapsed();
    if let Some((_, route)) = second_route(&linked) {
        let detail = format!(
            "read the link after {waited:?}: `{route}` already logged while `{CALL_LISTED}` was held"
        );
        // The daemon cannot reach the deadline before the call recorder is started.
        let error = if waited < Duration::from_millis(ROUTE_WAIT_MS) {
            CaptureError::DaemonFault(detail)
        } else {
            CaptureError::RigMiss(detail)
        };
        drop(call);
        fixture.finish();
        return Some(error);
    }

    fixture.audio.hold_replies(false);
    let (route, route_before_list) = wait_for("the call route and recorder list", || {
        let snapshot = log();
        let (route_position, route) = second_route(&snapshot)?;
        let list_position = snapshot.lines().position(|line| line == CALL_LISTED)?;
        Some((route.to_owned(), route_position < list_position))
    });
    // A route decided from a fresh list is logged in the same step, before that list.
    let error = if route == CALL_ROUTE && route_before_list {
        uplink(&fixture);
        assert_eq!(fixture.device.pods.doap().starts(), 1);
        assert_eq!(fixture.mode_writes(), 1);
        drop(call.finish());
        None
    } else {
        let list_order = if route_before_list { "after" } else { "before" };
        let detail = format!(
            "read the link after {waited:?}: `{CALL_LISTED}` logged {list_order} `{route}`"
        );
        drop(call);
        Some(if route == DICTATION_ROUTE && route_before_list {
            CaptureError::RigMiss(detail)
        } else {
            CaptureError::DaemonFault(detail)
        })
    };
    fixture.finish();
    error
}

#[test]
fn the_list_emptying_stops_a_dictation_on_its_held_list() {
    let mut fixture = Fixture::new();
    let log = fixture.rig.daemon().log.clone();
    let mut playback = pace(&fixture.rig, &fixture.server, PLAYBACK_SPAN);
    ready_to_read(&playback.recorder, GRAPH_RUNNING);
    let listed = fixture.list(CAPTURE);
    fixture.rig.wait_logged(DICTATION_LISTED);
    let recorder = fixture.capture();
    fixture.streaming(1);
    drop(recorder.finish());
    fixture.stopped(1);

    // The stream stays listed while the source pauses, so no list comes for the second span.
    let recorder = fixture.capture();
    fixture.streaming(2);
    assert_eq!(logged(&log, DICTATION_LISTED), 1);

    // Keep the source Streaming through a graph link outside the fake audio server's recorder list.
    fixture.server.link(&node_name(), playback.recorder.node());
    drop(recorder.finish());
    assert_eq!(wait_node(&fixture.server)["info"]["state"], "running");
    // The span is open when its list empties, so only the list can end it.
    status(&fixture.rig, "streaming");
    fixture.audio.remove_recorder(listed);
    fixture.rig.wait_logged(NO_RECORDER);
    fixture.stopped(2);
    assert_eq!(logged(&log, LEFT), 2);
    assert_eq!(logged(&log, SOURCE_LEFT), 2);
    assert_eq!(wait_node(&fixture.server)["info"]["state"], "running");
    assert!(playback.player.wait(Duration::ZERO).is_none());
    assert_no_sink_call(&fixture.rig, &fixture.audio);
    drop(playback);
    fixture.no_uplink();
    fixture.finish();
}

#[test]
fn the_list_emptying_ends_a_call_on_its_held_list() {
    let mut fixture = Fixture::new();
    let log = fixture.rig.daemon().log.clone();
    let mut playback = pace(&fixture.rig, &fixture.server, PLAYBACK_SPAN);
    ready_to_read(&playback.recorder, GRAPH_RUNNING);
    let listed = fixture.list(Listed::Program);
    fixture.rig.wait_logged(CALL_LISTED);
    let call = fixture.call();
    uplink(&fixture);
    drop(call.finish());
    wait_mic(&fixture.rig, "live");

    // The stream stays listed while the source pauses, so the route waits out its deadline.
    let call = fixture.call();
    wait_for("the second recording's route", || {
        (logged(&log, CALL_ROUTE) == 2).then_some(())
    });
    wait_mic(&fixture.rig, "recording");
    assert_eq!(logged(&log, CALL_LISTED), 1);

    // Keep the source Streaming through a graph link outside the fake audio server's recorder list.
    fixture.server.link(&node_name(), playback.recorder.node());
    drop(call.finish());
    assert_eq!(wait_node(&fixture.server)["info"]["state"], "running");
    // The span is open when its list empties, so only the list can end it.
    wait_mic(&fixture.rig, "recording");
    fixture.audio.remove_recorder(listed);
    fixture.rig.wait_logged(NO_RECORDER);
    wait_mic(&fixture.rig, "live");
    assert_eq!(logged(&log, SOURCE_LEFT), 2);
    assert_eq!(wait_node(&fixture.server)["info"]["state"], "running");
    assert!(playback.player.wait(Duration::ZERO).is_none());
    assert_eq!(fixture.device.pods.doap().starts(), 0);
    drop(playback);
    fixture.finish();
}

#[test]
fn a_late_empty_list_does_not_stop_the_next_dictation() {
    let mut fixture = Fixture::new();
    let log = fixture.rig.daemon().log.clone();
    let listed = fixture.list(CAPTURE);
    fixture.rig.wait_logged(DICTATION_LISTED);
    let recorder = fixture.capture();
    fixture.streaming(1);
    drop(recorder.finish());
    fixture.stopped(1);

    // The empty list is formed before the next recorder is listed, and comes once that recorder streams.
    let reads = hold_the_empty_list(&fixture, listed);
    fixture.list(CAPTURE);
    let recorder = fixture.capture();
    fixture.streaming(2);
    assert_eq!(logged(&log, DICTATION_ROUTE), 2);
    deliver_the_late_list(&fixture, &log, reads);
    assert_eq!(logged(&log, LEFT), 1, "the late list stopped the dictation");
    assert_eq!(logged(&log, NO_RECORDER), 0, "the late list was told");
    assert_eq!(fixture.device.pods.doap().stops(), [HOST_STOP]);
    status(&fixture.rig, "streaming");

    drop(recorder.finish());
    fixture.stopped(2);
    assert_eq!(fixture.device.pods.doap().starts(), 2);
    assert_eq!(logged(&log, DICTATION_LISTED), 1);
    fixture.no_uplink();
    fixture.finish();
}

#[test]
fn a_late_list_on_a_reopened_source_does_not_stop_the_next_dictation() {
    let mut fixture = Fixture::new();
    let log = fixture.rig.daemon().log.clone();
    let listed = fixture.list(CAPTURE);
    fixture.rig.wait_logged(DICTATION_LISTED);
    let recorder = fixture.capture();
    fixture.streaming(1);
    drop(recorder.finish());
    fixture.stopped(1);

    // The source gets a new index behind the held list, so the list read next has the recorder on that index.
    let reads = hold_the_empty_list(&fixture, listed);
    fixture.audio.reopen_source(&node_name());
    fixture.list(CAPTURE);
    let recorder = fixture.capture();
    fixture.streaming(2);
    assert_eq!(logged(&log, DICTATION_ROUTE), 2);
    deliver_the_late_list(&fixture, &log, reads);
    // The read after the source list is the first one counted on the new index.
    wait_for("the list read on the new index", || {
        (list_reads(&fixture) > reads.saturating_add(2)).then_some(())
    });
    // The sink list is read after the reply to that list, so the driver has applied what it told.
    fixture.rig.wait_sink_told();
    let refreshed_log = fs::read_to_string(&log).unwrap();
    assert!(
        !refreshed_log.contains(SERVER_DOWN),
        "the audio server was lost before the source refresh"
    );
    assert_eq!(logged(&log, LEFT), 1, "the late list stopped the dictation");
    assert_eq!(logged(&log, NO_RECORDER), 0, "the late list was told");
    assert_eq!(fixture.device.pods.doap().stops(), [HOST_STOP]);
    status(&fixture.rig, "streaming");

    drop(recorder.finish());
    fixture.stopped(2);
    // A START the pods refuse is tried again inside its span, so the spans are counted by their first try.
    assert_eq!(logged(&log, FIRST_TRY), 2);
    assert_eq!(fixture.device.pods.doap().starts(), 2);
    assert_eq!(logged(&log, DICTATION_LISTED), 1);
    fixture.no_uplink();
    fixture.finish();
}

#[test]
fn a_late_empty_list_does_not_end_the_next_call() {
    let mut fixture = Fixture::new();
    let log = fixture.rig.daemon().log.clone();
    let listed = fixture.list(Listed::Program);
    fixture.rig.wait_logged(CALL_LISTED);
    let call = fixture.call();
    uplink(&fixture);
    drop(call.finish());
    wait_mic(&fixture.rig, "live");

    // The empty list is formed before the next recorder is listed, and comes once that recorder records.
    let reads = hold_the_empty_list(&fixture, listed);
    fixture.list(Listed::Program);
    let call = fixture.call();
    wait_for("the second recording's route", || {
        (logged(&log, CALL_ROUTE) == 2).then_some(())
    });
    wait_mic(&fixture.rig, "recording");
    deliver_the_late_list(&fixture, &log, reads);
    assert_eq!(logged(&log, SOURCE_LEFT), 1, "the late list ended the call");
    assert_eq!(logged(&log, NO_RECORDER), 0, "the late list was told");
    wait_mic(&fixture.rig, "recording");

    drop(call.finish());
    wait_mic(&fixture.rig, "live");
    assert_eq!(logged(&log, SOURCE_LEFT), 2);
    assert_eq!(logged(&log, CALL_ROUTE), 2);
    assert_eq!(logged(&log, CALL_LISTED), 1);
    assert_eq!(fixture.device.pods.doap().starts(), 0);
    fixture.finish();
}
