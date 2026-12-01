//! The exact case reading kept across a daemon restart, read back under the clear nibble of the first advert after it, until a nibble rules it out.

use std::fs;
use std::time::Duration;

use pods_core::case_memory::{self, CaseMemory, RENEW_SECS, TTL_SECS};
use pods_fake::Profile;
use pods_proto::addr::BdAddr;
use pods_proto::battery::Charge;
use pods_samples::advert::{HEADER_LEN, SEALED_LEN};
use pods_samples::{CASE, Cell, LEFT};

use super::support::advert::{HEADER, keyed, ours};
use super::support::rig::Rig;
use super::support::{HANG_LIMIT, wait_for, wait_within};
use super::tests::{CASE_AT, wait_intake};

/// The case nibble of 80 percent and not charging.
const NIBBLE_80: u8 = 0x08;
/// The case nibble of 90 percent and not charging, which rules out a kept 83 though it is less than ten away.
const NIBBLE_90: u8 = 0x09;
/// The case nibble of 80 percent and charging, which keeps a kept 83 and shows its charging flag.
const NIBBLE_80_CHARGING: u8 = 0x48;
/// The unknown 15 tenths, an advert with no case field.
const NO_NIBBLE: u8 = 0x0f;
/// Primary 80 charging, secondary 60, case 83 not charging.
const EXACT_83_PAYLOAD: [u8; SEALED_LEN] =
    [0x00, 0xd0, 0x3c, 0x53, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// The same buds with the case unknown, as worn pods seal it.
const NO_CASE_PAYLOAD: [u8; SEALED_LEN] =
    [0x00, 0xd0, 0x3c, 0x7f, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// The case unknown again, with the primary bud at 75 and charging.
const PRIMARY_75_NO_CASE_PAYLOAD: [u8; SEALED_LEN] =
    [0x00, 0xcb, 0x3c, 0x7f, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// The case percent of `EXACT_83_PAYLOAD`.
const EXACT_83: Charge = Charge {
    level: 83,
    charging: false,
};
/// Older than `RENEW_SECS` and well inside the hour.
const DUE_AGE_SECS: u64 = 2 * RENEW_SECS;
const _: () = assert!(DUE_AGE_SECS < TTL_SECS);
/// Young enough to stay under `RENEW_SECS` for the whole test.
const YOUNG_AGE_SECS: u64 = RENEW_SECS / 2;

/// The rig waits for the socket, advert intake and first status with the restored case.
const WAITS_BEFORE_RESTORE: u64 = 3;
/// Each of the two status waits can finish a socket read after its poll deadline.
const STATUS_READS_BEFORE_RESTORE: u64 = 2;
/// Seconds of slack for writing the seed, launching the daemon and sending the advert.
const RESTORE_SLACK_SECS: u64 = 5;
/// How far inside the hour the seeded record starts.
const INSIDE_THE_HOUR_SECS: u64 = (WAITS_BEFORE_RESTORE + STATUS_READS_BEFORE_RESTORE)
    * HANG_LIMIT.as_secs()
    + RESTORE_SLACK_SECS;
/// The longest wait for the seeded record to pass the hour, its margin and then the rig's usual limit.
const PAST_THE_HOUR_LIMIT: Duration =
    Duration::from_secs(INSIDE_THE_HOUR_SECS).saturating_add(HANG_LIMIT);

fn nibble_header(nibble: u8) -> [u8; HEADER_LEN] {
    let mut header = HEADER;
    header[CASE_AT] = nibble;
    header
}

/// Keeps the exact 83 in `case.json`, then restarts the daemon with no advert on the air.
fn restart_with_83_kept(rig: &mut Rig) {
    rig.start();
    wait_intake(rig, "listening");
    let exact = ours(nibble_header(NIBBLE_80), EXACT_83_PAYLOAD);
    let advertiser = rig.bluez().advertise(&exact.address, &exact.data);
    rig.wait_status("the exact case", |status| status["case"]["level"] == 83);
    wait_for("case.json holding 83", || {
        let text = fs::read_to_string(rig.session().case_file()).ok()?;
        text.contains("\"level\":83").then_some(())
    });
    drop(advertiser);
    assert!(rig.stop(HANG_LIMIT).success());
    rig.start();
    wait_intake(rig, "listening");
}

/// A keyed rig whose saved keys name its one pair of pods.
fn keyed_pods() -> Rig {
    let mut rig = keyed();
    let device = rig.add_pods(Profile::default());
    rig.session().store_sample_keys(Some(device.address));
    rig
}

#[test]
fn a_restart_keeps_the_exact_case_under_the_clear_nibble() {
    let mut rig = keyed_pods();
    restart_with_83_kept(&mut rig);
    let coarse = ours(nibble_header(NIBBLE_80), NO_CASE_PAYLOAD);
    let advertiser = rig.bluez().advertise(&coarse.address, &coarse.data);
    let status = rig.wait_status("the first advert after the restart", |status| {
        status["left"]["level"] == 80
    });
    assert_eq!(status["case"]["level"], 83, "{status}");
    assert_eq!(status["case"]["charging"], false, "{status}");

    let steady = ours(nibble_header(NIBBLE_80), PRIMARY_75_NO_CASE_PAYLOAD);
    advertiser.update(&steady.data);
    let status = rig.wait_status("a later advert in the same ten", |status| {
        status["left"]["level"] == 75
    });
    assert_eq!(status["case"]["level"], 83, "{status}");

    let topped_up = ours(nibble_header(NIBBLE_90), NO_CASE_PAYLOAD);
    advertiser.update(&topped_up.data);
    rig.wait_status("a nibble that rules out the kept 83", |status| {
        status["case"]["level"] == 90
    });
    rig.finish();
}

#[test]
fn a_first_advert_in_another_ten_shows_its_nibble_over_the_kept_case() {
    let mut rig = keyed_pods();
    restart_with_83_kept(&mut rig);
    let topped_up = ours(nibble_header(NIBBLE_90), NO_CASE_PAYLOAD);
    let _advertiser = rig.bluez().advertise(&topped_up.address, &topped_up.data);
    let status = rig.wait_status("the first advert after the restart", |status| {
        status["left"]["level"] == 80
    });
    assert_eq!(status["case"]["level"], 90, "{status}");
    rig.finish();
}

#[test]
fn a_restart_does_not_bring_back_a_kept_case_a_nibble_ruled_out() {
    let mut rig = keyed_pods();
    restart_with_83_kept(&mut rig);
    let topped_up = ours(nibble_header(NIBBLE_90), NO_CASE_PAYLOAD);
    let advertiser = rig.bluez().advertise(&topped_up.address, &topped_up.data);
    rig.wait_status("the nibble over the kept 83", |status| {
        status["case"]["level"] == 90
    });
    drop(advertiser);
    assert!(rig.stop(HANG_LIMIT).success());
    assert!(
        !rig.session().case_file().exists(),
        "case.json outlived the nibble that ruled it out"
    );
    rig.start();
    wait_intake(&rig, "listening");
    let no_case = ours(nibble_header(NO_NIBBLE), NO_CASE_PAYLOAD);
    let _advertiser = rig.bluez().advertise(&no_case.address, &no_case.data);
    let status = rig.wait_status("the first advert after the restart", |status| {
        status["left"]["level"] == 80
    });
    assert_eq!(status["case"]["available"], false, "{status}");
    rig.finish();
}

/// Seconds since the Unix epoch, the clock `case.json` is dated by.
#[expect(
    clippy::disallowed_types,
    reason = "the daemon dates the kept case by the wall clock, so the test seeds and waits on it too"
)]
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn a_restored_case_stays_on_show_past_the_hour() {
    let mut rig = keyed();
    let device = rig.add_pods(Profile::default());
    rig.session().store_sample_keys(Some(device.address));
    let kept = CaseMemory {
        device: device.address,
        charge: Charge {
            level: 83,
            charging: false,
        },
        seen: unix_now() - (TTL_SECS - INSIDE_THE_HOUR_SECS),
    };
    seed(&rig, &kept);
    rig.start();
    wait_intake(&rig, "listening");
    let no_case = ours(nibble_header(NO_NIBBLE), NO_CASE_PAYLOAD);
    let advertiser = rig.bluez().advertise(&no_case.address, &no_case.data);
    rig.wait_status("the kept 83 restored", |status| {
        status["case"]["level"] == 83
    });
    wait_within("the hour to pass", PAST_THE_HOUR_LIMIT, || {
        (unix_now() > kept.seen + TTL_SECS).then_some(())
    });
    let later = ours(nibble_header(NO_NIBBLE), PRIMARY_75_NO_CASE_PAYLOAD);
    advertiser.update(&later.data);
    let status = rig.wait_status("an advert past the hour", |status| {
        status["left"]["level"] == 75
    });
    assert_eq!(status["case"]["level"], 83, "{status}");
    rig.finish();
}

#[test]
fn a_case_percent_over_the_link_is_kept_in_case_json() {
    let mut rig = Rig::new();
    let device = rig.add_pods(Profile::default());
    rig.start();
    rig.link_up(&device);
    rig.wait_filled();
    let wanted = format!("\"level\":{}", CASE.level);
    wait_for("case.json holding the linked case", || {
        let text = fs::read_to_string(rig.session().case_file()).ok()?;
        text.contains(&wanted).then_some(())
    });
    rig.finish();
}

/// Writes `kept` to `case.json` before the daemon starts.
fn seed(rig: &Rig, kept: &CaseMemory) {
    let path = rig.session().case_file();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, case_memory::render(kept)).unwrap();
}

/// Seeds `reading` of `device` dated `age_secs` ago, lets `send` bring the same reading, stops the daemon and returns the seeded and saved records.
fn renewal(
    rig: &mut Rig,
    device: BdAddr,
    reading: Charge,
    age_secs: u64,
    send: impl FnOnce(&Rig),
) -> (CaseMemory, CaseMemory) {
    let kept = CaseMemory {
        device,
        charge: reading,
        seen: unix_now().saturating_sub(age_secs),
    };
    seed(rig, &kept);
    rig.start();
    send(rig);
    assert!(rig.stop(HANG_LIMIT).success());
    let text = fs::read_to_string(rig.session().case_file()).unwrap();
    (kept, case_memory::parse(&text).unwrap())
}

/// Shows the kept 83 from a case-less advert, then sends the exact 83 under a nibble that only the exact percent can override.
fn send_exact_83(rig: &Rig) {
    wait_intake(rig, "listening");
    let first = ours(nibble_header(NO_NIBBLE), PRIMARY_75_NO_CASE_PAYLOAD);
    let advertiser = rig.bluez().advertise(&first.address, &first.data);
    rig.wait_status("the kept 83 before the exact advert", |status| {
        status["left"]["level"] == 75 && status["case"]["level"] == EXACT_83.level
    });
    let exact = ours(nibble_header(NIBBLE_90), EXACT_83_PAYLOAD);
    advertiser.update(&exact.data);
    rig.wait_status("the exact 83 over the 90 nibble", |status| {
        status["left"]["level"] == 80
            && status["case"]["level"] == EXACT_83.level
            && status["case"]["charging"] == EXACT_83.charging
    });
}

fn advert_renewal(age_secs: u64) -> (CaseMemory, CaseMemory) {
    let mut rig = keyed();
    let device = rig.add_pods(Profile::default());
    rig.session().store_sample_keys(Some(device.address));
    let records = renewal(&mut rig, device.address, EXACT_83, age_secs, send_exact_83);
    rig.finish();
    records
}

fn link_renewal(age_secs: u64) -> (CaseMemory, CaseMemory) {
    let mut rig = keyed();
    let device = rig.add_pods(Profile {
        case: Cell {
            level: EXACT_83.level,
            charging: EXACT_83.charging,
        },
        ..Profile::default()
    });
    rig.session().store_sample_keys(Some(device.address));
    let records = renewal(&mut rig, device.address, EXACT_83, age_secs, |rig| {
        wait_intake(rig, "listening");
        let coarse = ours(nibble_header(NIBBLE_80_CHARGING), NO_CASE_PAYLOAD);
        let advertiser = rig.bluez().advertise(&coarse.address, &coarse.data);
        rig.wait_status("the kept 83 with charging from the nibble", |status| {
            status["case"]["level"] == EXACT_83.level && status["case"]["charging"] == true
        });
        drop(advertiser);
        rig.link_up(&device);
        // Only the linked case percent clears the charging flag the nibble set.
        rig.wait_status("the linked batteries and case charging flag", |status| {
            status["left"]["level"] == LEFT.level
                && status["case"]["level"] == EXACT_83.level
                && status["case"]["charging"] == EXACT_83.charging
        });
    });
    rig.finish();
    records
}

#[test]
fn the_same_exact_advert_dates_a_due_record_again() {
    let (kept, saved) = advert_renewal(DUE_AGE_SECS);
    assert!(saved.seen > kept.seen, "not dated again: {saved:?}");
    assert_eq!((saved.device, saved.charge), (kept.device, kept.charge));
}

#[test]
fn the_same_exact_advert_leaves_a_young_record_as_it_was() {
    let (kept, saved) = advert_renewal(YOUNG_AGE_SECS);
    assert_eq!(saved, kept);
}

#[test]
fn the_same_linked_case_dates_a_due_record_again() {
    let (kept, saved) = link_renewal(DUE_AGE_SECS);
    assert!(saved.seen > kept.seen, "not dated again: {saved:?}");
    assert_eq!((saved.device, saved.charge), (kept.device, kept.charge));
}

#[test]
fn the_same_linked_case_leaves_a_young_record_as_it_was() {
    let (kept, saved) = link_renewal(YOUNG_AGE_SECS);
    assert_eq!(saved, kept);
}

#[test]
fn a_recovered_case_removal_logs_saved_again() {
    const NIBBLE_90_PERCENT: u8 = 90;
    let mut rig = keyed();
    let device = rig.add_pods(Profile::default());
    rig.session().store_sample_keys(Some(device.address));
    let kept = CaseMemory {
        device: device.address,
        charge: EXACT_83,
        seen: unix_now(),
    };
    seed(&rig, &kept);
    rig.start();
    wait_intake(&rig, "listening");
    let case_file = rig.session().case_file();
    // A directory at case.json makes remove_file fail with EISDIR for any user, root included.
    fs::remove_file(&case_file).unwrap();
    fs::create_dir(&case_file).unwrap();
    let topped_up = ours(nibble_header(NIBBLE_90), NO_CASE_PAYLOAD);
    let _advertiser = rig.bluez().advertise(&topped_up.address, &topped_up.data);
    rig.wait_status("the nibble over the kept 83", |status| {
        status["case"]["level"] == NIBBLE_90_PERCENT
    });
    let cannot_remove = format!("case: cannot remove {}:", case_file.display());
    wait_for("the failed case removal in the log", || {
        rig.daemon()
            .log()
            .lines()
            .any(|line| line.starts_with(&cannot_remove))
            .then_some(())
    });
    let lines_before_removal = rig.daemon().log().split_inclusive('\n').count();
    fs::remove_dir(&case_file).unwrap();
    let recovery_prefix = format!("case: {} ", case_file.display());
    let recovered = wait_for("the case recovery line in the log", || {
        rig.daemon()
            .log()
            .split_inclusive('\n')
            .skip(lines_before_removal)
            .find_map(|line| {
                line.strip_suffix('\n')
                    .filter(|text| text.starts_with(&recovery_prefix))
            })
            .map(str::to_owned)
    });
    assert_eq!(
        recovered,
        format!("case: {} is saved again", case_file.display())
    );
    assert!(!case_file.exists(), "the recovered save wrote case.json");
    rig.finish();
}
