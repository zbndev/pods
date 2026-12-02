//! Drives startup with SIGTERM blocked through the built daemon and client.

#[cfg(test)]
#[expect(
    dead_code,
    reason = "these tests use only the private session and process helpers"
)]
mod support;

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::io::{BufRead, BufReader, ErrorKind};
    use std::os::fd::OwnedFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use rustix::process::{Signal, kill_process};
    use serde_json::Value;

    use super::support::{DAEMON_LOG, Daemon, HANG_LIMIT, Session, binary, wait_within};

    /// SIGTERM 15, SIGINT 2 and SIGHUP 1 sit at bits 14, 1 and 0 of `SigBlk`.
    const STOP_SIGNAL_BITS: u64 = (1 << 14) | (1 << 1) | 1;
    const DAEMON_EXIT_LIMIT: Duration = Duration::from_secs(2);
    const WATCH_EXIT_LIMIT: Duration = Duration::from_secs(1);
    const STATUS_EXIT_LIMIT: Duration = Duration::from_millis(2500);

    fn blocked_stop_signals(session: &Session, subcommand: &str) -> Command {
        session.command(
            Path::new("/usr/bin/env"),
            &["--block-signal=TERM,INT,HUP", binary(), subcommand],
        )
    }

    // Sample input: `SigBlk:\t0000000000004003`
    fn blocked_mask(process: &Daemon) -> u64 {
        let status = fs::read_to_string(format!("/proc/{}/status", process.pid())).unwrap();
        let mask = status
            .lines()
            .find_map(|line| line.strip_prefix("SigBlk:"))
            .unwrap();
        u64::from_str_radix(mask.trim(), 16).unwrap()
    }

    #[test]
    fn daemon_started_with_blocked_sigterm_stops_cleanly() {
        let session = Session::new();
        let mut daemon =
            session.spawn_command(&mut blocked_stop_signals(&session, "daemon"), DAEMON_LOG);
        session.wait_accepting();
        assert!(
            session.state_file().is_file(),
            "daemon did not publish status"
        );

        let mask = blocked_mask(&daemon);
        kill_process(daemon.pid(), Signal::TERM).unwrap();
        let status = wait_within(
            &format!("daemon exit after SIGTERM (SigBlk={mask:016x})"),
            DAEMON_EXIT_LIMIT,
            || daemon.child.try_wait().unwrap(),
        );
        assert_eq!(mask & STOP_SIGNAL_BITS, 0, "SigBlk={mask:016x}");
        assert_eq!(status.code(), Some(0), "{}", daemon.log());
        assert!(!session.socket().try_exists().unwrap());
        assert!(!session.state_file().try_exists().unwrap());
    }

    #[test]
    fn watch_started_with_blocked_sigterm_exits_on_sigterm() {
        let session = Session::new();
        let _daemon = session.start();
        let (reader, writer) = UnixStream::pair().unwrap();
        reader.set_read_timeout(Some(HANG_LIMIT)).unwrap();
        let log = session.dir.path().join("watch.log");
        let child = blocked_stop_signals(&session, "watch")
            .stdout(Stdio::from(OwnedFd::from(writer)))
            .stderr(File::create(&log).unwrap())
            .spawn()
            .unwrap();
        let mut watch = Daemon { child, log };
        let mut reader = BufReader::new(reader);
        let mut line = String::new();
        // Sample input: `{"schema_version":1,"connected":false}`
        reader.read_line(&mut line).unwrap();
        assert!(
            line.ends_with('\n'),
            "watch did not print a line: {}",
            watch.log()
        );
        assert!(serde_json::from_str::<Value>(&line).unwrap().is_object());

        kill_process(watch.pid(), Signal::TERM).unwrap();
        let status = wait_within("watch exit after SIGTERM", WATCH_EXIT_LIMIT, || {
            watch.child.try_wait().unwrap()
        });
        assert_eq!(
            status.signal(),
            Some(Signal::TERM.as_raw()),
            "{}",
            watch.log()
        );
    }

    #[test]
    fn proto1_status_times_out_on_stalled_socket_with_blocked_sigterm() {
        let session = Session::new();
        let listener = UnixListener::bind(session.socket()).unwrap();
        listener.set_nonblocking(true).unwrap();
        let started = Instant::now();
        let mut client =
            session.spawn_command(&mut blocked_stop_signals(&session, "status"), "status.log");
        let _peer = wait_within("status connection", STATUS_EXIT_LIMIT, || {
            match listener.accept() {
                Ok((peer, _)) => Some(peer),
                Err(error) if error.kind() == ErrorKind::WouldBlock => None,
                Err(error) => panic!("accepting the status connection: {error}"),
            }
        });
        let mask = blocked_mask(&client);
        let status = wait_within(
            "status exit while the peer is silent",
            STATUS_EXIT_LIMIT.saturating_sub(started.elapsed()),
            || client.child.try_wait().unwrap(),
        );
        assert_eq!(mask & STOP_SIGNAL_BITS, 0, "SigBlk={mask:016x}");
        assert!(started.elapsed() <= STATUS_EXIT_LIMIT);
        assert_eq!(status.code(), Some(1));
        assert_eq!(client.log(), "Timed out waiting for a reply to status\n");
    }
}
