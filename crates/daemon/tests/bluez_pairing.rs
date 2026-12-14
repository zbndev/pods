//! Pairing and bonding enforcement for BlueZ devices through the built daemon.

// Inside cfg(test) so the lint table lets helpers unwrap, as it lets the tests themselves.
#[cfg(test)]
#[expect(
    dead_code,
    reason = "these tests drive the daemon through the rig, so the socket helpers the other suites share go unused"
)]
mod support;

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pods_fake::{Profile, doap::Table};
    use pods_proto::packets::{ATT_PSM, CONTROL_PSM};
    use pods_samples::{IDENTITY_KEY, MODEL_NUMBER, PAYLOAD_KEY};
    use pods_sys::l2cap::BT_SECURITY_MEDIUM;
    use zbus::OwnedVariant;

    use super::support::rig::{REAL_TIME_SLACK, Rig, connected};
    use super::support::uplink::keep_settings;
    use super::support::{HANG_LIMIT, wait_for};

    /// `SWEEP_TIMEOUT_MS` of `src/daemon/bluez.rs`.
    const SWEEP_TIMEOUT: Duration = Duration::from_millis(2000);

    /// Longer than a sweep that times out and the dial that would follow it.
    const QUIET: Duration = SWEEP_TIMEOUT.saturating_add(REAL_TIME_SLACK);

    fn up(rig: &Rig) {
        rig.wait_status("connected true", connected);
    }

    #[test]
    fn an_unpaired_device_with_the_uuid_is_ignored() {
        let mut rig = Rig::new();
        keep_settings(rig.session(), "auto", &[MODEL_NUMBER]);
        let device = rig.add_pods(Profile {
            keys: Some((IDENTITY_KEY, PAYLOAD_KEY)),
            ..Profile::default()
        });
        device.pods.doap().table(Table::Observed);
        rig.bluez()
            .set(&device.path, "Paired", OwnedVariant::from(false));
        rig.link_up(&device);
        rig.start();
        wait_for("the initial sweep", || {
            (!rig.bluez().sweeps().is_empty()).then_some(())
        });
        rig.no_bluetooth_dial_for(QUIET);
        assert_eq!(rig.all_dials().len(), 0);
        assert_eq!(rig.sockets(), 0);
        let status = rig.status();
        assert!(!connected(&status));
        assert_eq!(status["mic_source"], "");
        assert!(!rig.session().keys_file().exists());
        rig.finish();
    }

    #[test]
    fn a_non_bonded_device_with_the_uuid_is_ignored() {
        let mut rig = Rig::new();
        let device = rig.add_pods(Profile::default());
        rig.bluez()
            .set(&device.path, "Bonded", OwnedVariant::from(false));
        rig.link_up(&device);
        rig.start();
        wait_for("the initial sweep", || {
            (!rig.bluez().sweeps().is_empty()).then_some(())
        });
        rig.no_bluetooth_dial_for(QUIET);
        assert_eq!(rig.all_dials().len(), 0);
        assert_eq!(rig.sockets(), 0);
        assert!(!connected(&rig.status()));
        rig.finish();
    }

    #[test]
    fn a_bonded_device_with_the_uuid_links() {
        let mut rig = Rig::new();
        let device = rig.add_pods(Profile::default());
        rig.bluez()
            .set(&device.path, "Bonded", OwnedVariant::from(true));
        rig.start();
        rig.link_up(&device);
        rig.wait_filled();
        assert!(connected(&rig.status()));
        rig.finish();
    }

    #[test]
    fn a_connected_paired_device_that_becomes_unpaired_drops_the_link() {
        let mut rig = Rig::new();
        let device = rig.add_pods(Profile::default());
        rig.start();
        rig.link_up(&device);
        rig.wait_filled();
        assert!(connected(&rig.status()));
        rig.bluez()
            .set(&device.path, "Paired", OwnedVariant::from(false));
        device.pods.wait_closed(1, HANG_LIMIT).unwrap();
        rig.wait_status("connected false after unpairing", |status| {
            !connected(status)
        });
        rig.no_bluetooth_dial_for(QUIET);
        rig.finish();
    }

    #[test]
    fn an_unpaired_device_that_becomes_paired_while_connected_dials_both_channels_with_security() {
        let mut rig = Rig::new();
        keep_settings(rig.session(), "auto", &[MODEL_NUMBER]);
        let device = rig.add_pods(Profile::default());
        device.pods.doap().table(Table::Observed);
        rig.bluez()
            .set(&device.path, "Paired", OwnedVariant::from(false));
        rig.link_up(&device);
        rig.start();
        wait_for("the initial sweep", || {
            (!rig.bluez().sweeps().is_empty()).then_some(())
        });
        rig.no_bluetooth_dial_for(QUIET);
        assert_eq!(rig.all_dials().len(), 0);
        rig.bluez()
            .set(&device.path, "Paired", OwnedVariant::from(true));
        up(&rig);
        wait_for("the DoAP channel armed", || {
            (device.pods.doap().selections() == 1).then_some(())
        });
        let dials = rig.all_dials();
        assert!(
            dials
                .iter()
                .any(|dial| dial.psm == CONTROL_PSM && dial.security == Some(BT_SECURITY_MEDIUM)),
            "expected AACP dial with BT_SECURITY_MEDIUM: {dials:?}"
        );
        assert!(
            dials
                .iter()
                .any(|dial| dial.psm == ATT_PSM && dial.security == Some(BT_SECURITY_MEDIUM)),
            "expected DoAP dial with BT_SECURITY_MEDIUM: {dials:?}"
        );
        assert!(
            dials
                .iter()
                .all(|dial| dial.security == Some(BT_SECURITY_MEDIUM)),
            "every L2CAP dial must set BT_SECURITY_MEDIUM: {dials:?}"
        );
        rig.finish();
    }
}
