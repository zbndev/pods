//! What the pods have reported so far: when the bar can show them, and what a repeated request still waits for.

use std::sync::atomic::Ordering;

use pods_core::link::{Action, Phase};
use pods_core::state::{MicCounts, MicSpan, State};
use pods_mic::Counters;
use pods_proto::ear::EarReport;
use pods_proto::model::Model;
use pods_proto::packets::REQUEST_NOTIFICATIONS;

use crate::daemon::log;

/// A name, a model and one battery reading: what the bar shows first.
pub(super) fn populated(state: &State) -> bool {
    let batteries = state.batteries;
    let any_battery = [
        batteries.left,
        batteries.right,
        batteries.case,
        batteries.headset,
    ]
    .iter()
    .any(Option::is_some);
    !state.device_name.is_empty() && state.model != Model::Unknown && any_battery
}

/// Logs what an up link still waits for when the machine asks the pods for notifications again.
pub(super) fn log_asked_again(before: Phase, actions: &[Action], next: &State) {
    let asked = actions
        .iter()
        .any(|action| matches!(action, Action::Send(sdu) if *sdu == REQUEST_NOTIFICATIONS));
    if matches!(before, Phase::Up { .. }) && asked {
        log(&format!(
            "link: notifications asked again, still missing: {}",
            missing(next)
        ));
    }
}

/// What the pods have yet to send, as `battery report, name`; the request goes out again only without a battery report.
fn missing(state: &State) -> String {
    let mut missing = vec!["battery report"];
    let absent = [
        ("name", state.device_name.is_empty()),
        ("model number", state.model_number.is_empty()),
        ("ear", state.ear == EarReport::default()),
    ];
    for (name, empty) in absent {
        if empty {
            missing.push(name);
        }
    }
    missing.join(", ")
}

pub(super) fn mic_counts(counters: &Counters) -> MicCounts {
    MicCounts {
        underruns: counters.underruns.load(Ordering::Relaxed),
        concealed: counters.concealed.load(Ordering::Relaxed),
        decode_errors: counters.decode_errors.load(Ordering::Relaxed),
        limited: counters.limited.load(Ordering::Relaxed),
        nonfinite: counters.nonfinite.load(Ordering::Relaxed),
    }
}

pub(super) fn mic_span(counters: &Counters) -> MicSpan {
    MicSpan::new(
        counters.span_sdus.load(Ordering::Relaxed),
        counters.span_restarts.load(Ordering::Relaxed),
        counters.span_gone_frames.load(Ordering::Relaxed),
        counters.decoded_peak(),
    )
}

pub(super) fn log_recorder_left(start: MicCounts, end: MicCounts, span: MicSpan) {
    let underruns = end.underruns.wrapping_sub(start.underruns);
    let concealed = end.concealed.wrapping_sub(start.concealed);
    let limited = end.limited.wrapping_sub(start.limited);
    let peak = span
        .peak_dbfs()
        .map_or_else(|| "silence".to_owned(), |dbfs| format!("{dbfs:.1} dBFS"));
    log(&format!(
        "mic: recorder left (this span: underruns {underruns}, concealed {concealed}, limited {limited}, accepted SDUs {}, run restarts {}, Gone frames {}, decoded peak {peak})",
        span.sdus, span.restarts, span.gone_frames
    ));
}
