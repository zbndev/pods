//! The v1.0.0 state and client contracts across a binary-only package upgrade.

#[cfg(test)]
#[expect(
    dead_code,
    reason = "each suite uses part of the shared support, so the rest goes unused here"
)]
mod support;

#[cfg(test)]
mod tests {
    use std::fs::{self, DirBuilder, OpenOptions};
    use std::io::Write;
    use std::mem::discriminant;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::Stdio;

    use pods_fake::Profile;
    use serde_json::{Value, json};

    use super::support::advert::{NO_CASE_PAYLOAD, NO_NIBBLE, PRIMARY_LEVEL, nibble_header, ours};
    use super::support::rig::Rig;
    use super::support::settings::{set, wait_settings};
    use super::support::{DIR_MODE, FILE_MODE, Session, binary, run_to_end, wait_for};

    const SETTINGS: &[u8] = concat!(
        r#"{"ear_detection":"both","mic_models":["A3063"],"microphone":"always","notifications":false,"version":1}"#,
        "\n"
    )
    .as_bytes();
    // The keys and the first rig device address are synthetic fixtures.
    const KEYS: &[u8] = concat!(
        r#"{"identity":"5ac30f9621e87b44d019a63e82f56cb7","payload":"9d0471ea38cf568b12fe67a02db943c8","device":"020000000001"}"#,
        "\n"
    )
    .as_bytes();
    const V1_STATUS: &str = include_str!("../../core/tests/fixtures/status-v1.0.0.json");
    const V1_STATUS_KEYS: usize = 53;

    fn plant(path: &Path, bytes: &[u8]) {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(FILE_MODE)
            .open(path)
            .unwrap_or_else(|error| panic!("planting {}: {error}", path.display()));
        file.write_all(bytes)
            .unwrap_or_else(|error| panic!("writing {}: {error}", path.display()));
    }

    #[expect(
        clippy::disallowed_types,
        reason = "case.json is dated by the daemon's wall clock"
    )]
    fn plant_v1_state(session: &Session) {
        DirBuilder::new()
            .mode(DIR_MODE)
            .create(session.state_file().parent().unwrap())
            .unwrap();
        let seen = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let case = format!(
            "{{\"charging\":false,\"device\":\"020000000001\",\"level\":83,\"seen\":{seen},\"version\":1}}\n"
        );
        plant(&session.settings_file(), SETTINGS);
        plant(&session.keys_file(), KEYS);
        plant(&session.case_file(), case.as_bytes());
    }

    #[test]
    fn v1_0_0_state_files_load_cleanly_on_package_swap() {
        let mut rig = Rig::new();
        rig.add_pods(Profile::default());
        rig.bluez().add_monitor_manager(rig.adapter());
        plant_v1_state(rig.session());
        let keys = rig.session().keys_file();
        let before = fs::metadata(&keys).unwrap();

        rig.start();
        let status = rig.cli_status();
        assert_eq!(status["ear_detection_behavior"], 1, "v1.0.0 settings.json");
        assert_eq!(
            status["notifications_enabled"], false,
            "v1.0.0 settings.json"
        );
        assert_eq!(status["microphone"], "always", "v1.0.0 settings.json");
        rig.wait_status("the monitor to listen with the saved keys", |status| {
            status["advert_intake"] == "listening"
        });
        let advert = ours(nibble_header(NO_NIBBLE), NO_CASE_PAYLOAD);
        let _advertiser = rig.bluez().advertise(&advert.address, &advert.data);
        let status = rig.wait_status(
            "the case-less advert decrypted with v1.0.0 keys.json",
            |status| status["left"]["level"] == PRIMARY_LEVEL,
        );
        assert_eq!(
            status["case"],
            json!({"available": true, "charging": false, "level": 83}),
            "v1.0.0 case.json must restore the case after the advert"
        );
        let after = fs::metadata(&keys).unwrap();
        assert_eq!(after.ino(), before.ino(), "startup replaced keys.json");
        assert_eq!(
            after.modified().unwrap(),
            before.modified().unwrap(),
            "startup rewrote keys.json"
        );
        assert!(
            fs::read(&keys).unwrap() == KEYS,
            "startup changed keys.json"
        );

        // A save renders the loaded preferences, so the v1.0.0 mic_models list must survive it.
        set(rig.session(), "ear_detection", "one");
        let saved = wait_settings(rig.session(), "ear_detection", "one");
        assert_eq!(
            saved["mic_models"],
            json!(["A3063"]),
            "v1.0.0 settings.json"
        );
        assert_eq!(saved["notifications"], false, "v1.0.0 settings.json");
        assert_eq!(saved["microphone"], "always", "v1.0.0 settings.json");

        let log = rig.daemon().log();
        let warnings: Vec<_> = log
            .lines()
            .filter(|line| line.contains("unreadable") || line.contains("cannot read"))
            .collect();
        assert!(warnings.is_empty(), "state load warnings: {warnings:?}");
        rig.finish();
    }

    fn assert_value_kinds(frozen: &Value, current: &Value, path: &str) {
        assert_eq!(
            discriminant(current),
            discriminant(frozen),
            "{path}: expected the kind of {frozen}, got {current}"
        );
        if let Value::Object(fields) = frozen {
            for (key, old) in fields {
                let path = format!("{path}.{key}");
                let live = current
                    .get(key)
                    .unwrap_or_else(|| panic!("{path} is missing"));
                if key == "mic_span_peak_dbfs" {
                    assert!(live.is_null() || live.is_number(), "{path}: got {live}");
                } else {
                    assert_value_kinds(old, live, &path);
                }
            }
        }
    }

    #[test]
    fn status_document_keeps_v1_0_0_plugin_contract() {
        // Sample input: `{"schema_version":1,"connected":false}` with every released key.
        let frozen: Value = serde_json::from_str(V1_STATUS).unwrap();
        assert_eq!(frozen.as_object().unwrap().len(), V1_STATUS_KEYS);
        assert_eq!(frozen["schema_version"], 1);

        let mut rig = Rig::new();
        rig.start();
        // Sample input: `{"schema_version":1,"connected":false}`.
        let status_file: Value = wait_for("pods to publish status.json", || {
            let bytes = fs::read(rig.session().state_file()).ok()?;
            Some(serde_json::from_slice(&bytes).expect("status.json contains invalid JSON"))
        });
        let status_cli = rig.cli_status();

        set(rig.session(), "ear_detection", "both");
        let mut legacy = rig.session().command(Path::new(binary()), &["status"]);
        let output = run_to_end(
            legacy
                .arg0("pods-ctl")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        );
        assert!(output.status.success(), "pods-ctl status: {output:?}");
        // Sample input: `{"schema_version":1,"ear_detection_behavior":1}`.
        let legacy_status: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            legacy_status["ear_detection_behavior"], 1,
            "pods set ear_detection both"
        );
        for (surface, document) in [
            ("status.json", status_file),
            ("pods status", status_cli),
            ("pods-ctl status", legacy_status),
        ] {
            assert_eq!(document["schema_version"], 1, "{surface}");
            assert_value_kinds(&frozen, &document, surface);
        }
        rig.finish();
    }
}
