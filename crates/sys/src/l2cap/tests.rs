use std::time::Instant;

use pods_proto::att::{self, AttPdu, HandleInfo, Uuid};
use pods_proto::packets::{ATT_PSM, CONTROL_PSM};
use rustix::net::socketpair;

use super::*;

const BUFFER_LEN: usize = 4096;
/// Any size strictly between one byte and `BUFFER_LEN`, so the middle SDU is at neither edge.
const MIDDLE_SDU_LEN: usize = 338;
const RECV_TIMEOUT: Duration = Duration::from_millis(10);
/// Longer than any loaded host takes to hand over a packet that is already queued.
const READY_WAIT: Duration = Duration::from_secs(5);
/// The range that reads a whole attribute table.
const FIRST_HANDLE: u16 = 0x0001;
const LAST_HANDLE: u16 = 0xffff;
/// The bound on a send that must not wait; a waiting send takes `SEND_TIMEOUT`.
const AT_ONCE: Duration = Duration::from_secs(1);
/// Longer than `AT_ONCE`, so a waiting send fails the time check instead of hanging.
const SEND_TIMEOUT: Duration = Duration::from_secs(2);
/// Far more one byte SDUs than a socket pair's send buffer holds.
const FILL_LIMIT: usize = 100_000;

#[expect(
    clippy::disallowed_methods,
    reason = "a test wraps both ends of a socket pair as channels"
)]
fn channel_pair() -> (Channel, Channel) {
    let (near, far) = socketpair(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )
    .unwrap();
    (from_fd(near), from_fd(far))
}

#[test]
fn sockaddr_bytes_are_the_kernel_layout() {
    let peer = "11:22:33:44:55:66".parse().unwrap();
    // The family reads `1f 00` on a little endian host: x86-64 and aarch64 Linux both are.
    for (psm, bytes) in [
        (
            CONTROL_PSM,
            [
                0x1f, 0x00, 0x01, 0x10, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0x00, 0x00, 0x00, 0x00,
            ],
        ),
        (
            ATT_PSM,
            [
                0x1f, 0x00, 0x1f, 0x00, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0x00, 0x00, 0x00, 0x00,
            ],
        ),
    ] {
        let addr = SockaddrL2::new(peer, psm);
        assert_eq!(addr.0, bytes, "PSM {psm:#06x}");
        // Checked before `as_any`, which copies that many bytes out of the array.
        assert_eq!(usize::try_from(SOCKADDR_L2_SOCKLEN), Ok(addr.0.len()));
        let any = addr.as_any();
        assert_eq!(any.addr_len(), SOCKADDR_L2_SOCKLEN);
        assert_eq!(any.address_family(), AddressFamily::BLUETOOTH);
    }
}

#[test]
fn the_option_struct_is_the_kernel_layout() {
    use std::mem::{align_of, offset_of, size_of};

    // include/net/bluetooth/l2cap.h: u16 omtu, imtu, flush_to; u8 mode, fcs, max_tx; u16 txwin_size.
    assert_eq!(size_of::<L2capOptions>(), 12);
    assert_eq!(align_of::<L2capOptions>(), 2);
    assert_eq!(
        usize::try_from(L2CAP_OPTIONS_LEN),
        Ok(size_of::<L2capOptions>())
    );
    assert_eq!(
        [
            offset_of!(L2capOptions, omtu),
            offset_of!(L2capOptions, imtu),
            offset_of!(L2capOptions, flush_to),
            offset_of!(L2capOptions, mode),
            offset_of!(L2capOptions, fcs),
            offset_of!(L2capOptions, max_tx),
            offset_of!(L2capOptions, txwin_size),
        ],
        [0, 2, 4, 6, 7, 8, 10],
    );
}

#[test]
fn bt_security_is_the_kernel_layout() {
    use std::mem::{align_of, offset_of, size_of};

    // include/net/bluetooth/bluetooth.h: u8 level, u8 key_size.
    assert_eq!(size_of::<BtSecurity>(), 2);
    assert_eq!(align_of::<BtSecurity>(), 1);
    assert_eq!(
        usize::try_from(BT_SECURITY_LEN),
        Ok(size_of::<BtSecurity>())
    );
    assert_eq!(
        [
            offset_of!(BtSecurity, level),
            offset_of!(BtSecurity, key_size),
        ],
        [0, 1],
    );
    let security = BtSecurity {
        level: BT_SECURITY_MEDIUM,
        key_size: 0,
    };
    assert_eq!([security.level, security.key_size], [2, 0]);
}

#[test]
fn a_failed_security_setsockopt_ends_the_connect() {
    let (near, _far) = channel_pair();
    let peer = BdAddr::from([0x02, 0, 0, 0, 0, 1]);
    let error = connect_on(near.fd, peer, CONTROL_PSM, SEND_TIMEOUT, None).unwrap_err();
    assert!(matches!(error, ChannelError::Security(_)), "{error}");
    assert!(
        error
            .to_string()
            .contains("could not set the L2CAP security level"),
        "{error}"
    );
}

#[test]
fn a_failed_getsockopt_ends_the_connect() {
    const REQUESTED_IMTU: u16 = 2048;
    let (near, _far) = channel_pair();
    let peer = BdAddr::from([0x02, 0, 0, 0, 0, 1]);
    let read_error = near.mtus().unwrap_err();
    let error = connect_on(
        near.fd,
        peer,
        CONTROL_PSM,
        SEND_TIMEOUT,
        Some(REQUESTED_IMTU),
    )
    .unwrap_err();
    assert!(
        matches!(
            error,
            ChannelError::Option {
                imtu: Some(REQUESTED_IMTU),
                ..
            }
        ),
        "{error}"
    );
    let request = format!("getsockopt(L2CAP_OPTIONS) failed for incoming MTU {REQUESTED_IMTU}");
    assert!(error.to_string().contains(&request), "{error}");
    assert!(
        matches!(read_error, ChannelError::Option { imtu: None, .. }),
        "{read_error}"
    );
    assert!(
        read_error
            .to_string()
            .contains("getsockopt(L2CAP_OPTIONS) failed"),
        "{read_error}"
    );
}

#[test]
fn message_boundaries_are_kept() {
    let (near, far) = channel_pair();
    let sizes = [1, MIDDLE_SDU_LEN, BUFFER_LEN];
    for size in sizes {
        near.send(&vec![0xa5; size]).unwrap();
    }
    let mut buf = [0_u8; BUFFER_LEN];
    for size in sizes {
        assert_eq!(far.recv(&mut buf).unwrap(), Received::Sdu(size));
        assert!(buf[..size].iter().all(|byte| *byte == 0xa5));
    }
}

#[test]
fn a_message_longer_than_the_buffer_is_reported_truncated() {
    let (near, far) = channel_pair();
    near.send(&[0; 5000]).unwrap();
    let mut buf = [0_u8; BUFFER_LEN];
    assert_eq!(
        far.recv(&mut buf).unwrap(),
        Received::Truncated { full_len: 5000 }
    );
}

#[test]
fn recv_times_out() {
    let (_near, far) = channel_pair();
    far.set_recv_timeout(RECV_TIMEOUT).unwrap();
    let mut buf = [0_u8; BUFFER_LEN];
    let before = Instant::now();
    assert_eq!(far.recv(&mut buf).unwrap(), Received::TimedOut);
    assert!(before.elapsed() >= RECV_TIMEOUT);
}

#[test]
fn try_recv_with_nothing_to_read_returns_at_once() {
    let (near, far) = channel_pair();
    let mut buf = [0_u8; BUFFER_LEN];
    let before = Instant::now();
    assert_eq!(far.try_recv(&mut buf).unwrap(), Received::TimedOut);
    assert!(before.elapsed() < AT_ONCE);
    near.send(&[0x04, 0x00]).unwrap();
    assert_eq!(far.try_recv(&mut buf).unwrap(), Received::Sdu(2));
    drop(near);
    assert_eq!(far.try_recv(&mut buf).unwrap(), Received::Closed);
}

#[test]
fn zero_timeouts_fail_before_io() {
    const REQUESTED_IMTU: u16 = 2048;
    let (near, far) = channel_pair();
    let peer = BdAddr::from([0x02, 0, 0, 0, 0, 1]);
    let error = connect_on(
        near.fd,
        peer,
        CONTROL_PSM,
        Duration::ZERO,
        Some(REQUESTED_IMTU),
    )
    .unwrap_err();
    assert_eq!(error, ChannelError::Timeout(Errno::INVAL));
    assert!(error.to_string().contains("timeout"), "{error}");
    let error = far.set_recv_timeout(Duration::ZERO).unwrap_err();
    assert_eq!(error, ChannelError::Timeout(Errno::INVAL));
    assert!(error.to_string().contains("timeout"), "{error}");
}

#[test]
fn peer_close_is_closed_not_an_error() {
    let (near, far) = channel_pair();
    drop(near);
    let mut buf = [0_u8; BUFFER_LEN];
    assert_eq!(far.recv(&mut buf).unwrap(), Received::Closed);
}

#[test]
fn send_to_a_closed_peer_is_an_error_naming_send() {
    let (near, far) = channel_pair();
    drop(far);
    let error = near.send(&[0x04]).unwrap_err();
    assert!(matches!(error, ChannelError::Send(_)), "{error:?}");
    assert!(error.to_string().contains("send"), "{error}");
}

#[test]
fn wait_any_names_the_channel_that_has_data() {
    let (first_near, first_far) = channel_pair();
    let (second_near, second_far) = channel_pair();
    let watched = [&first_far, &second_far];
    second_near.send(&[0x1b]).unwrap();
    assert_eq!(wait_any(&watched, READY_WAIT), Ok(Some(1)));
    let mut buf = [0_u8; BUFFER_LEN];
    assert_eq!(second_far.recv(&mut buf).unwrap(), Received::Sdu(1));
    first_near.send(&[0x1b]).unwrap();
    assert_eq!(wait_any(&watched, READY_WAIT), Ok(Some(0)));
}

#[test]
fn wait_any_times_out_with_none() {
    let (_first_near, first_far) = channel_pair();
    let (_second_near, second_far) = channel_pair();
    let before = Instant::now();
    assert_eq!(wait_any(&[&first_far, &second_far], RECV_TIMEOUT), Ok(None));
    assert!(before.elapsed() >= RECV_TIMEOUT);
    assert_eq!(wait_any(&[], RECV_TIMEOUT), Ok(None));
}

#[test]
fn wait_any_reports_a_hung_up_channel_as_ready() {
    let (_first_near, first_far) = channel_pair();
    let (second_near, second_far) = channel_pair();
    drop(second_near);
    assert_eq!(
        wait_any(&[&first_far, &second_far], READY_WAIT),
        Ok(Some(1))
    );
    let mut buf = [0_u8; BUFFER_LEN];
    assert_eq!(second_far.recv(&mut buf).unwrap(), Received::Closed);
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test wraps a pipe to get a channel that raises ERR alone"
)]
fn wait_any_reports_an_error_with_nothing_to_read_as_ready() {
    let (_near, far) = channel_pair();
    // A socket pair raises IN with every hang up, so a pipe's write end with no reader stands in for a channel that raises ERR alone.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let broken = from_fd(OwnedFd::from(writer));
    assert_eq!(wait_any(&[&far, &broken], READY_WAIT), Ok(Some(1)));
}

#[test]
fn wait_any_with_both_ready_names_the_first() {
    let (first_near, first_far) = channel_pair();
    let (second_near, second_far) = channel_pair();
    second_near.send(&[0x1b]).unwrap();
    first_near.send(&[0x1b]).unwrap();
    assert_eq!(
        wait_any(&[&first_far, &second_far], READY_WAIT),
        Ok(Some(0))
    );
    assert_eq!(
        wait_any(&[&second_far, &first_far], READY_WAIT),
        Ok(Some(0))
    );
}

#[test]
fn wait_any_refuses_a_timeout_longer_than_the_kernel_can_hold() {
    let (_near, far) = channel_pair();
    let error = wait_any(&[&far], Duration::MAX).unwrap_err();
    assert_eq!(error, ChannelError::Wait(Errno::INVAL));
    assert!(error.to_string().contains("wait"), "{error}");
}

/// Receives one SDU, which the test has already seen arrive or sent itself.
fn recv_sdu<'a>(channel: &Channel, buf: &'a mut [u8; BUFFER_LEN]) -> &'a [u8] {
    let received = channel.recv(buf).unwrap();
    let Received::Sdu(len) = received else {
        panic!("not a whole SDU: {received:?}");
    };
    &buf[..len]
}

#[test]
fn a_find_information_exchange_reads_back_across_a_socketpair() {
    let (host, pods) = channel_pair();
    let (idle_host, _idle_pods) = channel_pair();
    let watched = [&idle_host, &host];
    let mut buf = [0_u8; BUFFER_LEN];

    host.send(&att::find_information_request(FIRST_HANDLE, LAST_HANDLE))
        .unwrap();
    let request = recv_sdu(&pods, &mut buf);
    assert_eq!(request, [0x04, 0x01, 0x00, 0xff, 0xff]);
    assert_eq!(AttPdu::parse(request), Ok(AttPdu::Request { opcode: 0x04 }));
    pods.send(&[0x05, 0x01, 0x01, 0x00, 0x00, 0x28, 0x02, 0x00, 0x03, 0x28])
        .unwrap();
    assert_eq!(wait_any(&watched, READY_WAIT), Ok(Some(1)));
    let reply = recv_sdu(&host, &mut buf);
    let Ok(AttPdu::Information(pairs)) = AttPdu::parse(reply) else {
        panic!("not a Find Information reply: {reply:02x?}");
    };
    let listed: Vec<_> = pairs.collect();
    let expected =
        [(0x0001, 0x2800), (0x0002, att::CHARACTERISTIC_DECLARATION)].map(|(handle, uuid)| {
            HandleInfo {
                handle,
                uuid: Uuid::Short(uuid),
            }
        });
    assert_eq!(listed, expected);

    let next = listed[1].handle + 1;
    host.send(&att::find_information_request(next, LAST_HANDLE))
        .unwrap();
    let [opcode, ..] = *recv_sdu(&pods, &mut buf) else {
        panic!("the second request arrived empty");
    };
    pods.send(&att::error_response(opcode, next, att::ATTRIBUTE_NOT_FOUND))
        .unwrap();
    assert_eq!(wait_any(&watched, READY_WAIT), Ok(Some(1)));
    let end_of_table = AttPdu::Error {
        request: 0x04,
        handle: 0x0003,
        code: att::ATTRIBUTE_NOT_FOUND,
    };
    assert_eq!(AttPdu::parse(recv_sdu(&host, &mut buf)), Ok(end_of_table));
}

#[test]
fn try_send_on_a_full_buffer_is_again_and_returns_at_once() {
    let (near, _far) = channel_pair();
    set_socket_timeout(&near.fd, Timeout::Send, Some(SEND_TIMEOUT)).unwrap();
    let mut last = None;
    for _ in 0..FILL_LIMIT {
        let before = Instant::now();
        let sent = near.try_send(&[0x5a]);
        if let Err(error) = sent {
            last = Some((error, before.elapsed()));
            break;
        }
    }
    let (error, took) = last.expect("the send buffer never filled");
    assert_eq!(error, ChannelError::Send(Errno::AGAIN));
    assert!(took < AT_ONCE, "the full buffer took {took:?}");
}

#[test]
fn try_send_keeps_message_boundaries() {
    let (near, far) = channel_pair();
    let sizes = [1, MIDDLE_SDU_LEN, BUFFER_LEN];
    for (fill, size) in [0x11_u8, 0x22, 0x33].into_iter().zip(sizes) {
        near.try_send(&vec![fill; size]).unwrap();
    }
    let mut buf = [0_u8; BUFFER_LEN];
    for (fill, size) in [0x11_u8, 0x22, 0x33].into_iter().zip(sizes) {
        assert_eq!(far.recv(&mut buf).unwrap(), Received::Sdu(size));
        assert!(buf[..size].iter().all(|byte| *byte == fill));
    }
}

#[test]
fn connect_without_bluetooth_is_an_error_not_a_panic() {
    let peer = "02:00:00:00:00:01".parse().unwrap();
    let error = connect(peer, CONTROL_PSM, Duration::from_secs(1)).unwrap_err();
    // A host with no Bluetooth socket fails at `Socket`; one with it fails at `Connect`.
    match socket_with(
        AddressFamily::BLUETOOTH,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    ) {
        Ok(_) => assert!(matches!(error, ChannelError::Connect(_)), "{error:?}"),
        Err(errno) => assert_eq!(error, ChannelError::Socket(errno)),
    }
    assert!(!error.to_string().contains("02:00"), "{error}");
    assert!(!format!("{error:?}").contains("02:00"), "{error:?}");
}

#[test]
fn every_error_names_its_step() {
    let errno = Errno::PIPE;
    for (error, step) in [
        (
            ChannelError::Socket(errno),
            "could not open the L2CAP socket",
        ),
        (
            ChannelError::Connect(errno),
            "could not connect the L2CAP channel",
        ),
        (
            ChannelError::Timeout(errno),
            "could not set the L2CAP socket timeout",
        ),
        (
            ChannelError::Security(errno),
            "could not set the L2CAP security level",
        ),
        (
            ChannelError::Option {
                call: "getsockopt",
                imtu: None,
                errno,
            },
            "getsockopt(L2CAP_OPTIONS) failed",
        ),
        (
            ChannelError::Recv(errno),
            "could not receive from the L2CAP channel",
        ),
        (
            ChannelError::Send(errno),
            "could not send on the L2CAP channel",
        ),
        (
            ChannelError::Wait(errno),
            "could not wait on the L2CAP channels",
        ),
    ] {
        assert_eq!(error.to_string(), format!("{step}: {errno}"));
    }
    assert_eq!(
        ChannelError::ShortSend { sent: 3, len: 19 }.to_string(),
        "could not send on the L2CAP channel: only 3 of 19 bytes went out"
    );
}
