//! Shows the policy's notices on the desktop through `omarchy notification send`, falling back to `org.freedesktop.Notifications` over the session bus, one run at a time.

use std::collections::HashMap;
use std::fmt::Display;
use std::future::{Future, poll_fn};
use std::io::{self, ErrorKind};
use std::ops::ControlFlow;
use std::pin::{Pin, pin};
use std::process::{ExitStatus, Stdio};
use std::task::Poll;
use std::time::Duration;

use pods_core::policy::notices::Notice;
use pods_core::prefs::Prefs;
use tokio::process::{Child, Command};
use tokio::sync::mpsc::{self, error::TrySendError};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout};
use zbus::{Connection, Variant};

use super::dbus;
use super::link::STOP_WAIT_MS;
use super::log;

/// Three latches and a disconnect cannot exceed it; one more is dropped and logged.
pub(super) const NOTICE_QUEUE: usize = 8;

/// A judgment: a notifier that takes longer is hung, and is killed and reaped.
const NOTIFY_WAIT_MS: u64 = 5000;

/// Found through `PATH`, as the C++ daemon finds it.
const PROGRAM: &str = "omarchy";

/// Before the title and the message, as the C++ daemon's `Notifier` passes them.
const ARGS: [&str; 6] = [
    "notification",
    "send",
    "--app-name",
    "AirPods",
    "-g",
    "\u{f025}",
];

const DBUS_NAME: &str = "org.freedesktop.Notifications";
const DBUS_PATH: &str = "/org/freedesktop/Notifications";
const DBUS_INTERFACE: &str = "org.freedesktop.Notifications";
const DBUS_APP_NAME: &str = "AirPods";
const DBUS_APP_ICON: &str = "audio-headphones";
const DBUS_REPLACES_ID: u32 = 0;
const DBUS_EXPIRE_TIMEOUT: i32 = -1;
const DBUS_SERVICE_UNKNOWN: &str = "org.freedesktop.DBus.Error.ServiceUnknown";
const DBUS_NAME_HAS_NO_OWNER: &str = "org.freedesktop.DBus.Error.NameHasNoOwner";

const QUEUE_FULL: &str = "notify: queue full";
const NOT_FOUND: &str = "notify: omarchy not found and no D-Bus notification service";
const FAILED: &str = "notify: omarchy failed";
const HUNG: &str = "notify: omarchy hung and was killed";
const DBUS_FAILED: &str = "notify: D-Bus notification failed";
const DBUS_HUNG: &str = "notify: D-Bus notification timed out";
const BUS_NOT_READY: &str = "notify: omarchy not found and the session bus is not ready";

/// The session bus state handed from `session_bus` to the notifier for its freedesktop fallback.
#[derive(Clone)]
pub(super) enum SessionBus {
    Pending,
    Connected(Connection),
    Unavailable,
}

/// How one bounded wait ended before or at its deadline.
enum Bounded<T> {
    Done(T),
    Hung,
    Stopped,
}

/// How one attempt to launch `omarchy` ended.
enum Launch {
    Started(Child),
    NotFound,
    Failed,
}

/// The failure lines already logged, each logged once per daemon life.
#[derive(Default)]
struct Said(Vec<&'static str>);

impl Said {
    fn once(&mut self, line: &'static str, why: Option<&dyn Display>) {
        if self.0.contains(&line) {
            return;
        }
        match why {
            Some(why) => log(&format!("{line}: {why}")),
            None => log(line),
        }
        self.0.push(line);
    }
}

/// The one place the queue's bound is set.
pub(super) fn queue() -> (mpsc::Sender<Notice>, mpsc::Receiver<Notice>) {
    mpsc::channel(NOTICE_QUEUE)
}

/// Queues `notice` without waiting; a full queue drops it with a log line.
pub(super) fn offer(notices: &mpsc::Sender<Notice>, notice: Notice) {
    // A closed queue is a notifier that already stopped, which only a stopping daemon has.
    if let Err(TrySendError::Full(_)) = notices.try_send(notice) {
        log(QUEUE_FULL);
    }
}

/// Spawns the notifier task and returns its notice queue, session-bus handle, stop trigger and join handle.
pub(super) fn spawn(
    prefs: watch::Receiver<Prefs>,
) -> (
    mpsc::Sender<Notice>,
    watch::Sender<SessionBus>,
    oneshot::Sender<()>,
    JoinHandle<()>,
) {
    let (notices, queue) = queue();
    let (bus_tx, bus_rx) = watch::channel(SessionBus::Pending);
    let (stop_tx, stop_rx) = oneshot::channel();
    let handle = tokio::spawn(run(queue, prefs, bus_rx, stop_rx));
    (notices, bus_tx, stop_tx, handle)
}

/// Shows each notice in turn, dropping it while `prefs` has notices off, until `stop` fires or its sender is dropped.
async fn run(
    mut notices: mpsc::Receiver<Notice>,
    prefs: watch::Receiver<Prefs>,
    mut session_bus: watch::Receiver<SessionBus>,
    mut stop: oneshot::Receiver<()>,
) {
    let mut said = Said::default();
    while let Some(notice) = next(&mut notices, &mut stop).await {
        // At the send, as the C++ `Notifier` checks, so a notice queued before the switch went off never starts.
        if !prefs.borrow().notifications {
            continue;
        }
        match start(notice, &mut said) {
            Launch::Started(mut child) => match wait(&mut child, &mut stop).await {
                Bounded::Done(Ok(status)) if status.success() => {}
                Bounded::Done(Ok(status)) => said.once(FAILED, Some(&status)),
                Bounded::Done(Err(error)) => said.once(FAILED, Some(&error)),
                Bounded::Hung => {
                    // Kills and reaps; an error is a run already reaped, which is the end wanted.
                    child.kill().await.ok();
                    said.once(HUNG, None);
                }
                Bounded::Stopped => {
                    child.kill().await.ok();
                    return;
                }
            },
            Launch::NotFound => {
                if send_dbus(notice, &prefs, &mut session_bus, &mut stop, &mut said)
                    .await
                    .is_break()
                {
                    return;
                }
            }
            Launch::Failed => {}
        }
    }
}

/// Ends the notifier inside `STOP_WAIT_MS`, a run still going killed and reaped first.
pub(super) async fn stop(stopping: oneshot::Sender<()>, mut notifier: JoinHandle<()>) {
    // An error is a notifier that already ended, which is stopped all the same.
    stopping.send(()).ok();
    if timeout(Duration::from_millis(STOP_WAIT_MS), &mut notifier)
        .await
        .is_err()
    {
        log(&format!(
            "notify: the notifier did not stop within {STOP_WAIT_MS} ms; aborting it"
        ));
        notifier.abort();
        // Awaited so the run is dropped, and killed, first; the result is only the cancellation.
        drop(notifier.await);
    }
}

/// The next notice, or none once the daemon stops.
async fn next(
    notices: &mut mpsc::Receiver<Notice>,
    stop: &mut oneshot::Receiver<()>,
) -> Option<Notice> {
    poll_fn(|context| {
        if Pin::new(&mut *stop).poll(context).is_ready() {
            return Poll::Ready(None);
        }
        notices.poll_recv(context)
    })
    .await
}

/// One run for `notice`, or whether `omarchy` was missing or failed to launch.
fn start(notice: Notice, said: &mut Said) -> Launch {
    let spawned = Command::new(PROGRAM)
        .args(ARGS)
        .arg(notice.title())
        .arg(notice.message())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // The program's own words about a failure reach the daemon's log.
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn();
    match spawned {
        Ok(child) => Launch::Started(child),
        Err(error) if error.kind() == ErrorKind::NotFound => Launch::NotFound,
        Err(error) => {
            said.once(FAILED, Some(&error));
            Launch::Failed
        }
    }
}

/// Sends `notice` through `org.freedesktop.Notifications` inside `NOTIFY_WAIT_MS`, or logs once why it could not.
async fn send_dbus(
    notice: Notice,
    prefs: &watch::Receiver<Prefs>,
    session_bus: &mut watch::Receiver<SessionBus>,
    stop: &mut oneshot::Receiver<()>,
    said: &mut Said,
) -> ControlFlow<()> {
    let started = Instant::now();
    let budget = Duration::from_millis(NOTIFY_WAIT_MS);
    let connection = match wait_bus(session_bus, budget, stop).await {
        Bounded::Done(Some(connection)) => connection,
        Bounded::Done(None) => {
            if prefs.borrow().notifications {
                said.once(NOT_FOUND, None);
            }
            return ControlFlow::Continue(());
        }
        Bounded::Hung => {
            if prefs.borrow().notifications {
                said.once(BUS_NOT_READY, None);
            }
            return ControlFlow::Continue(());
        }
        Bounded::Stopped => return ControlFlow::Break(()),
    };
    // Re-checked after `wait_bus`, so turning notifications off during startup drops the queued notice.
    if !prefs.borrow().notifications {
        return ControlFlow::Continue(());
    }
    let remaining = budget.saturating_sub(started.elapsed());
    let actions: &[&str] = &[];
    let hints: HashMap<&str, Variant<'_>> = HashMap::new();
    let body = (
        DBUS_APP_NAME,
        DBUS_REPLACES_ID,
        DBUS_APP_ICON,
        notice.title(),
        notice.message(),
        actions,
        hints,
        DBUS_EXPIRE_TIMEOUT,
    );
    let call = connection.call_method(
        Some(DBUS_NAME),
        DBUS_PATH,
        Some(DBUS_INTERFACE),
        "Notify",
        &body,
    );
    match until(remaining, call, stop).await {
        Bounded::Done(Ok(_)) => ControlFlow::Continue(()),
        Bounded::Done(Err(error)) => {
            let reason = dbus::failure(&error);
            if reason == DBUS_SERVICE_UNKNOWN || reason == DBUS_NAME_HAS_NO_OWNER {
                said.once(NOT_FOUND, None);
            } else {
                said.once(DBUS_FAILED, Some(&reason));
            }
            ControlFlow::Continue(())
        }
        Bounded::Hung => {
            said.once(DBUS_HUNG, None);
            ControlFlow::Continue(())
        }
        Bounded::Stopped => ControlFlow::Break(()),
    }
}

/// Waits for `session_bus` to leave `Pending` within `limit` or until `stop`.
async fn wait_bus(
    session_bus: &mut watch::Receiver<SessionBus>,
    limit: Duration,
    stop: &mut oneshot::Receiver<()>,
) -> Bounded<Option<Connection>> {
    until(
        limit,
        async {
            loop {
                let current = session_bus.borrow_and_update().clone();
                match current {
                    SessionBus::Connected(connection) => return Some(connection),
                    SessionBus::Unavailable => return None,
                    SessionBus::Pending => {
                        if session_bus.changed().await.is_err() {
                            return None;
                        }
                    }
                }
            }
        },
        stop,
    )
    .await
}

/// The run's exit within `NOTIFY_WAIT_MS`, unless the daemon stops first.
async fn wait(
    child: &mut Child,
    stop: &mut oneshot::Receiver<()>,
) -> Bounded<io::Result<ExitStatus>> {
    until(Duration::from_millis(NOTIFY_WAIT_MS), child.wait(), stop).await
}

/// Drives `work` within `limit` or until `stop`.
async fn until<T>(
    limit: Duration,
    work: impl Future<Output = T>,
    stop: &mut oneshot::Receiver<()>,
) -> Bounded<T> {
    let mut work = pin!(timeout(limit, work));
    poll_fn(|context| {
        if Pin::new(&mut *stop).poll(context).is_ready() {
            return Poll::Ready(Bounded::Stopped);
        }
        work.as_mut()
            .poll(context)
            .map(|waited| waited.map_or(Bounded::Hung, Bounded::Done))
    })
    .await
}

#[cfg(test)]
mod tests {
    //! Support tests: the program and its arguments pinned to the C++ daemon's `Notifier`, and the waits on a paused clock.

    use std::time::Duration;

    use tokio::process::Command;
    use tokio::sync::{oneshot, watch};
    use tokio::time::Instant;

    use super::{Bounded, SessionBus, wait, wait_bus};
    use crate::daemon::paused::on_paused_clock;

    /// `NOTIFY_WAIT_MS`, written out so a drifted wait goes red.
    const NOTIFY_WAIT: Duration = Duration::from_millis(5000);

    #[test]
    fn a_run_that_never_exits_is_hung_after_the_wait() {
        on_paused_clock(async {
            let mut child = Command::new("sleep")
                .arg("600")
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let (_stop, mut stopped) = oneshot::channel();
            let started = Instant::now();
            let run = wait(&mut child, &mut stopped).await;
            assert!(matches!(run, Bounded::Hung), "the run ended otherwise");
            assert_eq!(started.elapsed(), NOTIFY_WAIT);
        });
    }

    #[test]
    fn a_pending_bus_times_out_after_the_wait() {
        on_paused_clock(async {
            let (_tx, mut rx) = watch::channel(SessionBus::Pending);
            let (_stop, mut stopped) = oneshot::channel();
            let started = Instant::now();
            let waited = wait_bus(&mut rx, NOTIFY_WAIT, &mut stopped).await;
            assert!(matches!(waited, Bounded::Hung), "the wait ended otherwise");
            assert_eq!(started.elapsed(), NOTIFY_WAIT);
        });
    }

    #[test]
    fn a_stop_cancels_the_pending_bus_wait_at_once() {
        on_paused_clock(async {
            let (_tx, mut rx) = watch::channel(SessionBus::Pending);
            let (stop, mut stopped) = oneshot::channel();
            stop.send(()).unwrap();
            let started = Instant::now();
            let waited = wait_bus(&mut rx, NOTIFY_WAIT, &mut stopped).await;
            assert!(matches!(waited, Bounded::Stopped), "the wait did not stop");
            assert_eq!(started.elapsed(), Duration::ZERO);
        });
    }
}
