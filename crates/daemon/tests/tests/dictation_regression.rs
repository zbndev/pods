//! Opening and tail audio captured from the live dictation source.

use std::cell::RefCell;
use std::io::{self, Write};

use pods_mic::{CATCH_UP_BASE, CATCH_UP_FULL};
use pods_proto::doap::doap_mode_on;

use super::super::super::support::recording::{WINDOW, frames, rms_dbfs, span_of};
use super::*;

fn mode_set_at(fixture: &Fixture) -> Instant {
    let setting = doap_mode_on();
    wait_for("DoAP mode on", || {
        fixture
            .device
            .pods
            .heard()
            .into_iter()
            .find_map(|heard| (heard.sdu == setting).then_some(heard.at))
    })
}

fn pause_until(mode: Instant, at: Duration) -> Result<(), String> {
    const SCHEDULE_SLACK: Duration = Duration::from_millis(5);
    pause(at.saturating_sub(mode.elapsed()));
    let late = mode.elapsed().saturating_sub(at);
    if late > SCHEDULE_SLACK {
        return Err(format!(
            "test thread reached its {at:?} step {late:?} late, so the case did not run"
        ));
    }
    Ok(())
}

#[test]
fn stalled_reader_keeps_the_quiet_opening_word() {
    retry_rig_miss(stalled_reader);
}

#[expect(
    clippy::too_many_lines,
    reason = "the driver pause, judgement and quiet-level check share one timeline"
)]
fn stalled_reader() -> Option<CaptureError> {
    const LEADING: u32 = 10;
    const QUIET: u32 = 2;
    const BURST: u32 = 2;
    const RELEASE: Duration = Duration::from_millis(221);
    const PAUSE_AT: Duration = Duration::from_millis(279);
    const STALL: Duration = Duration::from_millis(120);
    const PLAY_WORD: Duration = Duration::from_millis(350);
    const CHECK_QUIET: Duration = FRAME;
    const MARK_GUARD: Duration = Duration::from_millis(5);
    const MIN_QUIET_DBFS: f64 = -37.5;

    let mut fixture = Fixture::with_recorder_quantum();
    let doap = fixture.device.pods.doap();
    doap.hold_start(true);
    doap.burst(BURST, BURST);
    doap.silent(LEADING);
    doap.quiet(QUIET);
    doap.mark(MARK_FRAMES);
    let mut recorder = fixture.judged_capture();
    if doap.mode_seen() {
        let error = recorder.setup_race("dictation mode set before capture was listed");
        fixture.no_uplink();
        fixture.finish();
        return Some(error);
    }
    fixture.list(CAPTURE);
    let mode = mode_set_at(&fixture);
    fixture.start(1);
    let missed = RefCell::new(None);
    let paused_from = RefCell::new(None);
    fixture.server.while_driver_paused(
        || {
            let scheduled = pause_until(mode, RELEASE).and_then(|()| {
                doap.release_start();
                // The first steady frame places the opening at 240 ms, before the graph stalls at the quiet onset.
                pause_until(mode, PAUSE_AT)
            });
            *missed.borrow_mut() = scheduled.err();
        },
        || {
            *paused_from.borrow_mut() = Some(Instant::now());
            let mut missed = missed.borrow_mut();
            if missed.is_some() {
                return;
            }
            let paused_at = mode.elapsed();
            if paused_at > PAUSE_AT.saturating_add(FRAME) {
                *missed = Some(format!(
                    "the PipeWire pause finished at {paused_at:?}, after the quiet onset could reach the reader"
                ));
                return;
            }
            // Allow the graph's last in-flight cycle to reach the recorder before checking the stall.
            pause(FRAME);
            let frames = recorder.capture_frames();
            pause(STALL.saturating_sub(FRAME));
            assert_eq!(
                recorder.capture_frames(),
                frames,
                "PipeWire driver did not pause"
            );
        },
    );
    if let Some(started) = paused_from.into_inner() {
        recorder.record_pause(started.elapsed());
    }
    if let Some(reason) = missed.into_inner() {
        let error = recorder.timing_miss(&reason);
        fixture.no_uplink();
        fixture.finish();
        return Some(error);
    }
    recorder.wait_more(PLAY_WORD);
    let lengths = [MARK_LENGTH];
    let stopped = recorder.stop();
    fixture.stopped(1);
    let counts = counts_after_leaving(&fixture.rig);
    let log = fixture.rig.daemon().log();
    fixture.no_uplink();
    let samples = match stopped.judge(&lengths, counts, &log) {
        Ok(recording) => recording,
        Err(error) => {
            fixture.finish();
            return Some(error);
        }
    };
    let delivery = samples.delivery().describe();
    let marks = samples.marks();
    let samples = samples.samples();
    let Some(mark) = marks.iter().max_by_key(|mark| mark.len()) else {
        panic!("no opening word recorded");
    };
    let Some(quiet_end) = mark.start.checked_sub(frames(MARK_GUARD)) else {
        panic!("the opening word began inside its guard, {marks:?}");
    };
    let Some(quiet_start) = quiet_end.checked_sub(frames(CHECK_QUIET)) else {
        panic!("the opening word began before the quiet frame, {marks:?}");
    };
    let quiet = &samples[quiet_start..quiet_end];
    let level = rms_dbfs(
        quiet
            .iter()
            .map(|&sample| f64::from(sample) / f64::from(i16::MAX)),
    );
    writeln!(
        io::stderr(),
        "quiet opening at {level:.1} dBFS, marks {marks:?}, {delivery}"
    )
    .unwrap();
    assert!(
        level >= MIN_QUIET_DBFS,
        "stalled reader lost the quiet opening word ({level:.1} dBFS, {delivery})"
    );
    fixture.finish();
    None
}

#[test]
fn late_anchor_keeps_the_last_word_at_the_tail_deadline() {
    retry_rig_miss(late_anchor);
}

fn late_anchor() -> Option<CaptureError> {
    const BURST: u32 = 3;
    const PER_NOTIFICATION: u32 = 2;
    const LEADING: u32 = 13;
    const FIRST_WORD: u32 = 2;
    const RELEASE: Duration = Duration::from_millis(317);
    const STALL: Duration = Duration::from_millis(67);
    const LAST_WORD_FRAME: u32 = 75;
    const LAST_WORD_START: Duration = FRAME.saturating_mul(LAST_WORD_FRAME);
    const MARK_AT: Duration = LAST_WORD_START.saturating_add(FRAME.checked_div(2).unwrap());
    const PLAY_WORD: Duration = Duration::from_millis(240);
    const TAIL_DEADLINE: Duration = Duration::from_millis(1_277);
    const INPUT_SPAN: Duration = LAST_WORD_START
        .saturating_add(MARK_LENGTH)
        .saturating_sub(FRAME.saturating_mul(LEADING));
    const ANALYSIS_SLACK: Duration = WINDOW.saturating_mul(2);
    // Separate stalls can renew catch-up across the span; allow one analysis window at each edge.
    #[expect(clippy::as_conversions, reason = "a const context has no `From`")]
    const TAIL_FLOOR: Duration = INPUT_SPAN
        .saturating_mul(CATCH_UP_BASE as u32)
        .checked_div(CATCH_UP_FULL as u32)
        .unwrap()
        .saturating_sub(ANALYSIS_SLACK);

    let mut fixture = Fixture::with_recorder_quantum();
    let doap = fixture.device.pods.doap();
    doap.hold_start(true);
    doap.burst(BURST, PER_NOTIFICATION);
    doap.silent(LEADING);
    doap.mark(FIRST_WORD);
    // The 2+1 burst sets the initial anchor late and fits inside the reader's normal latency.
    doap.stall(STALL);
    // Both recorders link before the list, so no link lands inside the steps timed from the mode.
    let recorder = fixture.judged_capture();
    if doap.mode_seen() {
        let error = recorder.setup_race("dictation mode set before capture was listed");
        fixture.no_uplink();
        fixture.finish();
        return Some(error);
    }
    fixture.list(CAPTURE);
    let mode = mode_set_at(&fixture);
    fixture.start(1);
    let scheduled = pause_until(mode, RELEASE).and_then(|()| {
        doap.release_start();
        pause_until(mode, MARK_AT)
    });
    if let Err(reason) = scheduled {
        let error = recorder.timing_miss(&reason);
        fixture.no_uplink();
        fixture.finish();
        return Some(error);
    }
    doap.mark(MARK_FRAMES);
    recorder.wait_more(PLAY_WORD);
    let lengths = [FRAME.saturating_mul(FIRST_WORD), MARK_LENGTH];
    let stopped = recorder.stop();
    fixture.stopped(1);
    let counts = counts_after_leaving(&fixture.rig);
    let log = fixture.rig.daemon().log();
    let timing = opening(&mut fixture);
    fixture.no_uplink();
    let samples = match stopped.judge(&lengths, counts, &log) {
        Ok(recording) => recording,
        Err(error) => {
            fixture.finish();
            return Some(error);
        }
    };
    let delivery = samples.delivery().describe();
    assert_eq!(timing, (0, None), "opening catch-up ran ({delivery})");
    let marks = samples.marks();
    let Some(span) = marks[1].end.checked_sub(marks[0].start) else {
        panic!("the last word ended before the first began, {marks:?}");
    };
    let tail = span_of(span);
    writeln!(
        io::stderr(),
        "tail ends at {tail:?}, marks {marks:?}, {delivery}"
    )
    .unwrap();
    assert!(
        tail <= TAIL_DEADLINE,
        "late anchor lost the last word at {TAIL_DEADLINE:?}, it ended at {tail:?}, {marks:?} ({delivery})"
    );
    assert!(
        tail >= TAIL_FLOOR,
        "catch-up dropped audio between the words, the tail ended at {tail:?}, {marks:?} ({delivery})"
    );
    fixture.finish();
    None
}
