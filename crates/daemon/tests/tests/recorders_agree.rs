//! When two recordings of the daemon's node are one hearing, by the samples alone.

use std::f64::consts::TAU;

use pods_samples::opus::MARK_HZ;

use super::super::support::dictation::SERVER_MIN_QUANTUM;
use super::super::support::recording::{
    CaptureError, Counts, GraphDelivery, RECORDER_RATE, WINDOW, dictation_marks, frames,
    judge_capture, recorders_disagree, retry_rig_miss, span_of,
};

/// The silence before the first word, on a whole 2.5 ms analysis window of the capture's grid.
const LEAD: usize = 1_000;
/// Three 20 ms frames of the mark at 16 kHz.
const WORD: usize = 960;
/// The silence between the words, so the last starts at 10,020, half a window into one of the capture's windows.
const BETWEEN: usize = 8_060;
const TAIL: usize = 1_600;
/// One 20 ms graph cycle at 16 kHz.
const CYCLE: usize = 320;
/// Far over the mark floor, which is about 1,300 at the fake's level.
const MARK_AMPLITUDE: f64 = 8_000.0;
const SPLIT_OFFSET: usize = 300;
const SECOND_WORD: usize = LEAD.saturating_add(WORD).saturating_add(BETWEEN);
/// Both recorders 5 % short of wall time, more than the reader can catch up.
const STARVED: GraphDelivery = GraphDelivery {
    capture: (950, 1_000),
    witness: (950, 1_000),
    ..GraphDelivery::FULL
};
/// Both recorders 200 frames short, more than one 512-frame cycle and under the starvation bound.
const LOST_A_CYCLE: GraphDelivery = GraphDelivery {
    capture: (9_800, 10_000),
    witness: (9_800, 10_000),
    ..GraphDelivery::FULL
};

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a sine inside full scale, rounded to a sample value"
)]
fn mark(samples: usize) -> Vec<i16> {
    let step = TAU * f64::from(MARK_HZ) / f64::from(RECORDER_RATE);
    (0..samples)
        .map(|at| (MARK_AMPLITUDE * (step * f64::from(u32::try_from(at).unwrap())).sin()) as i16)
        .collect()
}

/// Two words `between` samples apart as the daemon's node gives them, from the capture's first sample.
fn words(between: usize) -> Vec<i16> {
    [
        vec![0; LEAD],
        mark(WORD),
        vec![0; between],
        mark(WORD),
        vec![0; TAIL],
    ]
    .concat()
}

fn heard() -> Vec<i16> {
    words(BETWEEN)
}

fn half_window_frames() -> usize {
    frames(WINDOW) / 2
}

/// The same hearing in a witness that began half a window before the capture.
fn witnessed(heard: &[i16]) -> Vec<i16> {
    std::iter::repeat_n(0, half_window_frames())
        .chain(heard.iter().copied())
        .collect()
}

#[test]
fn one_hearing_agrees() {
    let heard = heard();
    assert_eq!(recorders_disagree(&heard, &witnessed(&heard)), None);
}

#[test]
fn a_stop_inside_the_last_word_cuts_both_alike() {
    const CUT: usize = 10_500;
    let heard = heard();
    assert_eq!(recorders_disagree(&heard[..CUT], &witnessed(&heard)), None);
}

#[test]
fn a_gap_inside_a_word_that_one_grid_sees_is_no_rig_miss() {
    // One whole window of the capture's grid, which is half of each of two windows on the witness's.
    const GAP: std::ops::Range<usize> = 1_120..1_160;
    let mut heard = heard();
    heard[GAP].fill(0);
    assert_eq!(recorders_disagree(&heard, &witnessed(&heard)), None);
}

#[test]
fn a_word_starting_at_the_stop_is_no_rig_miss() {
    // The capture keeps 40 samples of the last word: one window of its grid counts, none of the witness's ends inside the span.
    const CUT: usize = 10_060;
    let heard = heard();
    assert_eq!(recorders_disagree(&heard[..CUT], &witnessed(&heard)), None);
}

#[test]
fn every_stop_across_the_last_word_agrees() {
    // From a window before the last word to one past its end, so every phase of both grids meets the cut.
    const CUTS: std::ops::RangeInclusive<usize> = 9_980..=11_020;
    let heard = heard();
    let witnessed = witnessed(&heard);
    let half_window = half_window_frames();
    for cut in CUTS {
        let detail = recorders_disagree(&heard[..cut], &witnessed);
        assert_eq!(detail, None, "a capture stopped at {cut}");
        // A capture that began first leaves the witness's grid the later end, so the witness may hold the mark more.
        let early = &witnessed[..cut.saturating_add(half_window)];
        let detail = recorders_disagree(early, &heard);
        assert_eq!(detail, None, "a capture that began first stopped at {cut}");
    }
}

#[test]
fn a_late_word_with_stops_a_cycle_apart_is_judged() {
    // The words then span 21,480 samples, 1.3425 s, past the 1.277 s tail deadline the capture is judged by.
    const LATE: usize = 19_560;
    let heard = words(LATE);
    let end = heard.len().saturating_sub(TAIL);
    let early = end.saturating_sub(CYCLE);
    let detail = recorders_disagree(&heard[..end], &witnessed(&heard[..early]));
    assert_eq!(detail, None, "the witness stopped a cycle early");
    let detail = recorders_disagree(&heard[..early], &witnessed(&heard[..end]));
    assert_eq!(detail, None, "the capture stopped a cycle early");
}

#[test]
fn a_cycle_the_capture_lost_is_a_rig_miss() {
    let lost = words(BETWEEN.saturating_sub(CYCLE));
    assert!(recorders_disagree(&lost, &witnessed(&heard())).is_some());
}

type Judged = Result<Vec<std::ops::Range<usize>>, CaptureError>;

fn holed(at: usize, length: usize) -> Vec<i16> {
    hole(heard(), at, length)
}

fn hole(mut samples: Vec<i16>, at: usize, length: usize) -> Vec<i16> {
    samples[at..at.saturating_add(length)].fill(0);
    samples
}

fn judged(samples: &[i16], delivery: GraphDelivery, counts: Counts, log: &str) -> Judged {
    judge_capture(
        samples,
        &witnessed(samples),
        &[span_of(WORD); 2],
        delivery,
        counts,
        log,
    )
}

fn judged_apart(capture: &[i16], witness: &[i16]) -> Judged {
    judged_apart_on(capture, witness, GraphDelivery::FULL)
}

fn judged_apart_on(capture: &[i16], witness: &[i16], delivery: GraphDelivery) -> Judged {
    judge_capture(
        capture,
        &witnessed(witness),
        &[span_of(WORD); 2],
        delivery,
        Counts::default(),
        "",
    )
}

fn is_rig_miss(result: &Judged, class: &str) -> bool {
    matches!(result, Err(CaptureError::RigMiss(detail)) if detail.starts_with(class))
}

fn is_daemon_fault(result: &Judged) -> bool {
    let fault = "both recorders failed";
    matches!(result, Err(CaptureError::DaemonFault(detail)) if detail.starts_with(fault))
}

fn is_timing_miss(detail: Option<&str>) -> bool {
    detail.is_some_and(|detail| detail.starts_with("the rig missed its timing"))
}

#[test]
#[should_panic(expected = "attempt 1: both recorders failed")]
fn a_cut_both_recorders_heard_fails_on_the_first_attempt() {
    let cut = holed(LEAD.saturating_add(WORD).saturating_sub(CYCLE), CYCLE);
    let mut ran = false;
    retry_rig_miss(|| {
        assert!(
            !std::mem::replace(&mut ran, true),
            "a shared cut was retried"
        );
        judged(&cut, LOST_A_CYCLE, Counts::default(), "").err()
    });
}

#[test]
fn a_route_timeout_in_the_daemon_log_is_a_rig_miss() {
    let log = "mic: recorder linked\nmic: route unknown after 101 ms, dictation\n";
    let result = judged(&heard(), GraphDelivery::FULL, Counts::default(), log);
    assert!(is_rig_miss(&result, "setup race"), "intact run: {result:?}");
    let cut = holed(LEAD.saturating_add(WORD).saturating_sub(CYCLE), CYCLE);
    let result = judged(&cut, GraphDelivery::FULL, Counts::default(), log);
    assert!(is_rig_miss(&result, "setup race"), "cut run: {result:?}");
}

#[test]
fn a_starved_graph_never_passes_and_never_blames_the_daemon() {
    let result = judged(&heard(), STARVED, Counts::default(), "");
    assert!(
        is_rig_miss(&result, "graph starved"),
        "starved intact run: {result:?}"
    );
    let cut = holed(LEAD.saturating_add(WORD).saturating_sub(CYCLE), CYCLE);
    let result = judged(&cut, STARVED, Counts::default(), "");
    assert!(
        is_rig_miss(&result, "graph starved"),
        "starved cut run: {result:?}"
    );
}

#[test]
fn the_starvation_bound_is_the_catch_up_rate_on_both_recorders() {
    let at_bound = GraphDelivery {
        capture: (955, 1_000),
        witness: (955, 1_000),
        ..GraphDelivery::FULL
    };
    let past_bound = GraphDelivery {
        capture: (954, 1_000),
        witness: (954, 1_000),
        ..GraphDelivery::FULL
    };
    let one_starved = GraphDelivery {
        capture: (900, 1_000),
        ..GraphDelivery::FULL
    };
    let intact = heard();
    let result = judged(&intact, at_bound, Counts::default(), "");
    assert!(
        matches!(&result, Ok(marks) if *marks == dictation_marks(&intact)),
        "4.5 %: {result:?}"
    );
    let result = judged(&intact, past_bound, Counts::default(), "");
    assert!(is_rig_miss(&result, "graph starved"), "4.6 %: {result:?}");
    let result = judged(&intact, one_starved, Counts::default(), "");
    assert!(result.is_ok(), "only the capture short: {result:?}");
    let witness_starved = GraphDelivery {
        witness: (900, 1_000),
        ..GraphDelivery::FULL
    };
    let result = judged(&intact, witness_starved, Counts::default(), "");
    assert!(result.is_ok(), "only the witness short: {result:?}");
}

#[test]
#[should_panic(expected = "attempt 2: the case did not run: graph starved")]
fn two_starved_attempts_fail_as_did_not_run() {
    let heard = heard();
    retry_rig_miss(|| judged(&heard, STARVED, Counts::default(), "").err());
}

#[test]
fn a_one_quantum_shared_gap_after_a_lost_cycle_is_a_rig_miss_on_every_grid() {
    const QUANTUM_SAMPLES: [usize; 2] = [170, 171];
    for shift in 0..frames(WINDOW) {
        for hole in QUANTUM_SAMPLES {
            let at = LEAD.saturating_add(SPLIT_OFFSET).saturating_add(shift);
            let result = judged(&holed(at, hole), LOST_A_CYCLE, Counts::default(), "");
            assert!(
                is_rig_miss(&result, "one-quantum shared graph gap"),
                "hole {hole} at {at}: {result:?}"
            );
        }
    }
}

#[test]
#[should_panic(expected = "attempt 1: both recorders failed")]
fn a_one_quantum_shared_gap_on_a_delivered_graph_fails_on_attempt_one() {
    let split = holed(LEAD.saturating_add(SPLIT_OFFSET), 170);
    let mut ran = false;
    retry_rig_miss(|| {
        assert!(
            !std::mem::replace(&mut ran, true),
            "a gap on a delivered graph was retried"
        );
        judged(&split, GraphDelivery::FULL, Counts::default(), "").err()
    });
}

#[test]
fn a_one_quantum_shared_gap_is_a_rig_miss_only_when_both_recorders_lacked_a_cycle() {
    let short = |missing: usize| (10_000_usize.saturating_sub(missing), 10_000);
    let whole = (10_000, 10_000);
    let split = holed(LEAD.saturating_add(SPLIT_OFFSET), 170);
    let cases = [
        (short(170), short(170), true),
        (short(169), short(170), false),
        (short(170), short(169), false),
        (short(200), whole, false),
        (whole, short(200), false),
    ];
    for (capture, witness, retried) in cases {
        let delivery = GraphDelivery {
            capture,
            witness,
            ..GraphDelivery::FULL
        };
        let result = judged(&split, delivery, Counts::default(), "");
        let class = if retried {
            is_rig_miss(&result, "one-quantum shared graph gap")
        } else {
            is_daemon_fault(&result)
        };
        assert!(
            class,
            "capture {capture:?}, witness {witness:?}: {result:?}"
        );
    }
}

#[test]
fn a_one_quantum_shared_gap_with_any_counter_is_a_daemon_fault() {
    let one = |pick: usize| Counts {
        underruns: u64::from(pick == 0),
        concealed: u64::from(pick == 1),
        decode_errors: u64::from(pick == 2),
        limited: u64::from(pick == 3),
        nonfinite: u64::from(pick == 4),
    };
    let split = holed(LEAD.saturating_add(SPLIT_OFFSET), 170);
    for pick in 0..5 {
        let result = judged(&split, LOST_A_CYCLE, one(pick), "");
        assert!(is_daemon_fault(&result), "{:?}: {result:?}", one(pick));
    }
}

#[test]
fn a_shared_gap_shorter_or_longer_than_one_quantum_is_a_daemon_fault() {
    // At this offset a 100-sample hole reads as 80 on the grid and a 220-sample one as 200.
    const HOLES: [usize; 3] = [100, 220, CYCLE];
    for hole in HOLES {
        let split = holed(LEAD.saturating_add(SPLIT_OFFSET), hole);
        let result = judged(&split, LOST_A_CYCLE, Counts::default(), "");
        assert!(is_daemon_fault(&result), "hole {hole}: {result:?}");
    }
}

#[test]
fn on_the_server_quantum_only_a_2048_frame_hole_is_a_rig_miss() {
    const SERVER_QUANTUM_SAMPLES: usize = 683;
    const EARLY_OFFSET: usize = 140;
    let lost = GraphDelivery {
        capture: (29_300, 30_000),
        witness: (29_300, 30_000),
        min_quantum: SERVER_MIN_QUANTUM,
    };
    let short = holed(LEAD.saturating_add(SPLIT_OFFSET), 170);
    let result = judged(&short, lost, Counts::default(), "");
    assert!(is_daemon_fault(&result), "170 samples: {result:?}");
    let long = holed(LEAD.saturating_add(EARLY_OFFSET), SERVER_QUANTUM_SAMPLES);
    let result = judged(&long, lost, Counts::default(), "");
    assert!(
        is_rig_miss(&result, "one-quantum shared graph gap"),
        "683 samples: {result:?}"
    );
}

#[test]
fn a_word_only_the_capture_lost_part_of_is_a_rig_miss() {
    let cut = holed(LEAD.saturating_add(WORD).saturating_sub(CYCLE), CYCLE);
    let result = judged_apart(&cut, &heard());
    assert!(is_rig_miss(&result, "only capture failed"), "{result:?}");
}

#[test]
fn a_word_only_the_witness_lost_is_a_rig_miss() {
    let silent = holed(LEAD.saturating_add(WORD).saturating_add(BETWEEN), WORD);
    let result = judged_apart(&heard(), &silent);
    assert!(is_rig_miss(&result, "only witness failed"), "{result:?}");
}

#[test]
fn whole_marks_the_recorders_heard_apart_are_a_rig_miss() {
    let lost = words(BETWEEN.saturating_sub(CYCLE));
    let result = judged_apart(&lost, &heard());
    assert!(
        is_rig_miss(&result, "the rig missed its timing"),
        "{result:?}"
    );
}

#[test]
fn a_clean_first_attempt_runs_once() {
    let heard = heard();
    let mut runs = 0_u32;
    retry_rig_miss(|| {
        runs = runs.saturating_add(1);
        judged(&heard, GraphDelivery::FULL, Counts::default(), "").err()
    });
    assert_eq!(runs, 1);
}

#[test]
fn a_rig_miss_then_a_clean_attempt_passes_on_the_second() {
    let heard = heard();
    let mut runs = 0_u32;
    retry_rig_miss(|| {
        runs = runs.saturating_add(1);
        let delivery = if runs == 1 {
            STARVED
        } else {
            GraphDelivery::FULL
        };
        judged(&heard, delivery, Counts::default(), "").err()
    });
    assert_eq!(runs, 2);
}

#[test]
#[should_panic(expected = "attempt 2: both recorders failed")]
fn a_rig_miss_then_a_daemon_fault_fails_on_the_second_attempt() {
    let heard = heard();
    let cut = holed(LEAD.saturating_add(WORD).saturating_sub(CYCLE), CYCLE);
    let mut runs = 0_u32;
    retry_rig_miss(|| {
        runs = runs.saturating_add(1);
        let (samples, delivery) = if runs == 1 {
            (&heard, STARVED)
        } else {
            (&cut, LOST_A_CYCLE)
        };
        judged(samples, delivery, Counts::default(), "").err()
    });
}

#[test]
fn a_cut_beside_a_recorder_that_counted_no_wall_time_is_a_daemon_fault() {
    let cut = holed(LEAD.saturating_add(WORD).saturating_sub(CYCLE), CYCLE);
    let (none, short) = ((0, 0), (900, 1_000));
    for (capture, witness) in [(none, short), (short, none)] {
        let delivery = GraphDelivery {
            capture,
            witness,
            ..GraphDelivery::FULL
        };
        let result = judged(&cut, delivery, Counts::default(), "");
        assert!(
            is_daemon_fault(&result),
            "capture {capture:?}, witness {witness:?}: {result:?}"
        );
    }
}

#[test]
fn a_word_one_window_over_the_floor_is_whole_and_one_under_is_cut() {
    // The floor is 792 samples: these tail cuts leave the capture's first mark 800 and 760 long.
    const OVER: usize = 160;
    const UNDER: usize = 200;
    let end = LEAD.saturating_add(WORD);
    let over = holed(end.saturating_sub(OVER), OVER);
    let result = judged(&over, GraphDelivery::FULL, Counts::default(), "");
    assert!(
        matches!(&result, Ok(marks) if *marks == dictation_marks(&over)),
        "800 samples: {result:?}"
    );
    let under = holed(end.saturating_sub(UNDER), UNDER);
    let result = judged(&under, GraphDelivery::FULL, Counts::default(), "");
    assert!(
        is_rig_miss(&result, "only capture failed"),
        "760 samples: {result:?}"
    );
}

#[test]
fn a_route_the_daemon_decided_is_no_setup_race() {
    let log = "mic: recorder linked\nmic: route dictation (1 recorders)\n";
    let intact = heard();
    let result = judged(&intact, GraphDelivery::FULL, Counts::default(), log);
    assert!(
        matches!(&result, Ok(marks) if *marks == dictation_marks(&intact)),
        "intact run: {result:?}"
    );
    let cut = holed(LEAD.saturating_add(WORD).saturating_sub(CYCLE), CYCLE);
    let result = judged(&cut, LOST_A_CYCLE, Counts::default(), log);
    assert!(is_daemon_fault(&result), "cut run: {result:?}");
}

#[test]
fn a_word_lost_beside_a_one_quantum_shared_gap_is_a_daemon_fault() {
    let split = holed(LEAD.saturating_add(SPLIT_OFFSET), 170);
    let gone = hole(split.clone(), SECOND_WORD, WORD);
    let tail = SECOND_WORD.saturating_add(WORD).saturating_sub(CYCLE);
    let cut = hole(split.clone(), tail, CYCLE);
    let cases = [
        ("both lost the second word", &gone, &gone),
        ("both cut the second word", &cut, &cut),
        ("only the capture lost it", &gone, &split),
        ("only the witness lost it", &split, &gone),
    ];
    for (case, capture, witness) in cases {
        let result = judged_apart_on(capture, witness, LOST_A_CYCLE);
        assert!(is_daemon_fault(&result), "{case}: {result:?}");
    }
}

#[test]
fn one_quantum_gaps_in_different_words_or_numbers_are_a_daemon_fault() {
    let first = holed(LEAD.saturating_add(SPLIT_OFFSET), 170);
    let second_at = SECOND_WORD.saturating_add(SPLIT_OFFSET);
    let second = holed(second_at, 170);
    let both = hole(first.clone(), second_at, 170);
    let cases = [
        ("in different words", &first, &second),
        ("in different words, swapped", &second, &first),
        ("one more in the capture", &both, &first),
        ("one more in the witness", &first, &both),
    ];
    for (case, capture, witness) in cases {
        let result = judged_apart_on(capture, witness, LOST_A_CYCLE);
        assert!(is_daemon_fault(&result), "{case}: {result:?}");
    }
}

#[test]
fn one_quantum_gaps_are_one_shared_gap_only_within_ten_ms() {
    // On the witness's grid a hole 160 samples later reads 160 later, and one 180 later reads 200 later.
    const NEAR: usize = 160;
    const FAR: usize = 180;
    let at = LEAD.saturating_add(SPLIT_OFFSET);
    let first = holed(at, 170);
    let near = holed(at.saturating_add(NEAR), 170);
    let result = judged_apart_on(&first, &near, LOST_A_CYCLE);
    assert!(
        is_rig_miss(&result, "one-quantum shared graph gap"),
        "{NEAR} apart: {result:?}"
    );
    let far = holed(at.saturating_add(FAR), 170);
    let result = judged_apart_on(&first, &far, LOST_A_CYCLE);
    assert!(is_daemon_fault(&result), "{FAR} apart: {result:?}");
}

#[test]
fn recorders_that_began_a_cycle_apart_agree() {
    let heard = heard();
    let later = [&[0; CYCLE][..], &witnessed(&heard)[..]].concat();
    assert_eq!(recorders_disagree(&heard, &later), None, "witness first");
    let later = [&[0; CYCLE][..], &heard[..]].concat();
    assert_eq!(
        recorders_disagree(&later, &witnessed(&heard)),
        None,
        "capture first"
    );
}

#[test]
fn a_gap_inside_a_word_closes_only_up_to_ten_ms_on_each_grid() {
    // The capture's grid reads these holes as 120 and 160 samples, the witness's as 160 and 200.
    const CLOSED: usize = 170;
    const SPLIT: usize = 210;
    let at = LEAD.saturating_add(SPLIT_OFFSET);
    let closed = holed(at, CLOSED);
    let detail = recorders_disagree(&closed, &witnessed(&closed));
    assert_eq!(detail, None, "{CLOSED} samples");
    let split = holed(at, SPLIT);
    let detail = recorders_disagree(&split, &witnessed(&split));
    assert!(
        is_timing_miss(detail.as_deref()),
        "{SPLIT} samples: {detail:?}"
    );
}

#[test]
fn a_word_only_one_recorder_heard_is_a_rig_miss() {
    let heard = heard();
    let lost = holed(SECOND_WORD, WORD);
    let detail = recorders_disagree(&heard, &witnessed(&lost));
    assert!(
        is_timing_miss(detail.as_deref()),
        "capture only: {detail:?}"
    );
    let detail = recorders_disagree(&lost, &witnessed(&heard));
    assert!(
        is_timing_miss(detail.as_deref()),
        "witness only: {detail:?}"
    );
}

#[test]
fn a_mark_only_one_recorder_holds_passes_only_within_ten_ms_of_the_stop() {
    // The capture's last mark starts at 10,000, and the witness lost the cycle where that word began.
    const AT_BOUND: usize = 10_160;
    let heard = heard();
    let lost = witnessed(&holed(SECOND_WORD, CYCLE));
    let detail = recorders_disagree(&heard[..AT_BOUND], &lost);
    assert_eq!(detail, None, "160 samples before the stop");
    let detail = recorders_disagree(&heard[..AT_BOUND.saturating_add(1)], &lost);
    assert!(is_timing_miss(detail.as_deref()), "161 samples: {detail:?}");
}

#[test]
fn a_word_placed_over_ten_ms_off_at_either_end_is_a_rig_miss() {
    // On the witness's grid these holes move its last word's start 160 and 200 samples late, and its end 160 and 200 early.
    let end = SECOND_WORD.saturating_add(WORD);
    let cases = [
        (SECOND_WORD, 120, false),
        (SECOND_WORD, 160, true),
        (end.saturating_sub(160), 160, false),
        (end.saturating_sub(200), 200, true),
    ];
    let heard = heard();
    for (at, length, apart) in cases {
        let detail = recorders_disagree(&heard, &witnessed(&holed(at, length)));
        let class = if apart {
            is_timing_miss(detail.as_deref())
        } else {
            detail.is_none()
        };
        assert!(class, "hole of {length} at {at}: {detail:?}");
    }
}

fn with_burst() -> Vec<i16> {
    [heard(), mark(WORD), vec![0; TAIL]].concat()
}

#[test]
fn a_whole_word_both_recorders_heard_after_the_last_is_a_daemon_fault() {
    let burst = with_burst();
    let result = judged(&burst, GraphDelivery::FULL, Counts::default(), "");
    let leading = "both recorders failed: capture: expected 2 marks, detected 3";
    assert!(
        matches!(&result, Err(CaptureError::DaemonFault(detail)) if detail.starts_with(leading)),
        "{result:?}"
    );
}

#[test]
fn a_whole_word_one_recorder_heard_after_the_last_is_a_rig_miss() {
    let burst = with_burst();
    let quiet = hole(burst.clone(), heard().len(), WORD);
    let result = judged_apart(&burst, &quiet);
    assert!(
        is_rig_miss(&result, "only capture failed: expected 2 marks, detected 3"),
        "capture only: {result:?}"
    );
    let result = judged_apart(&quiet, &burst);
    assert!(
        is_rig_miss(&result, "only witness failed: expected 2 marks, detected 3"),
        "witness only: {result:?}"
    );
}

#[test]
fn the_evidence_keeps_the_mark_at_the_stop_of_a_recorder_two_marks_ahead() {
    // Beside a recorder that heard nothing, the other stops 160 samples into its last mark, which starts 9,000 after its first.
    const AT_STOP: usize = 10_160;
    const MARKS: &str = "[0..960, 9000..9160]";
    let heard = heard();
    let silent = vec![0_i16; heard.len()];
    let capture_ahead = recorders_disagree(&heard[..AT_STOP], &silent);
    let listed = format!("the capture heard marks at {MARKS} ");
    assert!(
        is_timing_miss(capture_ahead.as_deref())
            && capture_ahead
                .as_deref()
                .is_some_and(|detail| detail.contains(&listed)),
        "capture ahead: {capture_ahead:?}"
    );
    let witness_ahead = recorders_disagree(&silent, &heard[..AT_STOP]);
    let listed = format!("the witness at {MARKS}");
    assert!(
        is_timing_miss(witness_ahead.as_deref())
            && witness_ahead
                .as_deref()
                .is_some_and(|detail| detail.ends_with(&listed)),
        "witness ahead: {witness_ahead:?}"
    );
}
