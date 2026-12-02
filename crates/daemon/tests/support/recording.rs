//! What a recorder on the daemon's node heard of the fake pods: the tone the decoder makes of their units, the counters the status folds, and the rig's own timing.

use std::f64::consts::{PI, SQRT_2, TAU};
use std::ops::Range;
use std::time::{Duration, Instant};

use pods_fake::uplink::{DEFAULT_LEVEL, MARK_LINE, PERIOD, TONE_LINE, Uplink};
use pods_mic::decode::{Decoded, Decoder};
use pods_mic::level::MIC_GAIN_DB;
use pods_mic::{CATCH_UP_BASE, CATCH_UP_FULL, OPENING_MAX_PPM, RATE_HZ, SAMPLES_PER_UNIT};
use pods_pwrig::{Process, Recorder, Server, write_wav};
use pods_samples::uplink::tone_unit;
use serde_json::Value;

use super::dictation::{GRAPH_RATE, RECORDER_QUANTUM, SERVER_MIN_QUANTUM};
use super::rig::Rig;
use super::{Daemon, HANG_LIMIT, wait_for};

/// Superwhisper's recorder takes 16 kHz.
pub(crate) const RECORDER_RATE: u32 = 16_000;
/// The largest gap between two packets seen from real pods.
pub(crate) const WORST_GAP: Duration = Duration::from_millis(72);
/// A window short enough to place a marked packet within a few ms, long enough to tell two lines a kilohertz apart.
pub(crate) const WINDOW: Duration = Duration::from_micros(2500);
/// Units decoded for the tone's own level: far more than the decoder's start.
const OWN_UNITS: usize = 300;
/// The decoder's start, left out of its own level.
const OWN_SETTLE_UNITS: usize = 4;
const MICROS_PER_SECOND: u64 = 1_000_000;
const PARTS_PER_MILLION: f64 = 1e6;

/// The node name the stock player takes.
const PLAYER: &str = "pw-play";

/// A stock player and its recorder on the same graph as the daemon's node.
pub(crate) struct Pace<'server> {
    pub(crate) player: Process<'server>,
    pub(crate) recorder: Recorder<'server>,
}

/// Starts the player on `span` of silence to measure the graph's pace.
pub(crate) fn pace<'server>(rig: &Rig, server: &'server Server, span: Duration) -> Pace<'server> {
    record_stock_player(rig, server, RECORDER_RATE, &vec![0_i16; frames(span)])
}

/// Records the given WAV through the stock player and a separate 48 kHz recorder.
pub(crate) fn record_stock_player<'server>(
    rig: &Rig,
    server: &'server Server,
    rate: u32,
    samples: &[i16],
) -> Pace<'server> {
    let dir = rig.session().dir.path();
    let file = dir.join("pace.wav");
    write_wav(&file, rate, samples);
    let recorder = Recorder::control(server, PLAYER, &dir.join("pace-recorded.wav"));
    let player = server.play(&file);
    server.link(PLAYER, recorder.node());
    Pace { player, recorder }
}

/// The span `frames` of a recorder at `rate` hold.
pub(crate) fn span_at(frames: u64, rate: u32) -> Duration {
    let micros = frames
        .saturating_mul(MICROS_PER_SECOND)
        .checked_div(u64::from(rate))
        .unwrap();
    Duration::from_micros(micros)
}

/// The counts the status folds at a phase change and when a recorder leaves.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) underruns: u64,
    pub(crate) concealed: u64,
    pub(crate) decode_errors: u64,
    pub(crate) limited: u64,
    pub(crate) nonfinite: u64,
}

pub(crate) fn counts(status: &Value) -> Counts {
    let count = |key: &str| {
        status[key]
            .as_u64()
            .unwrap_or_else(|| panic!("{key} in {status}"))
    };
    Counts {
        underruns: count("mic_underruns"),
        concealed: count("mic_concealed"),
        decode_errors: count("mic_decode_errors"),
        limited: count("mic_limited"),
        nonfinite: count("mic_nonfinite"),
    }
}

/// How the line a leaving recorder is logged with starts.
pub(crate) const LEFT: &str = "mic: recorder left (this span: underruns ";

/// Waits for the recorder's departure log and checks its counters against status.
pub(crate) fn assert_left_counts(
    daemon: &Daemon,
    status: &Value,
    index: usize,
    [underruns, concealed, limited]: [u64; 3],
) {
    let line = wait_for("the recorder left line", || {
        daemon
            .log()
            .lines()
            .filter(|line| line.starts_with(LEFT))
            .nth(index)
            .map(str::to_owned)
    });
    let peak = status["mic_span_peak_dbfs"]
        .as_f64()
        .map_or_else(|| "silence".to_owned(), |peak| format!("{peak:.1} dBFS"));
    assert_eq!(
        line,
        format!(
            "{LEFT}{underruns}, concealed {concealed}, limited {limited}, accepted SDUs {}, run restarts {}, Gone frames {}, decoded peak {peak})",
            status["mic_span_sdus"], status["mic_span_restarts"], status["mic_span_gone_frames"]
        )
    );
}

/// The counts once the last recorder has left and the status folded them, printed for the run's record.
#[expect(clippy::print_stderr, reason = "the run's record of the counters")]
pub(crate) fn counts_after_leaving(rig: &Rig) -> Counts {
    let counted =
        counts(&rig.wait_status("the recorder gone", |status| status["mic"] != "recording"));
    eprintln!("the status counts after the recorder left: {counted:?}");
    counted
}

/// The pitch of steady units at `line`: one line above it, as the decoder's frame places it.
pub(crate) fn line_hz(line: u16) -> f64 {
    let lines_per_second = f64::from(RATE_HZ) / f64::from(2 * SAMPLES_PER_UNIT);
    f64::from(line.saturating_add(1)) * lines_per_second
}

/// What the decoder itself makes of the fake's units at `level`, past its start.
pub(crate) fn decoded_tone(level: u8) -> Vec<f32> {
    let mut decoder = Decoder::new().unwrap();
    let unit = tone_unit(TONE_LINE, level);
    let mut tone = Vec::new();
    for at in 0..OWN_UNITS {
        let Decoded::Samples(frame) = decoder.unit(&unit) else {
            panic!("the decoder refused a tone unit");
        };
        if at >= OWN_SETTLE_UNITS {
            tone.extend_from_slice(frame);
        }
    }
    tone
}

/// The level of `samples`, each a part of full scale, in dBFS.
pub(crate) fn rms_dbfs(samples: impl ExactSizeIterator<Item = f64>) -> f64 {
    let count = f64::from(u32::try_from(samples.len()).unwrap());
    let power: f64 = samples.map(|sample| sample.powi(2)).sum();
    10.0 * (power / count).log10()
}

/// The fixed gain the node gives every sample, as a factor.
fn gain() -> f64 {
    10_f64.powf(f64::from(MIC_GAIN_DB) / 20.0)
}

/// The peak, of full scale, of the tone a recorder gets of the fake's units at their default level: the decoder's own, raised by the gain, which leaves it under the limiter's knee.
pub(crate) fn own_amplitude() -> f64 {
    let tone = decoded_tone(DEFAULT_LEVEL);
    let level = rms_dbfs(tone.iter().map(|&sample| f64::from(sample)));
    10_f64.powf(level / 20.0) * SQRT_2 * gain()
}

/// The largest step the decoder's own tone can take from one sample to the next at the recorder's rate, 1 dB louder: a step to zero is more than twice it.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a step inside full scale, rounded up to the next sample value"
)]
pub(crate) fn tone_step_bound() -> u16 {
    let one_db = 10_f64.powf(1.0 / 20.0);
    let per_sample = PI * line_hz(TONE_LINE) / f64::from(RECORDER_RATE);
    let step = 2.0 * per_sample.sin() * own_amplitude() * one_db * f64::from(i16::MAX);
    step.ceil() as u16
}

/// The frames `span` holds at the recorder's rate.
pub(crate) fn frames(span: Duration) -> usize {
    frames_at(span, RECORDER_RATE)
}

/// The frames `span` holds at `rate`.
pub(crate) fn frames_at(span: Duration, rate: u32) -> usize {
    let micros = u64::try_from(span.as_micros()).unwrap();
    usize::try_from(micros.saturating_mul(u64::from(rate)) / MICROS_PER_SECOND).unwrap()
}

/// Where the recording's first sample that is not zero is.
pub(crate) fn first_sound(samples: &[i16]) -> usize {
    samples
        .iter()
        .position(|&sample| sample != 0)
        .unwrap_or_else(|| panic!("the recording of {} samples is silent", samples.len()))
}

/// The longest run of exact zeros after the first sound and before the last.
pub(crate) fn longest_zero_run(samples: &[i16]) -> usize {
    let last = samples.iter().rposition(|&sample| sample != 0).unwrap_or(0);
    let sounding = samples.get(first_sound(samples)..=last).unwrap_or_default();
    let zeros = sounding.split(|&sample| sample != 0);
    zeros.map(<[i16]>::len).max().unwrap_or(0)
}

/// The largest step from one sample to the next in `samples`.
pub(crate) fn largest_step(samples: &[i16]) -> u16 {
    let steps = samples
        .array_windows::<2>()
        .map(|[before, after]| after.abs_diff(*before));
    steps.max().unwrap_or(0)
}

/// The windows, as ranges of samples, where the marked line is louder than the tone's and than a quarter of the tone's own amplitude, so a gap's quiet counts as neither.
pub(crate) fn marked(samples: &[i16]) -> Vec<Range<usize>> {
    marked_at(samples, own_amplitude(), |chunk| {
        (
            power_at(chunk, line_hz(MARK_LINE)),
            power_at(chunk, line_hz(TONE_LINE)),
        )
    })
}

pub(crate) fn dictation_marks(samples: &[i16]) -> Vec<Range<usize>> {
    use pods_samples::opus::{MARK_HZ, TONE_DBFS, TONE_HZ};

    let peak = 10_f64.powf(f64::from(TONE_DBFS) / 20.0) * gain();
    marked_at(samples, peak, |chunk| {
        let power = |pitch| power_at(chunk, pitch).max(power_at(chunk, pitch * OPENING_RATIO));
        (power(f64::from(MARK_HZ)), power(f64::from(TONE_HZ)))
    })
}

fn marked_at(
    samples: &[i16],
    peak: f64,
    powers: impl Fn(&[i16]) -> (f64, f64),
) -> Vec<Range<usize>> {
    let window = frames(WINDOW);
    let width = f64::from(u32::try_from(window).unwrap());
    let floor = (peak * f64::from(i16::MAX) * width / 8.0).powi(2);
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (index, chunk) in samples.chunks_exact(window).enumerate() {
        let (mark, tone) = powers(chunk);
        if mark <= floor || mark <= tone {
            continue;
        }
        let start = index.saturating_mul(window);
        match runs.last_mut() {
            Some(run) if run.end == start => run.end = start.saturating_add(window),
            _ => runs.push(start..start.saturating_add(window)),
        }
    }
    runs
}

/// The power of `samples` at `hz`, by one Goertzel pass.
fn power_at(samples: &[i16], hz: f64) -> f64 {
    let coefficient = 2.0 * (TAU * hz / f64::from(RECORDER_RATE)).cos();
    let (mut before, mut last) = (0.0, 0.0);
    for &sample in samples {
        let next = f64::from(sample) + coefficient * last - before;
        (before, last) = (last, next);
    }
    last * last + before * before - coefficient * last * before
}

/// How far apart two recordings of one node may place a mark: 10 ms covers two analysis grids, and a lost 512-frame cycle (170 samples) can read as 160 and pass.
const SAME_PLACE: Duration = Duration::from_millis(10);
#[expect(clippy::as_conversions, reason = "a const context has no `From`")]
const MAX_RECOVERABLE_DEFICIT: f64 =
    (CATCH_UP_FULL as f64 - CATCH_UP_BASE as f64) / CATCH_UP_BASE as f64;
/// The recorder samples one graph cycle holds, rounded down and up; `PipeWire` rounds the minimum quantum down to a power of two (`clock.power-of-two-quantum`).
#[expect(clippy::as_conversions, reason = "a const context has no `From`")]
const fn one_quantum(min_quantum: u32) -> (usize, usize) {
    let cycle = 2_usize.saturating_pow(min_quantum.ilog2());
    let samples = cycle.saturating_mul(RECORDER_RATE as usize);
    let rate = GRAPH_RATE as usize;
    (samples.div_euclid(rate), samples.div_ceil(rate))
}
const _: () = assert!(matches!(one_quantum(RECORDER_QUANTUM), (170, 171)));
const _: () = assert!(matches!(one_quantum(SERVER_MIN_QUANTUM), (682, 683)));
const ROUTE_UNKNOWN_PREFIX: &str = "mic: route unknown after ";
const PERCENT_SCALE: f64 = 100.0;

#[derive(Debug, Clone, Copy)]
pub(crate) struct GraphDelivery {
    pub(crate) capture: (usize, usize),
    pub(crate) witness: (usize, usize),
    pub(crate) min_quantum: u32,
}

impl GraphDelivery {
    pub(crate) const FULL: Self = Self {
        capture: (1, 1),
        witness: (1, 1),
        min_quantum: RECORDER_QUANTUM,
    };

    pub(crate) fn deficit(self) -> f64 {
        let ratio = |(delivered, expected): (usize, usize)| {
            if delivered >= expected {
                return 0.0;
            }
            let missing = u32::try_from(expected.saturating_sub(delivered)).unwrap_or(u32::MAX);
            f64::from(missing) / f64::from(u32::try_from(expected).unwrap_or(u32::MAX))
        };
        ratio(self.capture).min(ratio(self.witness))
    }

    /// A cycle the graph lost shows here as at least one quantum.
    pub(crate) fn missing(self) -> usize {
        let missing = |(delivered, expected): (usize, usize)| expected.saturating_sub(delivered);
        missing(self.capture).min(missing(self.witness))
    }

    pub(crate) fn describe(self) -> String {
        format!(
            "graph deficit {:.2}% (capture {}/{}, witness {}/{})",
            self.deficit() * PERCENT_SCALE,
            self.capture.0,
            self.capture.1,
            self.witness.0,
            self.witness.1
        )
    }
}

pub(crate) struct JudgedCapture<'server> {
    capture: Recorder<'server>,
    witness: Recorder<'server>,
    linked: Instant,
    capture_start: u64,
    witness_start: u64,
    paused: Duration,
    min_quantum: u32,
}

#[derive(Debug)]
pub(crate) struct StoppedCapture {
    capture: Vec<i16>,
    witness: Vec<i16>,
    delivery: GraphDelivery,
}

#[derive(Debug)]
pub(crate) struct VerifiedRecording {
    samples: Vec<i16>,
    marks: Vec<Range<usize>>,
    delivery: GraphDelivery,
}

#[derive(Debug)]
pub(crate) enum CaptureError {
    RigMiss(String),
    DaemonFault(String),
}

impl<'server> JudgedCapture<'server> {
    pub(crate) fn new(
        capture: Recorder<'server>,
        witness: Recorder<'server>,
        min_quantum: u32,
    ) -> Self {
        let linked = Instant::now();
        let (capture_start, witness_start) = (capture.frames_on_disk(), witness.frames_on_disk());
        Self {
            capture,
            witness,
            linked,
            capture_start,
            witness_start,
            paused: Duration::ZERO,
            min_quantum,
        }
    }

    pub(crate) fn capture_frames(&self) -> u64 {
        self.capture.frames_on_disk()
    }

    pub(crate) fn record_pause(&mut self, span: Duration) {
        self.paused = self.paused.saturating_add(span);
    }

    pub(crate) fn wait_more(&self, span: Duration) {
        let recorders = [&self.capture, &self.witness];
        let targets = recorders.map(|recorder| {
            usize::try_from(recorder.frames_on_disk())
                .unwrap()
                .saturating_add(frames_at(span, recorder.rate()))
        });
        for (recorder, target) in recorders.into_iter().zip(targets) {
            recorder.wait_frames(target, HANG_LIMIT);
        }
    }

    pub(crate) fn stop(self) -> StoppedCapture {
        let capture_wall = self.linked.elapsed().saturating_sub(self.paused);
        let capture = self.capture.finish();
        let witness_wall = self.linked.elapsed().saturating_sub(self.paused);
        let witness = self.witness.finish();
        let start = |frames: u64| usize::try_from(frames).unwrap_or(usize::MAX);
        let delivery = GraphDelivery {
            capture: (
                capture.len().saturating_sub(start(self.capture_start)),
                frames(capture_wall),
            ),
            witness: (
                witness.len().saturating_sub(start(self.witness_start)),
                frames(witness_wall),
            ),
            min_quantum: self.min_quantum,
        };
        StoppedCapture {
            capture,
            witness,
            delivery,
        }
    }

    pub(crate) fn setup_race(self, reason: &str) -> CaptureError {
        self.timing_miss(&format!("setup race: {reason}"))
    }

    pub(crate) fn timing_miss(self, reason: &str) -> CaptureError {
        let stopped = self.stop();
        let (heard, witnessed) = (
            dictation_marks(&stopped.capture),
            dictation_marks(&stopped.witness),
        );
        CaptureError::RigMiss(format!(
            "{reason}; {}; capture marks {heard:?} ({} samples), witness marks {witnessed:?} ({} samples)",
            stopped.delivery.describe(),
            stopped.capture.len(),
            stopped.witness.len()
        ))
    }
}

impl StoppedCapture {
    pub(crate) fn judge(
        self,
        lengths: &[Duration],
        counts: Counts,
        daemon_log: &str,
    ) -> Result<VerifiedRecording, CaptureError> {
        let marks = judge_capture(
            &self.capture,
            &self.witness,
            lengths,
            self.delivery,
            counts,
            daemon_log,
        )?;
        Ok(VerifiedRecording {
            samples: self.capture,
            marks,
            delivery: self.delivery,
        })
    }
}

impl VerifiedRecording {
    pub(crate) fn samples(&self) -> &[i16] {
        &self.samples
    }

    pub(crate) fn delivery(&self) -> GraphDelivery {
        self.delivery
    }

    pub(crate) fn marks(&self) -> &[Range<usize>] {
        &self.marks
    }
}

/// The fastest rate the reader plays an opening at.
pub(crate) const OPENING_RATIO: f64 = 1.0 + OPENING_MAX_PPM / PARTS_PER_MILLION;

fn mark_problem(marks: &[Range<usize>], lengths: &[Duration]) -> Option<String> {
    const ANALYSIS_SLACK: Duration = Duration::from_millis(5);
    if marks.len() != lengths.len() {
        return Some(format!(
            "expected {} marks, detected {}",
            lengths.len(),
            marks.len()
        ));
    }
    marks.iter().zip(lengths).find_map(|(mark, length)| {
        let minimum = frames(length.div_f64(OPENING_RATIO).saturating_sub(ANALYSIS_SLACK));
        (mark.len() < minimum)
            .then(|| format!("mark was cut: {mark:?}, at least {minimum} samples required"))
    })
}

// Sample input: `mic: route unknown after 101 ms, dictation`.
fn route_unknown_line(daemon_log: &str) -> Option<&str> {
    daemon_log
        .lines()
        .find(|line| line.starts_with(ROUTE_UNKNOWN_PREFIX))
}

type MarkGap = (usize, usize, usize);

fn bridge_one_quantum_gaps(
    marks: &[Range<usize>],
    (quantum_min, quantum_max): (usize, usize),
) -> (Vec<Range<usize>>, Vec<MarkGap>) {
    let window = frames(WINDOW);
    let min_gap = quantum_min
        .checked_div(window)
        .unwrap_or(0)
        .saturating_sub(1)
        .saturating_mul(window);
    let mut joined: Vec<Range<usize>> = Vec::new();
    let mut gaps: Vec<MarkGap> = Vec::new();
    for mark in marks {
        let index = joined.len().saturating_sub(1);
        match joined.last_mut() {
            Some(last)
                if (min_gap..=quantum_max).contains(&mark.start.saturating_sub(last.end)) =>
            {
                gaps.push((
                    index,
                    last.end.saturating_sub(last.start),
                    mark.start.saturating_sub(last.end),
                ));
                last.end = mark.end;
            }
            _ => joined.push(mark.clone()),
        }
    }
    (joined, gaps)
}

fn one_quantum_shared_gap(
    heard: &[Range<usize>],
    witnessed: &[Range<usize>],
    lengths: &[Duration],
    counts: Counts,
    delivery: GraphDelivery,
) -> Option<String> {
    let quantum = one_quantum(delivery.min_quantum);
    if counts != Counts::default() || delivery.missing() < quantum.0 {
        return None;
    }
    let (joined_heard, heard_gaps) = bridge_one_quantum_gaps(heard, quantum);
    let (joined_witnessed, witnessed_gaps) = bridge_one_quantum_gaps(witnessed, quantum);
    // The caller judged both hearings cut, so with no gap the bridged marks are still cut.
    let same = heard_gaps.len() == witnessed_gaps.len()
        && heard_gaps
            .iter()
            .zip(&witnessed_gaps)
            .all(|(&(cm, co, _), &(wm, wo, _))| cm == wm && co.abs_diff(wo) <= frames(SAME_PLACE));
    (same
        && mark_problem(&joined_heard, lengths).is_none()
        && mark_problem(&joined_witnessed, lengths).is_none())
    .then(|| {
        format!(
            "one-quantum shared graph gap (capture {heard_gaps:?}, witness {witnessed_gaps:?}, one quantum {}..={} samples)",
            quantum.0,
            quantum.1
        )
    })
}

pub(crate) fn judge_capture(
    capture: &[i16],
    witness: &[i16],
    lengths: &[Duration],
    delivery: GraphDelivery,
    counts: Counts,
    daemon_log: &str,
) -> Result<Vec<Range<usize>>, CaptureError> {
    let (heard, witnessed) = (dictation_marks(capture), dictation_marks(witness));
    let evidence = || {
        format!(
            "{}; capture marks {heard:?} ({} samples), witness marks {witnessed:?} ({} samples)",
            delivery.describe(),
            capture.len(),
            witness.len()
        )
    };
    if let Some(line) = route_unknown_line(daemon_log) {
        return Err(CaptureError::RigMiss(format!(
            "setup race: daemon logged `{line}`; {}",
            evidence()
        )));
    }
    if delivery.deficit() > MAX_RECOVERABLE_DEFICIT {
        return Err(CaptureError::RigMiss(format!(
            "graph starved: deficit {:.2}% exceeds {:.1}%; {}",
            delivery.deficit() * PERCENT_SCALE,
            MAX_RECOVERABLE_DEFICIT * PERCENT_SCALE,
            evidence()
        )));
    }
    match (
        mark_problem(&heard, lengths),
        mark_problem(&witnessed, lengths),
    ) {
        (Some(cut), Some(other_cut)) => {
            if let Some(gap) = one_quantum_shared_gap(&heard, &witnessed, lengths, counts, delivery)
            {
                return Err(CaptureError::RigMiss(format!("{gap}; {}", evidence())));
            }
            Err(CaptureError::DaemonFault(format!(
                "both recorders failed: capture: {cut}; witness: {other_cut}; {}",
                evidence()
            )))
        }
        (Some(cut), None) => Err(CaptureError::RigMiss(format!(
            "only capture failed: {cut}; {}",
            evidence()
        ))),
        (None, Some(cut)) => Err(CaptureError::RigMiss(format!(
            "only witness failed: {cut}; {}",
            evidence()
        ))),
        (None, None) => match recorders_disagree(capture, witness) {
            Some(detail) => Err(CaptureError::RigMiss(format!("{detail}; {}", evidence()))),
            None => Ok(heard),
        },
    }
}

#[expect(
    clippy::print_stderr,
    reason = "the run records the evidence for the retry"
)]
pub(crate) fn retry_rig_miss(mut run: impl FnMut() -> Option<CaptureError>) {
    const MAX_ATTEMPTS: usize = 2;
    for attempt in 1..=MAX_ATTEMPTS {
        match run() {
            None => return,
            Some(CaptureError::RigMiss(detail)) if attempt < MAX_ATTEMPTS => {
                eprintln!("attempt {attempt}: rig miss: {detail}; retrying on a fresh fixture");
            }
            Some(CaptureError::RigMiss(detail)) => {
                panic!("attempt {attempt}: the case did not run: {detail}");
            }
            Some(CaptureError::DaemonFault(detail)) => {
                panic!("attempt {attempt}: {detail}");
            }
        }
    }
}

/// The rig miss when two recorders of the daemon's node heard its marks apart, which only a cycle one of them lost can do.
pub(crate) fn recorders_disagree(capture: &[i16], witness: &[i16]) -> Option<String> {
    let [capture_on, witness_on] = [capture, witness].map(from_first_mark);
    // The capture stops before the witness, so both are read over the span both recorded and its stop cuts both alike.
    let span = capture_on.len().min(witness_on.len());
    let within = |samples: &[i16]| joined_marks(samples.get(..span).unwrap_or_default());
    let [mut heard, mut witnessed] = [capture_on, witness_on].map(within);
    let at_cut = |marks: &[Range<usize>]| {
        marks
            .last()
            .is_some_and(|mark| span.saturating_sub(mark.start) <= frames(SAME_PLACE))
    };
    // A word that starts at the cut can fill a whole analysis window on one file's grid only, so that file may hold one mark more.
    if heard.len() == witnessed.len().saturating_add(1) && at_cut(&heard) {
        heard.pop();
    }
    if witnessed.len() == heard.len().saturating_add(1) && at_cut(&witnessed) {
        witnessed.pop();
    }
    let apart = |(ours, theirs): (&Range<usize>, &Range<usize>)| {
        ours.start.abs_diff(theirs.start) > frames(SAME_PLACE)
            || ours.end.abs_diff(theirs.end) > frames(SAME_PLACE)
    };
    if heard.len() == witnessed.len() && !heard.iter().zip(&witnessed).any(apart) {
        return None;
    }
    Some(format!(
        "the rig missed its timing, so this run cannot judge the daemon: after the first mark the capture heard marks at {heard:?} and the witness at {witnessed:?}"
    ))
}

/// The samples from the start of the first mark, where two recorders that began apart agree.
fn from_first_mark(samples: &[i16]) -> &[i16] {
    let first = dictation_marks(samples)
        .first()
        .map_or(0, |mark| mark.start);
    samples.get(first..).unwrap_or_default()
}

/// The marks of `samples` with gaps of `SAME_PLACE` or less closed, since a gap inside a word falls on each file's own analysis grid.
fn joined_marks(samples: &[i16]) -> Vec<Range<usize>> {
    let mut joined: Vec<Range<usize>> = Vec::new();
    for Range { start, end } in dictation_marks(samples) {
        match joined.last_mut() {
            Some(last) if start.saturating_sub(last.end) <= frames(SAME_PLACE) => last.end = end,
            _ => joined.push(start..end),
        }
    }
    joined
}

/// The span `samples` of a range hold at the recorder's rate.
pub(crate) fn span_of(samples: usize) -> Duration {
    span_at(u64::try_from(samples).unwrap(), RECORDER_RATE)
}

/// Waits for the fake to have made `count` audio packets since it was made.
pub(crate) fn wait_packets(uplink: &Uplink, count: u64) {
    wait_for(&format!("{count} audio packets from the fake"), || {
        (uplink.sent_packets() >= count).then_some(())
    });
}

/// Asks the fake for `gap` before about every `every`th packet until it made `packets` more; each ask holds the packet after the last one sent.
pub(crate) fn gap_every(uplink: &Uplink, every: u64, gap: Duration, packets: u64) {
    let end = uplink.sent_packets().saturating_add(packets);
    loop {
        let sent = uplink.sent_packets();
        if sent >= end {
            return;
        }
        uplink.stall(gap);
        wait_packets(uplink, sent.saturating_add(every));
    }
}

/// Marks the next packet the fake makes and gives its place among the packets it sent; fails with the rig's name when a packet went out while the mark was asked for.
pub(crate) fn mark_next(uplink: &Uplink) -> u64 {
    let before = uplink.sent_packets();
    uplink.mark(1);
    let after = uplink.sent_packets();
    assert_eq!(
        before, after,
        "the rig: a packet went out while the test marked the next, so the marked place is unknown"
    );
    before
}

/// The fake's largest gap between two packets, printed for the run's record, and what a failed check of the daemon ends with, since the failure may then be the rig's: the rig's name when that gap is past `limit`, else nothing.
#[expect(
    clippy::print_stderr,
    reason = "the run's record of the fake's own gap"
)]
pub(crate) fn rig_gap(uplink: &Uplink, limit: Duration) -> (Duration, String) {
    let gap = uplink.largest_gap();
    eprintln!("the fake pods' largest gap between two packets: {gap:?}");
    let late = if gap <= limit {
        String::new()
    } else {
        format!(
            "; the rig missed its timing: the fake pods' largest gap was {gap:?}, past {limit:?}"
        )
    };
    (gap, late)
}

/// Fails on a silent recording with `late` in the message, before a helper that needs a sound panics without it.
pub(crate) fn assert_sounds(samples: &[i16], late: &str) {
    assert!(
        samples.iter().any(|&sample| sample != 0),
        "the recording of {} samples is silent{late}",
        samples.len()
    );
}

/// Fails with the rig's name before the daemon is judged when the fake's own cadence had a gap past `limit`: for a test a longer gap makes easier, or whose check cannot carry the rig's name.
pub(crate) fn assert_rig_gap(uplink: &Uplink, limit: Duration) -> Duration {
    let (gap, late) = rig_gap(uplink, limit);
    assert!(late.is_empty(), "this run cannot judge the daemon{late}");
    gap
}

/// The time `packets` packets of the fake's cadence stand for.
pub(crate) fn packets_span(packets: u64) -> Duration {
    PERIOD.saturating_mul(u32::try_from(packets).unwrap())
}
