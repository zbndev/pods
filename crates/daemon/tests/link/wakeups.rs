//! An open link is read on the daemon's first thread: once it is up the daemon keeps no thread but that one and tokio's blocking pool, and a report from the pods that changes nothing wakes that thread and no other.

use std::collections::BTreeMap;
use std::fs;
use std::time::Duration;

use pods_fake::Profile;
use pods_samples::{CASE, LEFT, RIGHT, host, metadata};
use rustix::process::Pid;
use tokio::runtime::Builder as Runtime;

use crate::support::bus::owned_connection;
use crate::support::rig::Rig;
use crate::support::uplink::keep_off;
use crate::support::{HANG_LIMIT, pause, wait_for};

/// Reports sent, each the same as the profile's own, so none changes the state.
const REPORTS: usize = 20;

/// The daemon counts as settled once no thread of it slept or started for this long.
const QUIET: Duration = Duration::from_millis(200);

/// tokio's default name for the threads of its blocking pool, which the daemon leaves as it is; the state file's writes run on them and they stay for a while after a write.
const POOL_THREAD: &str = "tokio-rt-worker";

/// How often each thread of `pid` went to sleep of its own accord, by thread id, from its `/proc/<pid>/task/<thread>/status`; sample input line `voluntary_ctxt_switches:\t1234`.
fn sleeps(pid: Pid) -> BTreeMap<String, u64> {
    let tasks = fs::read_dir(format!("/proc/{}/task", pid.as_raw_nonzero())).unwrap();
    let mut sleeps = BTreeMap::new();
    for task in tasks {
        let task = task.unwrap();
        // A thread that ended between the listing and the read has nothing left to count.
        let Ok(status) = fs::read_to_string(task.path().join("status")) else {
            continue;
        };
        let count = status
            .lines()
            .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        sleeps.insert(task.file_name().into_string().unwrap(), count);
    }
    sleeps
}

/// Whether every thread of `pid` sleeps with nothing in hand: one with work left shows `R`, or `D` while it waits on the disk, in its `/proc/<pid>/task/<thread>/status`; sample input line `State:\tS (sleeping)`.
fn all_asleep(pid: Pid) -> bool {
    fs::read_dir(format!("/proc/{}/task", pid.as_raw_nonzero()))
        .unwrap()
        .all(|task| {
            fs::read_to_string(task.unwrap().path().join("status"))
                .is_ok_and(|status| status.lines().any(|line| line.starts_with("State:\tS")))
        })
}

/// The name of thread `thread` of `pid`, from its `/proc/<pid>/task/<thread>/comm`, or `None` once it has ended; sample input `tokio-rt-worker\n`.
fn name(pid: Pid, thread: &str) -> Option<String> {
    let comm = format!("/proc/{}/task/{thread}/comm", pid.as_raw_nonzero());
    let name = fs::read_to_string(comm).ok()?;
    Some(name.trim_end().to_owned())
}

#[test]
fn a_report_that_changes_nothing_wakes_only_the_first_thread() {
    let mut rig = Rig::new();
    keep_off(rig.session());
    let device = rig.add_pods(Profile::default());
    // `1` keeps the tray on without asking GNOME Shell, whose late reply would start the icon lookup after the daemon settled.
    rig.prepare(|command| {
        command.env("PODS_TRAY", "1");
    });
    rig.start();
    rig.link_up(&device);
    rig.wait_filled();
    let request = host::request_proximity_keys();
    // The daemon asks for the keys once for each metadata and at no other time, and its answer to the link's own may come after the status filled.
    let asked = device
        .pods
        .wait_heard(&request, 1, HANG_LIMIT)
        .unwrap()
        .len();
    // The tray starts once the daemon owns its bus name, and looks for its icons on the blocking pool.
    let runtime = Runtime::new_current_thread().enable_all().build().unwrap();
    let address = rig.session_bus().to_owned();
    drop(runtime.block_on(owned_connection(&address, rig.daemon())));
    let state_file = rig.session().state_file();
    let case_file = rig.session().case_file();
    // The socket can show the link before the blocking pool writes its startup snapshots.
    wait_for("the linked status and first case reading on disk", || {
        let written = fs::read_to_string(&state_file).ok()?;
        (case_file.is_file() && written == rig.session().status()).then_some(())
    });
    let pid = rig.daemon().pid();
    // Linux gives a process's first thread the process's own id.
    let first = pid.as_raw_nonzero().to_string();
    let mut last = sleeps(pid);
    let settled = wait_for("the daemon to settle after the link came up", || {
        pause(QUIET);
        // Before the counts, so a thread that finishes its work in between shows in them.
        let asleep = all_asleep(pid);
        let now = sleeps(pid);
        let quiet = asleep && now == last;
        last = now;
        quiet.then(|| last.clone())
    });
    // A pool thread that read the channel would show in the count below, so only its name is let through here.
    let strays: Vec<String> = settled
        .keys()
        .filter(|thread| **thread != first)
        .filter_map(|thread| name(pid, thread))
        .filter(|name| name != POOL_THREAD)
        .collect();
    assert_eq!(
        strays,
        Vec::<String>::new(),
        "threads other than the first and the blocking pool's, by name"
    );
    let mut slept = settled[&first];
    for report in 1..=REPORTS {
        device.pods.set_battery(LEFT, RIGHT, CASE);
        // A timer of the daemon ends this wait as well as a report does, so the wait only spaces the reports.
        slept = wait_for(
            &format!("the first thread to sleep after report {report}"),
            || {
                let now = sleeps(pid)[&first];
                (now > slept).then_some(now)
            },
        );
    }
    // One more keys request answers this metadata, so it shows the daemon has read every report sent before.
    device.pods.send(&metadata());
    device
        .pods
        .wait_heard(&request, asked + 1, HANG_LIMIT)
        .unwrap();
    let mut woken = sleeps(pid);
    woken.remove(&first);
    // A thread that has ended since is gone from `woken`, and one that woke or started differs from `settled`.
    woken.retain(|thread, count| settled.get(thread) != Some(count));
    assert_eq!(
        woken,
        BTreeMap::new(),
        "threads other than the first that slept or started during {REPORTS} reports"
    );
    rig.finish();
}
