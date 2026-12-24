//! The disconnect notice through the built daemon: the fake pods fill the state, the link is lost, and the stand-in `omarchy` on the session's path records what the daemon ran.

// Inside cfg(test) so the lint table lets helpers unwrap, as it lets the tests themselves.
#[cfg(test)]
#[expect(
    dead_code,
    reason = "each suite uses part of the shared support, so the rest goes unused here"
)]
mod support;

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs::{self, Permissions};
    use std::future::pending;
    use std::io;
    use std::net::Shutdown;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use pods_fake::{Fault, Profile};
    use pods_samples::Placed::{InCase, InEar};
    use rustix::process::{getpid, set_child_subreaper};
    use serde_json::Value;
    use tokio::runtime::Builder as RuntimeBuilder;
    use tokio::sync::oneshot;
    use zbus::connection::Builder as BusBuilder;
    use zbus::{OwnedVariant, fdo, interface};

    use super::support::bus::{BUS_NAME, Listener};
    use super::support::children::{children, reaped_children_faults, the_only_child};
    use super::support::omarchy::{
        DISCONNECT_NOTICE, Mood, NOTIFY_WAIT, PROGRAM, RECORDED_WITHIN, REFUSAL, loss_is_announced,
    };
    use super::support::rig::{ABSENT_GRACE, Device, REAL_TIME_SLACK, Rig, assert_gap};
    use super::support::settings::set;
    use super::support::{HANG_LIMIT, pause, wait_for};

    /// The daemon's wait for the notifier to stop.
    const NOTIFIER_STOP_WAIT: Duration = Duration::from_millis(500);

    /// The run in flight, then the queue's 8, then the one dropped.
    const FULL_AT_LOSS: usize = 10;

    /// A stand-in the daemon finds on its path and cannot run.
    const READ_WRITE: u32 = 0o600;

    const NOT_FOUND: &str = "notify: omarchy not found and no D-Bus notification service";
    const CANNOT_RUN: &str = "notify: omarchy failed: Permission denied (os error 13)";
    const EXITED_ONE: &str = "notify: omarchy failed: exit status: 1";
    const DBUS_FAILED: &str =
        "notify: D-Bus notification failed: org.freedesktop.DBus.Error.Failed";
    const DBUS_HUNG: &str = "notify: D-Bus notification timed out";
    const BUS_NOT_READY: &str = "notify: omarchy not found and the session bus is not ready";
    const QUEUE_FULL: &str = "notify: queue full";
    const NOTIFY_PREFIX: &str = "notify:";
    const DBUS_NAME: &str = "org.freedesktop.Notifications";
    const DBUS_PATH: &str = "/org/freedesktop/Notifications";

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct ReceivedNotice {
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints_empty: bool,
        expire_timeout: i32,
    }

    #[derive(Clone, Copy)]
    enum Reply {
        Shown,
        Refused,
        Never,
    }

    struct NotificationsState {
        calls: Mutex<Vec<ReceivedNotice>>,
        changed: Condvar,
        reply: Reply,
    }

    impl NotificationsState {
        /// Keeps `notice` and returns its id, the count so far.
        fn record(&self, notice: ReceivedNotice) -> u32 {
            let mut calls = self.calls.lock().unwrap();
            calls.push(notice);
            self.changed.notify_all();
            u32::try_from(calls.len()).unwrap()
        }
    }

    struct NotificationsService {
        state: Arc<NotificationsState>,
    }

    #[interface(name = "org.freedesktop.Notifications")]
    impl NotificationsService {
        #[expect(
            clippy::too_many_arguments,
            reason = "org.freedesktop.Notifications.Notify takes eight positional arguments"
        )]
        async fn notify(
            &self,
            app_name: String,
            replaces_id: u32,
            app_icon: String,
            summary: String,
            body: String,
            actions: Vec<String>,
            hints: HashMap<String, OwnedVariant>,
            expire_timeout: i32,
        ) -> fdo::Result<u32> {
            let hints_empty = hints.into_iter().next().is_none();
            let id = self.state.record(ReceivedNotice {
                app_name,
                replaces_id,
                app_icon,
                summary,
                body,
                actions,
                hints_empty,
                expire_timeout,
            });
            match self.state.reply {
                Reply::Shown => Ok(id),
                Reply::Refused => Err(fdo::Error::Failed("notifier refused".to_owned())),
                Reply::Never => pending().await,
            }
        }
    }

    struct FakeNotifications {
        state: Arc<NotificationsState>,
        stop: Option<oneshot::Sender<()>>,
        thread: Option<JoinHandle<()>>,
    }

    impl FakeNotifications {
        fn start(bus_address: &str, reply: Reply) -> Self {
            let state = Arc::new(NotificationsState {
                calls: Mutex::new(Vec::new()),
                changed: Condvar::new(),
                reply,
            });
            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let (stop_tx, stop_rx) = oneshot::channel();
            let address = bus_address.to_owned();
            let served = Arc::clone(&state);
            let thread = thread::spawn(move || {
                let runtime = RuntimeBuilder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(async move {
                    let connection = BusBuilder::address(address.as_str()).build().await.unwrap();
                    connection
                        .object_server()
                        .at(DBUS_PATH, NotificationsService { state: served })
                        .await
                        .unwrap();
                    connection.request_name(DBUS_NAME).await.unwrap();
                    ready_tx.send(()).unwrap();
                    drop(stop_rx.await);
                    drop(connection);
                });
            });
            ready_rx.recv_timeout(HANG_LIMIT).unwrap();
            Self {
                state,
                stop: Some(stop_tx),
                thread: Some(thread),
            }
        }

        fn wait_calls(&self, count: usize) -> Vec<ReceivedNotice> {
            let deadline = Instant::now().checked_add(HANG_LIMIT).unwrap();
            let mut calls = self.state.calls.lock().unwrap();
            while calls.len() < count {
                let left = deadline.saturating_duration_since(Instant::now());
                assert!(
                    !left.is_zero(),
                    "timed out waiting for {count} D-Bus notices: {calls:?}"
                );
                let (guard, _) = self.state.changed.wait_timeout(calls, left).unwrap();
                calls = guard;
            }
            calls.clone()
        }

        fn calls(&self) -> Vec<ReceivedNotice> {
            self.state.calls.lock().unwrap().clone()
        }
    }

    impl Drop for FakeNotifications {
        fn drop(&mut self) {
            if let Some(stop) = self.stop.take() {
                stop.send(()).ok();
            }
            if let Some(thread) = self.thread.take() {
                thread.join().unwrap();
            }
        }
    }

    /// The lines of the daemon's log that the notifier wrote.
    fn notifier_lines(rig: &mut Rig) -> Vec<String> {
        rig.daemon()
            .log()
            .lines()
            .filter(|line| line.starts_with(NOTIFY_PREFIX))
            .map(str::to_owned)
            .collect()
    }

    /// Two user disconnects with the stand-in in `mood`, which runs it `runs` times, then the status, the runs recorded and the notifier's lines.
    fn two_losses(mood: Mood, runs: usize) -> (Value, usize, Vec<String>) {
        let (mut rig, device) = Rig::with_linked_pods();
        rig.omarchy().become_(mood);
        rig.disconnect();
        rig.relink(&device);
        rig.disconnect();
        rig.omarchy().wait_calls(runs, HANG_LIMIT);
        // A notice that finds no program leaves no run and no second line, so the quiet window stands in for it.
        rig.omarchy().none_for(RECORDED_WITHIN);
        let status = rig.status();
        let runs = rig.omarchy().calls().len();
        let lines = notifier_lines(&mut rig);
        rig.finish();
        (status, runs, lines)
    }

    #[test]
    fn a_lost_link_sends_one_disconnect_notice_at_the_reset() {
        let (rig, device) = Rig::with_linked_pods();
        loss_is_announced(&rig, &device);
        rig.finish();
    }

    #[test]
    fn a_link_that_filled_in_the_case_sends_no_disconnect_notice() {
        let (mut rig, device) = linked_in_case(Profile::default());
        rig.link_down(&device);
        rig.wait_entered("idle", 1);
        rig.omarchy().never_ran(RECORDED_WITHIN);
        rig.finish();
    }

    #[test]
    fn wear_before_a_channel_reopen_and_return_to_case_still_announces_loss() {
        let (rig, device) = linked_in_case(Profile::default());
        device.pods.set_ear(InEar, InCase);
        rig.wait_status("one bud worn", |status| {
            status["right"]["in_ear"] == true && status["left"]["in_ear"] == false
        });
        device.pods.set_ear(InCase, InCase);
        rig.wait_status("both buds in the case", |status| {
            status["left"]["in_ear"] == false && status["right"]["in_ear"] == false
        });
        rig.close_channel(&device);
        rig.accept(&device);
        rig.wait_filled();
        loss_is_announced(&rig, &device);
        rig.finish();
    }

    #[test]
    fn an_unmapped_model_in_the_case_still_announces_loss() {
        let (rig, device) = linked_in_case(Profile {
            model_number: "A0000".to_owned(),
            ..Profile::default()
        });
        loss_is_announced(&rig, &device);
        rig.finish();
    }

    fn linked_in_case(profile: Profile) -> (Rig, Device) {
        let mut rig = Rig::new();
        let device = rig.add_pods(Profile {
            primary: InCase,
            secondary: InCase,
            ..profile
        });
        rig.start();
        rig.link_up(&device);
        let status = rig.wait_filled();
        assert_eq!(status["left"]["in_ear"], false);
        assert_eq!(status["right"]["in_ear"], false);
        (rig, device)
    }

    #[test]
    fn a_link_that_never_filled_sends_none() {
        let mut rig = Rig::new();
        let device = rig.add_pods(Profile::default());
        device.pods.fault(Fault::NeverAcknowledge);
        rig.start();
        rig.link_up(&device);
        rig.wait_logged("link: opening to handshake");
        rig.link_down(&device);
        rig.wait_entered("idle", 1);
        rig.omarchy().never_ran(RECORDED_WITHIN);
        rig.finish();
    }

    #[test]
    fn a_second_loss_after_a_reconnect_sends_a_second_notice() {
        let (rig, device) = Rig::with_linked_pods();
        rig.link_down(&device);
        rig.omarchy()
            .wait_calls(1, ABSENT_GRACE.saturating_add(HANG_LIMIT));
        rig.relink(&device);
        rig.link_down(&device);
        let calls = rig
            .omarchy()
            .wait_calls(2, ABSENT_GRACE.saturating_add(HANG_LIMIT));
        assert_eq!(calls, [DISCONNECT_NOTICE, DISCONNECT_NOTICE]);
        rig.omarchy().none_for(RECORDED_WITHIN);
        rig.finish();
    }

    #[test]
    fn a_user_disconnect_sends_one() {
        let (rig, _device) = Rig::with_linked_pods();
        let asked = Instant::now();
        rig.disconnect();
        let calls = rig.omarchy().wait_calls(1, HANG_LIMIT);
        assert_gap(
            "the notice after do disconnect, with no grace",
            asked,
            Instant::now(),
            &(Duration::ZERO..=REAL_TIME_SLACK),
        );
        assert_eq!(calls, [DISCONNECT_NOTICE]);
        rig.omarchy().none_for(RECORDED_WITHIN);
        rig.finish();
    }

    #[test]
    fn a_missing_omarchy_logs_once_and_changes_nothing() {
        let (absent, absent_runs, absent_lines) = two_losses(Mood::Absent, 0);
        let (works, works_runs, works_lines) = two_losses(Mood::Works, 2);
        assert_eq!(absent_lines, [NOT_FOUND]);
        assert_eq!(absent_runs, 0);
        assert_eq!(works_lines, [""; 0]);
        assert_eq!(works_runs, 2);
        assert_eq!(absent, works);
    }

    #[test]
    fn an_omarchy_that_cannot_run_logs_once_as_failed() {
        let (mut rig, device) = Rig::with_linked_pods();
        let program = rig.session().bin().join(PROGRAM);
        fs::set_permissions(&program, Permissions::from_mode(READ_WRITE)).unwrap();
        rig.disconnect();
        rig.wait_logged(CANNOT_RUN);
        rig.relink(&device);
        rig.disconnect();
        pause(RECORDED_WITHIN);
        assert_eq!(notifier_lines(&mut rig), [CANNOT_RUN]);
        assert_eq!(rig.omarchy().calls(), [[""; 0]; 0]);
        rig.finish();
    }

    #[test]
    fn a_failing_omarchy_is_reaped_and_the_next_notice_goes() {
        let (mut rig, device) = Rig::with_linked_pods();
        rig.omarchy().become_(Mood::Fails);
        let pid = rig.daemon().pid();
        let reaped = || (children(pid).is_empty() && reaped_children_faults(pid) > 0).then_some(());
        rig.disconnect();
        rig.omarchy().wait_calls(1, HANG_LIMIT);
        wait_for("the failed run reaped", reaped);
        rig.relink(&device);
        rig.disconnect();
        let calls = rig.omarchy().wait_calls(2, HANG_LIMIT);
        assert_eq!(calls, [DISCONNECT_NOTICE, DISCONNECT_NOTICE]);
        wait_for("both failed runs reaped", || {
            children(pid).is_empty().then_some(())
        });
        pause(RECORDED_WITHIN);
        assert_eq!(notifier_lines(&mut rig), [EXITED_ONE]);
        let log = rig.daemon().log();
        let refusals = log.lines().filter(|line| *line == REFUSAL);
        assert_eq!(refusals.count(), 2, "{log}");
        rig.finish();
    }

    #[test]
    fn no_child_is_left_after_stop() {
        let (mut rig, _device) = Rig::with_linked_pods();
        rig.omarchy().become_(Mood::Hangs);
        rig.disconnect();
        rig.omarchy().wait_calls(1, HANG_LIMIT);
        let pid = rig.daemon().pid();
        let hung = the_only_child(pid);
        // A run the daemon left unreaped comes to this process and stays a zombie, so `/proc` still shows it.
        set_child_subreaper(Some(getpid())).unwrap();
        let status = rig.stop(NOTIFIER_STOP_WAIT.saturating_add(REAL_TIME_SLACK));
        assert!(status.success(), "the daemon exited with {status}");
        let proc = format!("/proc/{hung}");
        assert!(
            !Path::new(&proc).exists(),
            "the hung run outlived the daemon or was left unreaped"
        );
        assert_eq!(notifier_lines(&mut rig), [""; 0]);
        rig.finish();
    }

    #[test]
    fn a_missing_omarchy_falls_back_to_freedesktop_notifications() {
        let (mut rig, device) = Rig::with_linked_pods();
        let notifications = FakeNotifications::start(rig.session_bus(), Reply::Shown);
        rig.omarchy().become_(Mood::Absent);
        rig.disconnect();
        let calls = notifications.wait_calls(1);
        assert_eq!(
            calls,
            [ReceivedNotice {
                app_name: "AirPods".to_owned(),
                replaces_id: 0,
                app_icon: "audio-headphones".to_owned(),
                summary: "AirPods Disconnected".to_owned(),
                body: "Your AirPods have been disconnected".to_owned(),
                actions: Vec::new(),
                hints_empty: true,
                expire_timeout: -1,
            }]
        );
        rig.relink(&device);
        rig.disconnect();
        assert_eq!(notifications.wait_calls(2).len(), 2);
        pause(RECORDED_WITHIN);
        assert_eq!(notifier_lines(&mut rig), [""; 0]);
        rig.finish();
    }

    #[test]
    fn a_failing_freedesktop_notifier_logs_once() {
        let (mut rig, device) = Rig::with_linked_pods();
        let notifications = FakeNotifications::start(rig.session_bus(), Reply::Refused);
        rig.omarchy().become_(Mood::Absent);
        rig.disconnect();
        rig.wait_logged(DBUS_FAILED);
        rig.relink(&device);
        rig.disconnect();
        assert_eq!(notifications.wait_calls(2).len(), 2);
        pause(RECORDED_WITHIN);
        assert_eq!(notifier_lines(&mut rig), [DBUS_FAILED]);
        rig.finish();
    }

    #[test]
    fn a_freedesktop_notifier_that_never_replies_is_logged_as_timed_out() {
        let (mut rig, _device) = Rig::with_linked_pods();
        let notifications = FakeNotifications::start(rig.session_bus(), Reply::Never);
        rig.omarchy().become_(Mood::Absent);
        rig.disconnect();
        notifications.wait_calls(1);
        rig.wait_logged(DBUS_HUNG);
        assert_eq!(notifier_lines(&mut rig), [DBUS_HUNG]);
        rig.finish();
    }

    #[test]
    fn a_session_bus_that_never_answers_is_logged_as_not_ready() {
        let mut rig = Rig::new();
        let socket = rig.session().dir.path().join("mute.sock");
        // Takes the daemon's connection and never answers it.
        let _mute = UnixListener::bind(&socket).unwrap();
        rig.prepare(move |command| {
            command.env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", socket.display()),
            );
        });
        let device = rig.add_pods(Profile::default());
        rig.start();
        rig.link_up(&device);
        rig.wait_filled();
        rig.omarchy().become_(Mood::Absent);
        rig.disconnect();
        rig.wait_logged(BUS_NOT_READY);
        assert_eq!(notifier_lines(&mut rig), [BUS_NOT_READY]);
        rig.finish();
    }

    #[test]
    fn disabling_notifications_during_bus_wait_drops_the_dbus_notice() {
        let mut rig = Rig::new();
        let notifications = FakeNotifications::start(rig.session_bus(), Reply::Shown);
        let delayed = rig.session().dir.path().join("delayed.sock");
        let target = rig
            .session_bus()
            .strip_prefix("unix:path=")
            .unwrap()
            .to_owned();
        let listener = UnixListener::bind(&delayed).unwrap();
        let (connected_tx, connected_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let relay = thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            connected_tx.send(()).unwrap();
            if release_rx.recv().is_err() {
                return;
            }
            let mut server = UnixStream::connect(&target).unwrap();
            let mut client_write = client.try_clone().unwrap();
            let mut server_read = server.try_clone().unwrap();
            let back = thread::spawn(move || {
                drop(io::copy(&mut server_read, &mut client_write));
                client_write.shutdown(Shutdown::Write).ok();
            });
            drop(io::copy(&mut client, &mut server));
            server.shutdown(Shutdown::Write).ok();
            back.join().unwrap();
        });
        rig.prepare(move |command| {
            command.env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", delayed.display()),
            );
        });
        let device = rig.add_pods(Profile::default());
        rig.start();
        connected_rx.recv_timeout(HANG_LIMIT).unwrap();
        rig.link_up(&device);
        rig.wait_filled();
        rig.omarchy().become_(Mood::Absent);
        rig.disconnect();
        pause(Duration::from_millis(150));
        set(rig.session(), "notifications", "false");
        release_tx.send(()).unwrap();
        let bus = Listener::subscribe(rig.session_bus(), "type='signal',member='NameOwnerChanged'");
        wait_for("the daemon to claim its session bus name", || {
            bus.ask_bus::<bool>("NameHasOwner", &(BUS_NAME,))
                .then_some(())
        });
        pause(RECORDED_WITHIN);
        assert!(
            notifications.calls().is_empty(),
            "{:?}",
            notifications.calls()
        );
        assert_eq!(notifier_lines(&mut rig), [""; 0]);
        rig.finish();
        relay.join().unwrap();
    }

    #[test]
    fn a_present_omarchy_is_preferred_over_freedesktop_notifications() {
        let (mut rig, _device) = Rig::with_linked_pods();
        let notifications = FakeNotifications::start(rig.session_bus(), Reply::Shown);
        rig.disconnect();
        let calls = rig.omarchy().wait_calls(1, HANG_LIMIT);
        assert_eq!(calls, [DISCONNECT_NOTICE]);
        pause(RECORDED_WITHIN);
        assert!(
            notifications.calls().is_empty(),
            "{:?}",
            notifications.calls()
        );
        assert_eq!(notifier_lines(&mut rig), [""; 0]);
        rig.finish();
    }

    #[test]
    fn a_full_queue_drops_the_new_notice_and_says_so() {
        let (mut rig, device) = Rig::with_linked_pods();
        rig.omarchy().become_(Mood::Hangs);
        rig.disconnect();
        rig.omarchy().wait_calls(1, HANG_LIMIT);
        let started = Instant::now();
        for loss in 2..=FULL_AT_LOSS {
            rig.relink(&device);
            rig.disconnect();
            let full = notifier_lines(&mut rig).contains(&QUEUE_FULL.to_owned());
            assert_eq!(full, loss == FULL_AT_LOSS, "a full queue at loss {loss}");
        }
        assert!(
            started.elapsed() < NOTIFY_WAIT,
            "the losses outlasted the hung run, which frees a slot"
        );
        assert_eq!(
            rig.omarchy().calls().len(),
            1,
            "a second run while one hung"
        );
        assert_eq!(notifier_lines(&mut rig), [QUEUE_FULL]);
        rig.finish();
    }
}
