//! The built daemon's A2DP keepalive on a private `PipeWire` server.

#[cfg(test)]
#[expect(
    dead_code,
    reason = "each suite uses part of the shared support, so the rest goes unused here"
)]
mod support;

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use pods_core::policy::mic::{STOP_OWED_PLAYING_LINE, STOP_QUIET_LINE};
    use pods_pwrig::{Recorder, Server, node_names};
    use pods_samples::MODEL_NUMBER;
    use serde_json::Value;

    use super::support::HANG_LIMIT;
    use super::support::audio::protocol::SinkState;
    use super::support::audio::wire::{card_named, sink_named};
    use super::support::audio::{FakeAudio, FakeProfile, PERCENT, writes_except_default_source};
    use super::support::dictation::{CAPTURE, Fixture, uplink};
    use super::support::pipewire::{node_name, start, wait_node};
    use super::support::rig::{Device, REAL_TIME_SLACK, Rig};
    use super::support::settings::set;
    use super::support::uplink::{
        MIC_EXIT, assert_no_sink_call, keep_settings, link_heard, move_sink, stops, wait_mic,
        wait_stop,
    };

    const HEADSET: &str = "headset-head-unit-msbc";
    const KEEPALIVE: &str = "pods_a2dp_keepalive";
    const SPEAKERS: &str = "alsa_output.speakers";
    // The fake assigns consecutive indices from zero, starting with the speakers.
    const PODS_SERIAL: u32 = 1;
    // The sink-read barrier adds a temporary sink before the recreation.
    const RECREATED_SERIAL: u32 = 3;

    fn call<'server>(rig: &Rig, server: &'server Server) -> Recorder<'server> {
        let node = node_name();
        let file = rig.session().dir.path().join("call.wav");
        let recorder = Recorder::program(server, &node, &file);
        server.link(&node, recorder.node());
        wait_mic(rig, "recording");
        recorder
    }

    fn absent(server: &Server) {
        assert!(
            !node_names(&server.dump())
                .iter()
                .any(|name| name == KEEPALIVE)
        );
    }

    // The keepalive comes and goes within the slack of a change, so the held node, or none, is watched that long.
    fn stays(server: &Server, held: Option<&Value>) {
        let started = Instant::now();
        while started.elapsed() < REAL_TIME_SLACK {
            let dump = server.dump();
            let serials: Vec<&Value> = dump
                .as_array()
                .into_iter()
                .flatten()
                .filter(|object| object["info"]["props"]["node.name"] == KEEPALIVE)
                .map(|node| &node["info"]["props"]["object.serial"])
                .collect();
            assert_eq!(serials, held.into_iter().collect::<Vec<_>>(), "{dump}");
        }
    }

    fn props(server: &Server) -> Value {
        server.wait_node(KEEPALIVE, HANG_LIMIT)["info"]["props"].clone()
    }

    fn before_call() -> (Rig, Device, std::rc::Rc<FakeAudio>, Server) {
        let mut rig = Rig::new();
        keep_settings(rig.session(), "auto", &[MODEL_NUMBER]);
        let device = rig.add_pods(pods_fake::Profile::default());
        let audio = rig.start_audio();
        audio.add_sink(SPEAKERS, PERCENT);
        let sink = sink_named(device.address);
        audio.add_sink(&sink, PERCENT);
        audio.set_default_sink(SPEAKERS);
        rig.start();
        let server = start(&rig);
        link_heard(&rig, &device);
        wait_node(&server);
        wait_mic(&rig, "ready");
        (rig, device, audio, server)
    }

    #[test]
    fn targets_the_non_default_sink_only_during_uplink_recording() {
        let (mut rig, device, audio, server) = before_call();
        absent(&server);

        let recorder = call(&rig, &server);
        let properties = props(&server);
        assert_eq!(properties["media.class"], "Stream/Output/Audio");
        assert_eq!(properties["target.object"], PODS_SERIAL);
        assert_eq!(properties["node.dont-reconnect"], true);
        assert_eq!(properties["node.dont-fallback"], true);
        for key in [
            "node.passive",
            "media.role",
            "node.latency",
            "node.rate",
            "node.force-rate",
            "node.force-quantum",
        ] {
            assert!(properties.get(key).is_none(), "{key} in {properties}");
        }

        move_sink(&rig, &audio, &device, SinkState::Running);
        stays(&server, Some(&properties["object.serial"]));
        drop(recorder.finish());
        wait_mic(&rig, "live");
        server.wait_no_node(KEEPALIVE, REAL_TIME_SLACK);
        move_sink(&rig, &audio, &device, SinkState::Suspended);
        // Off ends the linger so this exercises the quiet gate without waiting a minute.
        set(rig.session(), "microphone", "off");
        wait_stop(&device);
        rig.wait_logged(STOP_QUIET_LINE);
        assert_no_sink_call(&rig, &audio);
        rig.finish();
    }

    #[test]
    fn missing_and_recreated_sinks_remove_and_retarget_the_keepalive() {
        let (rig, device, audio, server) = before_call();
        let recorder = call(&rig, &server);
        assert_eq!(props(&server)["target.object"], PODS_SERIAL);
        let sink = sink_named(device.address);
        audio.remove_sink(&sink);
        server.wait_no_node(KEEPALIVE, HANG_LIMIT);
        assert_eq!(rig.status()["mic"], "recording");
        audio.add_sink(&sink, PERCENT);
        assert_eq!(props(&server)["target.object"], RECREATED_SERIAL);
        assert_eq!(rig.status()["mic"], "recording");
        assert_no_sink_call(&rig, &audio);
        drop(recorder.finish());
        rig.finish();
    }

    #[test]
    fn switching_to_a_headset_profile_removes_the_keepalive() {
        let (rig, device, audio, server) = before_call();
        let recorder = call(&rig, &server);
        drop(props(&server));
        let card = card_named(device.address);
        let profile = FakeProfile {
            name: HEADSET,
            available: true,
            sinks: 1,
            sources: 1,
        };
        audio.add_card(&card, &[profile], HEADSET);
        wait_mic(&rig, "blocked");
        server.wait_no_node(KEEPALIVE, REAL_TIME_SLACK);
        assert_no_sink_call(&rig, &audio);
        drop(recorder.finish());
        rig.finish();
    }

    #[test]
    fn doap_recording_has_no_keepalive() {
        let fixture = Fixture::new();
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        fixture.streaming(1);
        stays(&fixture.server, None);
        drop(recorder.finish());
        fixture.finish();
    }

    #[test]
    fn doap_fallback_attaches_the_keepalive_to_the_uplink() {
        let fixture = Fixture::new();
        let doap = fixture.device.pods.doap();
        doap.refuse_starts(2);
        fixture.list(CAPTURE);
        let recorder = fixture.capture();
        uplink(&fixture);
        assert_eq!(doap.starts(), 2);
        drop(props(&fixture.server));
        drop(recorder.finish());
        fixture.finish();
    }

    #[test]
    fn off_releases_the_keepalive_while_the_quiet_gate_waits() {
        let (mut rig, device, audio, server) = before_call();
        let recorder = call(&rig, &server);
        let held = props(&server)["object.serial"].clone();
        move_sink(&rig, &audio, &device, SinkState::Running);
        stays(&server, Some(&held));
        set(rig.session(), "microphone", "off");
        server.wait_no_node(KEEPALIVE, REAL_TIME_SLACK);
        rig.wait_logged(STOP_OWED_PLAYING_LINE);
        assert!(stops(&device).is_empty(), "{:?}", device.pods.heard());
        move_sink(&rig, &audio, &device, SinkState::Suspended);
        wait_stop(&device);
        rig.wait_logged(STOP_QUIET_LINE);
        assert_no_sink_call(&rig, &audio);
        drop(recorder.finish());
        rig.finish();
    }

    #[test]
    fn sigterm_releases_the_keepalive_while_the_quiet_gate_waits() {
        let (mut rig, device, audio, server) = before_call();
        let recorder = call(&rig, &server);
        let held = props(&server)["object.serial"].clone();
        move_sink(&rig, &audio, &device, SinkState::Running);
        stays(&server, Some(&held));
        rig.term();
        server.wait_no_node(KEEPALIVE, REAL_TIME_SLACK);
        rig.wait_logged(STOP_OWED_PLAYING_LINE);
        assert!(stops(&device).is_empty(), "{:?}", device.pods.heard());
        audio.set_sink_state(&sink_named(device.address), SinkState::Suspended);
        wait_stop(&device);
        assert!(
            rig.exited(MIC_EXIT.saturating_add(REAL_TIME_SLACK))
                .success()
        );
        assert_eq!(writes_except_default_source(&audio.requests()), []);
        drop(recorder.finish());
        rig.finish();
    }
}
