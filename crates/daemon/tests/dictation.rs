//! Recorder routing and `DoAP` sessions through the daemon binary.

#[cfg(test)]
#[expect(dead_code, reason = "each suite uses part of the shared support")]
mod support;

#[cfg(test)]
mod tests {
    mod dictation_fallback;
    mod dictation_held_list;
    mod dictation_late_uplink;
    mod dictation_opening;
    mod recorders_agree;

    use std::fs;
    use std::time::{Duration, Instant};

    use crate::support::audio::protocol::SinkState;
    use pods_core::policy::dictation::DOAP_STOP_ANSWER_MS;
    use pods_fake::doap::FRAME;
    use pods_proto::doap::{STOP_REASON_UNSOLICITED, doap_mode_off};
    use pods_pwrig::Recorder;
    use pods_samples::NAME;
    use pods_samples::uplink::state_marker;

    use super::support::audio::Recorder as Listed;
    use super::support::dictation::{
        CAPTURE, Fixture, HOST_STOP, NO_RECORDER, opening, ready_to_read, status, uplink,
    };
    use super::support::pipewire::{node_name, record, wait_node};
    use super::support::recording::{
        CaptureError, OPENING_RATIO, assert_sounds, counts_after_leaving, frames_at, pace,
        retry_rig_miss,
    };
    use super::support::uplink::{assert_no_sink_call, move_sink, read_up_to_now};
    use super::support::{HANG_LIMIT, pause, wait_for};

    const MAX_TAIL: Duration = Duration::from_millis(100);
    const MARK_FRAMES: u32 = 3;
    const MARK_LENGTH: Duration = FRAME.saturating_mul(MARK_FRAMES);

    fn wait_for_recorded_span(recorder: &Recorder<'_>, span: Duration) {
        let before = usize::try_from(recorder.frames_on_disk()).unwrap();
        let wanted = frames_at(span, recorder.rate());
        recorder.wait_frames(before.saturating_add(wanted), HANG_LIMIT);
    }

    #[test]
    fn short_dictation_with_leading_silence_keeps_first_and_last_word() {
        retry_rig_miss(short_dictation);
    }

    fn short_dictation() -> Option<CaptureError> {
        const SILENT_FRAMES: u32 = 10;
        const SPOKEN_FRAMES: u32 = 25;
        const ONSET_IN_BURST: u32 = 1;
        const HELD_START: Duration = FRAME.saturating_mul(SILENT_FRAMES + ONSET_IN_BURST);
        const TRIMMED_OPENING_LIMIT: Duration = FRAME.saturating_mul(SILENT_FRAMES - MARK_FRAMES);
        let mut fixture = Fixture::with_recorder_quantum();
        let doap = fixture.device.pods.doap();
        doap.hold_start(true);
        doap.silent(SILENT_FRAMES);
        doap.mark(MARK_FRAMES);
        // Both recorders link before the list, so no link lands inside the steps timed from the mode.
        let recorder = fixture.judged_capture();
        if doap.mode_seen() {
            let error = recorder.setup_race("dictation mode set before capture was listed");
            fixture.no_uplink();
            fixture.finish();
            return Some(error);
        }
        fixture.list(CAPTURE);
        wait_for("dictation mode set", || doap.mode_seen().then_some(()));
        let mode = Instant::now();
        fixture.start(1);
        pause(HELD_START.saturating_sub(mode.elapsed()));
        doap.release_start();
        fixture.streaming(1);

        let last_mark = FRAME.saturating_mul(SILENT_FRAMES + SPOKEN_FRAMES - MARK_FRAMES);
        pause(last_mark.saturating_sub(mode.elapsed()));
        doap.mark(MARK_FRAMES);
        recorder.wait_more(MARK_LENGTH.saturating_add(MAX_TAIL));
        let lengths = [MARK_LENGTH; 2];
        let stopped = recorder.stop();
        fixture.stopped(1);
        let counts = counts_after_leaving(&fixture.rig);
        assert_eq!(counts.underruns, 0, "{counts:?}");
        let log = fixture.rig.daemon().log();
        let timing = opening(&mut fixture);
        let recording = match stopped.judge(&lengths, counts, &log) {
            Ok(recording) => recording,
            Err(error) => {
                fixture.no_uplink();
                fixture.finish();
                return Some(error);
            }
        };
        let delivery = recording.delivery().describe();
        let (behind, _) = timing;
        assert!(
            Duration::from_millis(u64::from(behind)) <= TRIMMED_OPENING_LIMIT,
            "{behind} ms ({delivery})"
        );
        fixture.no_uplink();
        fixture.finish();
        None
    }

    #[test]
    fn continuous_speech_short_dictation_catches_up_and_keeps_tail_mark() {
        retry_rig_miss(continuous_speech_short_dictation);
    }

    fn continuous_speech_short_dictation() -> Option<CaptureError> {
        const SPEECH: Duration = Duration::from_secs(2);
        const CATCH_UP_SLACK: Duration = FRAME.saturating_mul(6);
        let mut fixture = Fixture::with_recorder_quantum();
        let doap = fixture.device.pods.doap();
        let recorder = fixture.judged_capture();
        if doap.mode_seen() {
            let error = recorder.setup_race("dictation mode set before capture was listed");
            fixture.no_uplink();
            fixture.finish();
            return Some(error);
        }
        fixture.list(CAPTURE);
        wait_for("dictation mode set", || doap.mode_seen().then_some(()));
        let mode = Instant::now();
        fixture.streaming(1);
        pause(
            SPEECH
                .saturating_sub(MARK_LENGTH)
                .saturating_sub(mode.elapsed()),
        );
        doap.mark(MARK_FRAMES);
        recorder.wait_more(MARK_LENGTH.saturating_add(MAX_TAIL));
        let lengths = [MARK_LENGTH];
        let stopped = recorder.stop();
        fixture.stopped(1);
        let counts = counts_after_leaving(&fixture.rig);
        assert_eq!(counts.underruns, 0, "{counts:?}");
        let log = fixture.rig.daemon().log();
        let timing = opening(&mut fixture);
        let recording = match stopped.judge(&lengths, counts, &log) {
            Ok(recording) => recording,
            Err(error) => {
                fixture.no_uplink();
                fixture.finish();
                return Some(error);
            }
        };
        let delivery = recording.delivery().describe();
        let (behind, caught_up) = timing;
        let fastest = Duration::from_millis(u64::from(behind)).div_f64(OPENING_RATIO - 1.0);
        assert!(
            fastest > CATCH_UP_SLACK,
            "{behind} ms behind is too close to measure a catch-up ({delivery})"
        );
        let floor = fastest.saturating_sub(CATCH_UP_SLACK);
        let limit = fastest.saturating_add(CATCH_UP_SLACK);
        let Some(caught_up) = caught_up else {
            panic!("the reader was still catching up at the tail ({delivery})");
        };
        assert!(
            (floor..=limit).contains(&Duration::from_millis(u64::from(caught_up))),
            "{behind} ms behind caught up in {caught_up} ms (expected {}..{} ms, {delivery})",
            floor.as_millis(),
            limit.as_millis()
        );
        fixture.no_uplink();
        fixture.finish();
        None
    }

    #[test]
    fn paired_doap_notifications_open_while_the_recorder_is_linked() {
        const BURST_FRAMES: u32 = 10;
        const BURST_PER_NOTIFICATION: u32 = 5;
        const HELD_START: Duration = FRAME.saturating_mul(BURST_FRAMES);
        const CAPTURE_SPAN: Duration = Duration::from_millis(450);

        let fixture = Fixture::with_recorder_quantum();
        let doap = fixture.device.pods.doap();
        doap.burst(BURST_FRAMES, BURST_PER_NOTIFICATION);
        doap.pair_notifications();
        doap.hold_start(true);
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        wait_for("dictation mode set", || doap.mode_seen().then_some(()));
        let mode = Instant::now();
        fixture.start(1);
        pause(HELD_START.saturating_sub(mode.elapsed()));
        let released = Instant::now();
        doap.release_start();
        fixture.streaming(1);
        pause(CAPTURE_SPAN.saturating_sub(released.elapsed()));
        let samples = recorder.finish();
        fixture.stopped(1);
        assert_sounds(
            &samples,
            &format!(
                " within {} ms of releasing the DoAP START",
                CAPTURE_SPAN.as_millis()
            ),
        );
        fixture.no_uplink();
        fixture.finish();
    }

    #[test]
    fn a_dictation_recorder_starts_doap_and_never_the_uplink() {
        let fixture = Fixture::new();
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.streaming(1);
        drop(recorder.finish());
        fixture.stopped(1);
        fixture.no_uplink();
        fixture.finish();
    }

    #[test]
    fn an_unsolicited_uplink_marker_does_not_interrupt_a_doap_start() {
        const MARKER_DELAY: Duration = Duration::from_millis(21);
        const CAPTURE_SPAN: Duration = Duration::from_millis(300);

        let mut fixture = Fixture::with_recorder_quantum();
        let doap = fixture.device.pods.doap();
        doap.hold_start(true);
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.start(1);
        pause(MARKER_DELAY);
        fixture.device.pods.send(&state_marker(true));
        read_up_to_now(&fixture.rig, &fixture.device);
        // A quiet sink releases any uplink STOP that the marker wrongly queued during playback.
        move_sink(
            &fixture.rig,
            &fixture.audio,
            &fixture.device,
            SinkState::Suspended,
        );
        doap.release_start();
        fixture.streaming(1);
        ready_to_read(&recorder, CAPTURE_SPAN);

        wait_past_att(&fixture);
        fixture.no_uplink();
        assert!(doap.stops().is_empty(), "DoAP STOP while recording");
        assert_sounds(&recorder.finish(), " after the DoAP START");
        fixture.stopped(1);
        assert!(
            !fixture.rig.daemon().log().contains("stop sent (dictation)"),
            "the daemon logged a dictation stop while recording"
        );
        assert_eq!(counts_after_leaving(&fixture.rig).underruns, 0);
        fixture.finish();
    }

    #[test]
    fn the_recorder_leaving_stops_doap_at_once_and_makes_no_sink_call() {
        const STOP_LIMIT: Duration = Duration::from_millis(300);
        let mut fixture = Fixture::new();
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.streaming(1);
        let left = Instant::now();
        drop(recorder.finish());
        fixture.stopped(1);
        assert!(
            left.elapsed() < STOP_LIMIT,
            "STOP waited after the recorder left"
        );
        fixture.rig.wait_logged(super::support::dictation::LEFT);
        assert_no_sink_call(&fixture.rig, &fixture.audio);
        fixture.finish();
    }

    #[test]
    fn the_last_listed_recorder_leaving_during_playback_stops_doap() {
        use super::support::pipewire::{node_name, wait_node};
        use super::support::recording::{LEFT as SOURCE_LEFT, pace};

        const PLAYBACK_SPAN: Duration = Duration::from_secs(30);
        const GRAPH_RUNNING: Duration = Duration::from_millis(100);
        let mut fixture = Fixture::new();
        let mut playback = pace(&fixture.rig, &fixture.server, PLAYBACK_SPAN);
        ready_to_read(&playback.recorder, GRAPH_RUNNING);
        let listed = fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.streaming(1);

        // Keep the source Streaming through a graph link outside the fake audio server's recorder list.
        fixture.server.link(&node_name(), playback.recorder.node());
        drop(recorder.finish());
        assert_eq!(wait_node(&fixture.server)["info"]["state"], "running");
        fixture.audio.remove_recorder(listed);
        fixture.rig.wait_logged(NO_RECORDER);
        let log = fixture.rig.daemon().log();
        assert_eq!(
            log.lines()
                .filter(|line| line.starts_with(SOURCE_LEFT))
                .count(),
            1,
            "the empty list must log the recorder leaving"
        );
        fixture.stopped(1);
        assert_eq!(wait_node(&fixture.server)["info"]["state"], "running");
        assert!(playback.player.wait(Duration::ZERO).is_none());
        assert_no_sink_call(&fixture.rig, &fixture.audio);

        fixture.list(Listed::Program);
        let call = fixture.call();
        uplink(&fixture);
        drop(call.finish());
        fixture.rig.wait_logged("mic: route uplink (1 recorders)");
        assert_eq!(fixture.mode_writes(), 1);
        drop(playback);
        fixture.finish();
    }

    #[test]
    fn twenty_dictations_with_music_make_no_sink_call_and_no_uplink_command() {
        let mut fixture = Fixture::new();
        for count in 1..=20 {
            let listed = fixture.list(CAPTURE);
            let recorder = fixture.capture();
            fixture.streaming(count);
            drop(recorder.finish());
            fixture.stopped(usize::try_from(count).unwrap());
            fixture.audio.remove_recorder(listed);
            wait_for("the empty recorder list", || {
                (fixture
                    .rig
                    .daemon()
                    .log()
                    .lines()
                    .filter(|line| *line == NO_RECORDER)
                    .count()
                    == usize::try_from(count).unwrap())
                .then_some(())
            });
        }
        assert_no_sink_call(&fixture.rig, &fixture.audio);
        fixture.no_uplink();
        fixture.finish();
    }

    #[test]
    fn two_dictations_one_second_apart_each_start_and_stop_once() {
        let fixture = Fixture::new();
        fixture.list(CAPTURE);
        for count in 1..=2 {
            let recorder = fixture.capture();
            fixture.streaming(count);
            drop(recorder.finish());
            fixture.stopped(usize::try_from(count).unwrap());
            assert_eq!(fixture.device.pods.doap().starts(), count);
            if count == 1 {
                fixture
                    .rig
                    .holds_for(Duration::from_secs(1), "the source stays armed", |value| {
                        value["mic_dictation"] == "armed"
                    });
            }
        }
        assert_eq!(fixture.mode_writes(), 2);
        fixture.no_uplink();
        fixture.finish();
    }

    #[test]
    fn a_call_recorder_takes_the_uplink() {
        let fixture = Fixture::new();
        fixture.list(Listed::Program);
        let call = fixture.call();
        uplink(&fixture);
        assert_eq!(fixture.device.pods.doap().starts(), 0);
        assert_eq!(fixture.mode_writes(), 0);
        drop(call.finish());
        fixture.finish();
    }

    #[test]
    fn dictation_records_doap_after_stopping_the_lingering_uplink() {
        retry_rig_miss(lingering_uplink_dictation);
    }

    fn lingering_uplink_dictation() -> Option<CaptureError> {
        use super::support::uplink::{assert_hold, starts, stops, wait_restore};

        let mut fixture = Fixture::new();
        let call_id = fixture.list(Listed::Program);
        let call = fixture.call();
        uplink(&fixture);
        let mic = fixture.device.pods.uplink();
        wait_for("the uplink running", || mic.running().then_some(()));
        mic.hold_stops(true);
        fixture.audio.remove_recorder(call_id);
        drop(call.finish());
        fixture.rig.wait_logged(NO_RECORDER);

        fixture.list(CAPTURE);
        fixture
            .rig
            .wait_logged("mic: recorders (dictation 1, other 0)");
        let recorder = fixture.judged_capture();
        let pods = &fixture.device.pods;
        let doap = pods.doap();
        wait_for("the uplink STOP or an out-of-order DoAP START", || {
            (!stops(&fixture.device).is_empty() || doap.starts() > 0).then_some(())
        });
        assert_eq!(
            stops(&fixture.device).len(),
            1,
            "DoAP must send 0x58 STOP first"
        );
        assert_eq!(
            fixture.mode_writes(),
            0,
            "mode must wait for the STOP answer"
        );
        assert_eq!(doap.starts(), 0);
        assert!(mic.running());

        doap.mark(MARK_FRAMES);
        mic.release_stop();
        let (suspended, resumed) = wait_restore(&fixture.audio, &fixture.device);
        assert_hold(suspended, resumed);
        // The first live single releases the staged opening, which includes the mark.
        fixture
            .rig
            .wait_status("streaming after the DoAP opening", |state| {
                state["mic_dictation"] == "streaming"
                    && doap.live_single_queued()
                    && pods.wait_sent(Duration::ZERO).is_ok()
            });
        recorder.wait_more(MARK_LENGTH.saturating_add(MAX_TAIL));
        let stopped = recorder.stop();
        fixture.stopped(1);
        assert_eq!(doap.starts(), 1);
        assert_eq!(starts(&fixture.device).len(), 1);
        let counts = counts_after_leaving(&fixture.rig);
        let log = fixture.rig.daemon().log();
        fixture.finish();
        stopped.judge(&[MARK_LENGTH], counts, &log).err()
    }

    #[test]
    fn a_dictation_during_a_call_stays_on_the_uplink() {
        let mut fixture = Fixture::new();
        fixture.list(Listed::Program);
        let call = fixture.call();
        uplink(&fixture);
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        ready_to_read(&recorder, Duration::from_millis(100));
        drop(call.finish());
        ready_to_read(&recorder, Duration::from_millis(300));
        drop(recorder.finish());
        fixture
            .rig
            .wait_logged("mic: recorders (dictation 1, other 1)");
        assert_eq!(fixture.mode_writes(), 0);
        fixture.finish();
    }

    #[test]
    fn a_call_during_a_dictation_stays_on_doap_until_all_leave() {
        let mut fixture = Fixture::new();
        let listed = fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.streaming(1);
        let doap = fixture.device.pods.doap();
        let started = doap.starts();
        fixture.list(Listed::Program);
        let call = fixture.call();
        ready_to_read(&call, Duration::from_millis(100));
        fixture.audio.remove_recorder(listed);
        drop(recorder.finish());
        ready_to_read(&call, Duration::from_millis(300));
        assert_eq!(doap.stops(), [0_u8; 0]);
        fixture.streaming(1);
        assert_eq!(doap.starts(), started, "a START while the call joined");
        drop(call.finish());
        fixture.stopped(1);
        fixture
            .rig
            .wait_logged("mic: recorders (dictation 0, other 1)");
        fixture.no_uplink();
        fixture.finish();
    }

    #[test]
    fn a_recorder_leaving_before_the_answer_owes_the_stop() {
        let mut fixture = Fixture::new();
        let doap = fixture.device.pods.doap();
        doap.hold_start(true);
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.start(1);
        drop(recorder.finish());
        status(&fixture.rig, "stopping");
        assert_eq!(doap.stops(), [0_u8; 0]);
        doap.release_start();
        fixture.stopped(1);
        fixture.rig.wait_logged(super::support::dictation::LEFT);
        fixture.finish();
    }

    #[test]
    fn a_list_that_never_comes_takes_doap_after_the_wait() {
        let mut fixture = Fixture::new();
        let recorder = fixture.capture();
        fixture.streaming(1);
        drop(recorder.finish());
        fixture.stopped(1);
        assert!(fixture.rig.daemon().log().lines().any(|line| {
            line.starts_with("mic: route unknown after ") && line.ends_with(" ms, dictation")
        }));
        fixture.finish();
    }

    #[test]
    fn a_refusal_sends_the_mode_again_and_one_more_start() {
        let mut fixture = Fixture::new();
        fixture.device.pods.doap().refuse_starts(1);
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.streaming(2);
        drop(recorder.finish());
        fixture.stopped(1);
        assert_eq!(fixture.mode_writes(), 2);
        fixture
            .rig
            .wait_logged("dictation: refused (reason 6), mode sent again");
        fixture.finish();
    }

    #[test]
    fn the_start_wait_ends_on_the_retry_the_pods_hold_after_a_refusal() {
        let fixture = Fixture::new();
        let doap = fixture.device.pods.doap();
        doap.refuse_starts(1);
        doap.hold_start(true);
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.start(2);
        assert!(doap.start_held());
        doap.release_start();
        fixture.streaming(2);
        drop(recorder.finish());
        fixture.stopped(1);
        assert_eq!(fixture.mode_writes(), 2);
        fixture.no_uplink();
        fixture.finish();
    }

    #[test]
    fn two_refusals_hand_the_recording_to_the_uplink() {
        let mut fixture = Fixture::new();
        let doap = fixture.device.pods.doap();
        doap.refuse_starts(2);
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        uplink(&fixture);
        assert_eq!(doap.starts(), 2);
        assert_eq!(fixture.mode_writes(), 2);
        wait_for("the stem returned at fallback", || {
            (!doap.mode_seen()).then_some(())
        });
        drop(recorder.finish());
        fixture
            .rig
            .wait_logged("dictation: this recording takes the uplink");
        fixture.finish();
    }

    #[test]
    fn an_end_from_the_pods_mid_dictation_starts_again_once() {
        let fixture = Fixture::new();
        let doap = fixture.device.pods.doap();
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.streaming(1);
        doap.end_unasked();
        fixture.streaming(2);
        drop(recorder.finish());
        fixture.stopped(1);
        assert_eq!(doap.starts(), 2);
        fixture.no_uplink();
        fixture.finish();
    }

    #[test]
    fn a_burst_of_unsolicited_audio_gets_one_stop() {
        const BURST_PACKETS: usize = 4;
        let fixture = Fixture::new();
        let doap = fixture.device.pods.doap();
        for _ in 0..BURST_PACKETS {
            doap.unsolicited_audio();
        }
        wait_past_att(&fixture);
        assert_eq!(doap.stops(), [STOP_REASON_UNSOLICITED]);

        doap.hold_stop();
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.streaming(1);
        drop(recorder.finish());
        status(&fixture.rig, "armed");
        wait_for("the mode to clear without an end", || {
            (!doap.mode_seen()).then_some(())
        });
        doap.unsolicited_audio();
        wait_past_att(&fixture);
        assert_eq!(
            doap.stops(),
            [STOP_REASON_UNSOLICITED, HOST_STOP, STOP_REASON_UNSOLICITED]
        );
        fixture.finish();
    }

    #[test]
    fn audio_with_no_session_is_stopped_with_reason_6() {
        let mut fixture = Fixture::new();
        let doap = fixture.device.pods.doap();
        doap.unsolicited_audio();
        wait_for("STOP for unsolicited audio", || {
            (doap.stops() == [STOP_REASON_UNSOLICITED]).then_some(())
        });
        let line = "dictation: audio with no session, stopped";
        doap.end_unsolicited_audio();
        doap.unsolicited_audio();
        wait_for("STOP again for unsolicited audio", || {
            (doap.stops() == [STOP_REASON_UNSOLICITED; 2]).then_some(())
        });
        fixture.rig.wait_queued_inputs_applied();
        assert_eq!(
            fixture
                .rig
                .daemon()
                .log()
                .lines()
                .filter(|logged| *logged == line)
                .count(),
            1
        );
        assert_eq!(doap.starts(), 0);
        fixture.finish();
    }

    #[test]
    fn unsolicited_audio_gets_another_stop_after_an_unanswered_window() {
        let fixture = Fixture::new();
        let doap = fixture.device.pods.doap();
        // With no START, the fake hears STOP but sends no streaming end.
        doap.unsolicited_audio();
        wait_past_att(&fixture);
        assert_eq!(doap.stops(), [STOP_REASON_UNSOLICITED]);

        doap.unsolicited_audio();
        wait_past_att(&fixture);
        assert_eq!(doap.stops(), [STOP_REASON_UNSOLICITED]);

        pause(Duration::from_millis(DOAP_STOP_ANSWER_MS));
        doap.unsolicited_audio();
        wait_past_att(&fixture);
        assert_eq!(
            doap.stops(),
            [STOP_REASON_UNSOLICITED; 2],
            "stray audio after an unanswered STOP window"
        );
        fixture.finish();
    }

    fn wait_past_att(fixture: &Fixture) {
        let doap = fixture.device.pods.doap();
        let (_, confirmed) = doap.answered();
        doap.indicate();
        wait_for("the confirmation behind the audio", || {
            (doap.answered().1 > confirmed).then_some(())
        });
        fixture.rig.wait_queued_inputs_applied();
        // The adapter writes the driver's queued STOPs before it reads this second indication.
        doap.indicate();
        wait_for("the confirmation behind queued requests", || {
            (doap.answered().1 > confirmed.saturating_add(1)).then_some(())
        });
    }

    #[test]
    fn garbled_frames_are_counted_and_the_daemon_lives() {
        let fixture = Fixture::new();
        let doap = fixture.device.pods.doap();
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.streaming(1);
        ready_to_read(&recorder, Duration::from_millis(300));
        doap.garble(1);
        ready_to_read(&recorder, Duration::from_millis(600));
        drop(recorder.finish());
        fixture.stopped(1);
        fixture
            .rig
            .wait_status("the decoder counted the frame", |value| {
                value["mic_decode_errors"]
                    .as_u64()
                    .is_some_and(|count| count > 0)
            });
        fixture.finish();
    }

    #[test]
    fn exit_while_dictating_stops_and_waits_for_the_end() {
        const HOLD: Duration = Duration::from_millis(200);
        let mut fixture = Fixture::new();
        let doap = fixture.device.pods.doap();
        doap.hold_stop();
        fixture.list(CAPTURE);
        let recorder = record(&fixture.rig, &fixture.server, "dictation.wav");
        fixture.streaming(1);
        fixture.rig.term();
        wait_for("exit STOP", || (doap.stops() == [HOST_STOP]).then_some(()));
        let stopped = Instant::now();
        wait_for("the held STOP window", || {
            assert!(
                fixture.rig.daemon().child.try_wait().unwrap().is_none(),
                "the daemon exited before the end"
            );
            assert!(doap.mode_seen(), "mode was cleared with the end still held");
            (stopped.elapsed() >= HOLD).then_some(())
        });
        doap.release_stop();
        assert!(fixture.rig.exited(HANG_LIMIT).success());
        assert!(
            fixture
                .device
                .pods
                .heard()
                .iter()
                .any(|heard| heard.sdu == doap_mode_off())
        );
        fixture.rig.wait_logged("dictation: stop sent (exit)");
        drop(recorder.finish());
        fixture.finish();
    }

    #[test]
    fn the_log_holds_no_address_and_no_name() {
        let mut fixture = Fixture::new();
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.streaming(1);
        drop(recorder.finish());
        fixture.stopped(1);
        let log = fixture.rig.daemon().log().to_lowercase();
        let octets = fixture
            .device
            .address
            .octets()
            .map(|octet| format!("{octet:02x}"));
        for identifier in [octets.join("_"), octets.join(":"), NAME.to_lowercase()] {
            assert!(
                !log.contains(&identifier),
                "the log contains a device identifier"
            );
        }
        fixture.finish();
    }
}
