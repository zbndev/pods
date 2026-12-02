//! The sink that needs silent playback while an uplink recording is active.

use super::{Mic, Phase, Route};

impl Mic {
    pub(in crate::policy) fn keepalive_target(&self) -> Option<u32> {
        if self.node.recording()
            && self.route == Some(Route::Uplink)
            && matches!(self.phase, Phase::Starting { .. } | Phase::Running(..))
        {
            self.node.sink_index
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pods_proto::ear::EarReport;
    use pods_samples::MODEL_NUMBER;

    use super::super::{
        AudioFact, AudioServer, Dictation, Effect, Fact, Mic, MicFact, MicPref, MicRequest, OpenId,
        Phase, Route, START_ANSWER_MS, START_TRIES, Signal, SinkState, State, UplinkState, tests,
    };
    use crate::policy::audio::{Percent, SinkFact, VolumeStamp};
    use crate::state::Microphone;

    const NOW: Duration = Duration::ZERO;
    const FIRST_SINK: u32 = 10;
    const NEXT_SINK: u32 = 25;

    fn sink(index: u32) -> Fact {
        Fact::Audio(AudioFact::Sink(Some(SinkFact {
            index,
            is_default: false,
            volume: Percent::FULL,
            state: SinkState::Running,
            volume_stamp: VolumeStamp::default(),
        })))
    }

    fn ready() -> (Mic, State, OpenId) {
        let state = State {
            connected: true,
            model_number: MODEL_NUMBER.to_owned(),
            ear: EarReport::from_in_ear(true, true),
            microphone: Microphone::new(MicPref::Auto),
            mic_models: tests::confirmed(),
            audio_server: AudioServer::Up,
            ..State::default()
        };
        let mut mic = Mic::default();
        let effects = mic.step(&state, &sink(FIRST_SINK), NOW);
        mic.step(&state, &Fact::Audio(AudioFact::Headset(false)), NOW);
        let id = effects
            .into_iter()
            .find_map(|effect| {
                if let Effect::Mic(MicRequest::Open { id, .. }) = effect {
                    Some(id)
                } else {
                    None
                }
            })
            .expect("the source open request");
        mic.step(&state, &Fact::Mic(MicFact::Up(id)), NOW);
        assert_eq!(mic.keepalive_target(), None);
        (mic, state, id)
    }

    fn starting() -> (Mic, State, OpenId) {
        let (mut mic, state, id) = ready();
        mic.step(&state, &Fact::Mic(MicFact::Recording(id, true)), NOW);
        assert!(matches!(mic.phase, Phase::Starting { .. }));
        assert_eq!(mic.keepalive_target(), Some(FIRST_SINK));
        (mic, state, id)
    }

    fn running() -> (Mic, State, OpenId) {
        let (mut mic, state, id) = starting();
        mic.step(
            &state,
            &Fact::Link(Signal::Uplink(UplinkState::Running)),
            NOW,
        );
        assert!(matches!(mic.phase, Phase::Running(..)));
        assert_eq!(mic.keepalive_target(), Some(FIRST_SINK));
        (mic, state, id)
    }

    #[test]
    fn the_cold_and_warm_uplink_hold_the_sink_only_while_recording() {
        let (mut mic, state, id) = running();
        mic.step(&state, &Fact::Mic(MicFact::Recording(id, false)), NOW);
        assert!(matches!(mic.phase, Phase::Running(..)));
        assert_eq!(mic.keepalive_target(), None);
        mic.step(&state, &Fact::Mic(MicFact::Recording(id, true)), NOW);
        assert_eq!(mic.keepalive_target(), Some(FIRST_SINK));
    }

    #[test]
    fn an_exhausted_start_releases_the_sink_with_the_recorder_still_open() {
        let (mut mic, state, _) = starting();
        for elapsed in 1..=START_TRIES {
            let now = Duration::from_millis(START_ANSWER_MS).saturating_mul(elapsed);
            mic.step(&state, &Fact::Tick, now);
        }
        assert!(matches!(mic.phase, Phase::Stopped(_)));
        assert!(mic.node.recording());
        assert_eq!(mic.keepalive_target(), None);
    }

    #[test]
    fn the_sink_is_needed_after_dictation_falls_back_to_the_uplink() {
        let (mut mic, state, id) = ready();
        let mut effects = Vec::new();
        mic.step_node(
            &state,
            &Fact::Mic(MicFact::Recording(id, true)),
            NOW,
            &mut effects,
        );
        let dictation = Dictation::default();
        mic.set_route(Some(Route::Dictation), &dictation, &state);
        assert!(mic.node.recording());
        assert_eq!(mic.keepalive_target(), None);
        mic.set_route(Some(Route::Uplink), &dictation, &state);
        mic.follow_uplink(&state, NOW, &mut effects);
        assert_eq!(mic.keepalive_target(), Some(FIRST_SINK));

        // Keep the phase running to isolate the route check from the phase check.
        mic.set_route(Some(Route::Dictation), &dictation, &state);
        assert_eq!(mic.keepalive_target(), None);
    }

    #[test]
    fn the_target_follows_the_sink_serial_and_clears_when_it_is_lost() {
        let (mut mic, state, _) = running();
        mic.step(&state, &sink(NEXT_SINK), NOW);
        assert_eq!(mic.keepalive_target(), Some(NEXT_SINK));
        for fact in [
            Fact::Audio(AudioFact::Sink(None)),
            Fact::Audio(AudioFact::Down),
            Fact::Link(Signal::Lost {
                device: crate::policy::tests::device(),
                down_at: Some(NOW),
                worn_on_link: true,
            }),
        ] {
            let mut mic = mic;
            mic.step(&state, &fact, NOW);
            assert_eq!(mic.keepalive_target(), None, "{fact:?}");
        }
    }

    #[test]
    fn headset_off_and_exit_release_the_sink() {
        let (mic, state, _) = running();
        for (fact, state) in [
            (Fact::Audio(AudioFact::Headset(true)), state.clone()),
            (Fact::Exit, state.clone()),
            (
                Fact::Changed,
                State {
                    microphone: Microphone::new(MicPref::Off),
                    ..state
                },
            ),
        ] {
            let mut mic = mic;
            mic.step(&state, &fact, NOW);
            assert_eq!(mic.keepalive_target(), None, "{fact:?}");
        }
    }
}
