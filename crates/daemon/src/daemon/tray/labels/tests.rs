use pods_proto::ear::EarReport;
use pods_proto::model::Model;

use super::*;

fn charge(level: u8, charging: bool) -> Charge {
    Charge { level, charging }
}

fn pro(noise_mode: NoiseMode) -> State {
    let mut state = State {
        connected: true,
        device_name: "Test's_Pods".to_owned(),
        model: Model::AirPodsPro2USBC,
        noise_mode,
        primary: Some(Component::Left),
        ear: EarReport::from_in_ear(true, false),
        lid_state: LidState::Closed,
        ..State::default()
    };
    state.batteries.left = Some(charge(65, false));
    state.batteries.right = Some(charge(82, true));
    state.batteries.case = Some(charge(91, false));
    state
}

fn labels(state: &State) -> Vec<(Part, String, String)> {
    battery_rows(state)
        .into_iter()
        .map(|row| (row.part, row.label, row.icon))
        .collect()
}

#[test]
fn battery_rows_spell_out_each_cell_with_a_standard_icon() {
    let state = pro(NoiseMode::Anc);
    assert_eq!(
        labels(&state),
        [
            (
                Part::Left,
                "Left 65%, in ear".to_owned(),
                "battery-level-60-symbolic".to_owned()
            ),
            (
                Part::Right,
                "Right 82%, charging".to_owned(),
                "battery-level-80-charging-symbolic".to_owned()
            ),
            (
                Part::Case,
                "Case 91%, closed".to_owned(),
                "battery-level-90-symbolic".to_owned()
            ),
        ]
    );
    assert_eq!(battery_summary(&state), "L 65% · R 82%+ · Case 91%");
}

#[test]
fn case_falls_back_to_charging_and_headphones_read_plainly() {
    let mut state = State::default();
    state.batteries.case = Some(charge(100, true));
    state.batteries.headset = Some(charge(88, false));
    assert_eq!(
        labels(&state),
        [
            (
                Part::Case,
                "Case 100%, charging".to_owned(),
                "battery-level-100-charged-symbolic".to_owned()
            ),
            (
                Part::Headphones,
                "Headphones 88%".to_owned(),
                "battery-level-80-symbolic".to_owned()
            ),
        ]
    );
    assert_eq!(battery_summary(&state), "Case 100%+ · Headphones 88%");
    state.lid_state = LidState::Open;
    assert_eq!(battery_rows(&state)[0].label, "Case 100%, open");
    state.batteries.headset = Some(charge(5, true));
    assert_eq!(battery_rows(&state)[1].label, "Headphones 5%, charging");
    assert_eq!(
        battery_rows(&state)[1].icon,
        "battery-level-0-charging-symbolic"
    );
}

#[test]
fn names_follow_the_gnome_rule_and_escape_for_each_surface() {
    let mut state = pro(NoiseMode::Anc);
    assert_eq!(device_label(&state), "AirPods Pro 2 (USB-C)");
    state.model = Model::Unknown;
    assert_eq!(device_label(&state), "Test's_Pods");
    assert_eq!(mnemonic_safe(&device_label(&state)), "Test's__Pods");
    state.device_name = "\n\r\x07".to_owned();
    assert_eq!(device_label(&state), "AirPods");
    assert_eq!(
        plain_label("Tom & <Jerry>\n_Pods\r\x07"),
        "Tom & <Jerry> _Pods"
    );
    assert_eq!(escape_markup("Tom & <Jerry>"), "Tom &amp; &lt;Jerry&gt;");
}

#[test]
fn attention_is_a_low_bud_or_headset_that_is_not_charging() {
    let mut state = pro(NoiseMode::Anc);
    assert!(!needs_attention(&state));
    state.batteries.left = Some(charge(20, false));
    assert!(needs_attention(&state));
    state.batteries.left = Some(charge(20, true));
    assert!(!needs_attention(&state));
    state.batteries.case = Some(charge(3, false));
    assert!(!needs_attention(&state), "a low case never asks");
    state.batteries.headset = Some(charge(19, false));
    assert!(needs_attention(&state));
}

#[test]
fn middle_click_cycles_the_offered_modes_in_panel_order() {
    let mut state = pro(NoiseMode::Off);
    assert_eq!(
        offered_modes(&state),
        [
            NoiseMode::Off,
            NoiseMode::Transparency,
            NoiseMode::Adaptive,
            NoiseMode::Anc
        ]
    );
    for (current, next) in [
        (NoiseMode::Off, NoiseMode::Transparency),
        (NoiseMode::Transparency, NoiseMode::Adaptive),
        (NoiseMode::Adaptive, NoiseMode::Anc),
        (NoiseMode::Anc, NoiseMode::Off),
    ] {
        state.noise_mode = current;
        assert_eq!(next_mode(&state), Some(next));
    }
    state.model = Model::AirPodsPro;
    state.noise_mode = NoiseMode::Adaptive;
    assert_eq!(
        next_mode(&state),
        Some(NoiseMode::Off),
        "an unoffered mode starts the cycle"
    );
    state.noise_mode = NoiseMode::Anc;
    assert_eq!(next_mode(&state), Some(NoiseMode::Off));
    state.connected = false;
    assert_eq!(next_mode(&state), None);
    state.connected = true;
    state.model = Model::AirPods2;
    assert_eq!(
        next_mode(&state),
        None,
        "plain AirPods have no listening modes"
    );
}

#[test]
fn scroll_steps_the_adaptive_level_by_five_only_in_adaptive() {
    let mut state = pro(NoiseMode::Adaptive);
    let level = |state: &State, delta, orientation| {
        scrolled_level(state, delta, orientation).map(AdaptiveLevel::percent)
    };
    state.adaptive_noise_level = AdaptiveLevel::new(50).unwrap();
    assert_eq!(level(&state, 120, "Vertical"), Some(55));
    assert_eq!(level(&state, -1, "vertical"), Some(45));
    assert_eq!(level(&state, 120, "horizontal"), None);
    assert_eq!(level(&state, 0, "vertical"), None);
    state.adaptive_noise_level = AdaptiveLevel::new(37).unwrap();
    assert_eq!(
        level(&state, 1, "vertical"),
        Some(40),
        "37 is nearest 35, then one step up"
    );
    assert_eq!(level(&state, -1, "vertical"), Some(30));
    state.adaptive_noise_level = AdaptiveLevel::new(100).unwrap();
    assert_eq!(level(&state, 1, "vertical"), None, "clamped at 100");
    state.adaptive_noise_level = AdaptiveLevel::new(0).unwrap();
    assert_eq!(level(&state, -1, "vertical"), None, "clamped at 0");
    state.adaptive_noise_level = AdaptiveLevel::new(98).unwrap();
    assert_eq!(level(&state, 1, "vertical"), Some(100));
    state.noise_mode = NoiseMode::Anc;
    assert_eq!(
        level(&state, 1, "vertical"),
        None,
        "scroll does nothing outside Adaptive"
    );
}
