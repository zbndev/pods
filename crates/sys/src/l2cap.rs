//! An L2CAP sequenced packet channel: one `recv` is one SDU.

use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::time::Duration;

use pods_proto::addr::BdAddr;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::net::addr::{SocketAddrArg, SocketAddrLen, SocketAddrOpaque};
use rustix::net::sockopt::{Timeout, set_socket_timeout};
use rustix::net::{AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType, socket_with};

/// The size of `struct sockaddr_l2` in the kernel's include/net/bluetooth/l2cap.h.
const SOCKADDR_L2_LEN: usize = 14;
/// `TryFrom` is not const, so a test holds this equal to `SOCKADDR_L2_LEN`.
const SOCKADDR_L2_SOCKLEN: SocketAddrLen = 14;
/// `l2_cid` is zero for a channel that is reached through a PSM.
const NO_FIXED_CHANNEL: u8 = 0x00;
/// `l2_bdaddr_type` for a classic link, `BDADDR_BREDR` in include/net/bluetooth/bluetooth.h.
const BDADDR_BREDR: u8 = 0x00;
/// The byte the compiler adds after `l2_bdaddr_type` to keep the struct two byte aligned.
const PADDING: u8 = 0x00;
/// The legacy L2CAP socket option level in include/net/bluetooth/bluetooth.h.
const SOL_L2CAP: libc::c_int = 6;
/// The Bluetooth socket option level in include/linux/socket.h.
const SOL_BLUETOOTH: libc::c_int = 274;
/// The link security socket option in include/net/bluetooth/bluetooth.h.
const BT_SECURITY: libc::c_int = 4;
/// Encrypted link security (`BT_SECURITY_MEDIUM` in include/net/bluetooth/bluetooth.h).
pub const BT_SECURITY_MEDIUM: u8 = 2;
/// The size of `struct bt_security` in include/net/bluetooth/bluetooth.h.
const BT_SECURITY_LEN: libc::socklen_t = 2;
/// The BR/EDR channel options in include/net/bluetooth/l2cap.h.
const L2CAP_OPTIONS: libc::c_int = 0x01;
/// The size of `struct l2cap_options` in that header, including its padding.
const L2CAP_OPTIONS_LEN: libc::socklen_t = 12;

#[repr(C)]
struct BtSecurity {
    level: u8,
    key_size: u8,
}

#[repr(C)]
#[derive(Default)]
struct L2capOptions {
    omtu: u16,
    imtu: u16,
    flush_to: u16,
    mode: u8,
    fcs: u8,
    max_tx: u8,
    padding: u8,
    txwin_size: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mtus {
    pub incoming: u16,
    pub outgoing: u16,
}

#[derive(Debug)]
pub struct Channel {
    fd: OwnedFd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Received {
    /// One whole SDU of this many bytes is in the buffer.
    Sdu(usize),
    /// The SDU was `full_len` bytes; the buffer holds its start and the rest is gone.
    Truncated { full_len: usize },
    /// Nothing to read: the receive timeout passed, or `try_recv` found no SDU waiting.
    TimedOut,
    /// A read of zero bytes: the peer closed the channel, and an empty SDU would look the same.
    Closed,
}

/// The step that failed and the kernel's reason; never the peer address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ChannelError {
    #[error("could not open the L2CAP socket: {0}")]
    Socket(Errno),
    /// The peer did not answer or refused; a connect that outlasts the timeout is `EINPROGRESS` (`bt_sock_wait_state` in `net/bluetooth/af_bluetooth.c`).
    #[error("could not connect the L2CAP channel: {0}")]
    Connect(Errno),
    #[error("could not set the L2CAP socket timeout: {0}")]
    Timeout(Errno),
    #[error("could not set the L2CAP security level: {0}")]
    Security(Errno),
    #[error(
        "{call}(L2CAP_OPTIONS) failed{request}: {errno}",
        request = .imtu.map_or_default(|imtu| format!(" for incoming MTU {imtu}"))
    )]
    Option {
        call: &'static str,
        imtu: Option<u16>,
        errno: Errno,
    },
    #[error("could not receive from the L2CAP channel: {0}")]
    Recv(Errno),
    #[error("could not send on the L2CAP channel: {0}")]
    Send(Errno),
    /// The kernel took part of the SDU, which a sequenced packet socket must never do.
    #[error("could not send on the L2CAP channel: only {sent} of {len} bytes went out")]
    ShortSend { sent: usize, len: usize },
    #[error("could not wait on the L2CAP channels: {0}")]
    Wait(Errno),
}

/// `struct sockaddr_l2` as bytes, so that no padding byte is left unwritten.
struct SockaddrL2([u8; SOCKADDR_L2_LEN]);

impl SockaddrL2 {
    // Sample output for 11:22:33:44:55:66 and PSM 0x1001: 1f 00 01 10 66 55 44 33 22 11 00 00 00 00
    #[expect(
        clippy::host_endian_bytes,
        reason = "the kernel reads sa_family_t in host order; the PSM is little endian on every host"
    )]
    fn new(peer: BdAddr, psm: u16) -> Self {
        let [family_0, family_1] = AddressFamily::BLUETOOTH.as_raw().to_ne_bytes();
        let [psm_0, psm_1] = psm.to_le_bytes();
        let [a0, a1, a2, a3, a4, a5] = peer.octets();
        Self([
            family_0,
            family_1,
            psm_0,
            psm_1,
            a5,
            a4,
            a3,
            a2,
            a1,
            a0,
            NO_FIXED_CHANNEL,
            NO_FIXED_CHANNEL,
            BDADDR_BREDR,
            PADDING,
        ])
    }
}

#[expect(
    unsafe_code,
    reason = "rustix has no L2CAP address type, so this crate supplies the one socket address it lacks"
)]
// SAFETY: `f` gets the start of `self.0`, initialised bytes borrowed for the whole call, and `SOCKADDR_L2_SOCKLEN`, which `sockaddr_bytes_are_the_kernel_layout` holds equal to their count; the bytes are a `struct sockaddr_l2`, read and never written.
unsafe impl SocketAddrArg for SockaddrL2 {
    unsafe fn with_sockaddr<R>(
        &self,
        f: impl FnOnce(*const SocketAddrOpaque, SocketAddrLen) -> R,
    ) -> R {
        f(self.0.as_ptr().cast(), SOCKADDR_L2_SOCKLEN)
    }
}

/// Opens the channel `psm` names on `peer`; `timeout` bounds the connect and every later send.
pub fn connect(peer: BdAddr, psm: u16, timeout: Duration) -> Result<Channel, ChannelError> {
    connect_on(open_socket()?, peer, psm, timeout, None)
}

/// Opens the channel with a requested incoming MTU in bytes.
pub fn connect_with_imtu(
    peer: BdAddr,
    psm: u16,
    timeout: Duration,
    imtu: u16,
) -> Result<Channel, ChannelError> {
    connect_on(open_socket()?, peer, psm, timeout, Some(imtu))
}

fn open_socket() -> Result<OwnedFd, ChannelError> {
    // Protocol `None` is 0, which is `BTPROTO_L2CAP` in include/net/bluetooth/bluetooth.h.
    socket_with(
        AddressFamily::BLUETOOTH,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )
    .map_err(ChannelError::Socket)
}

fn connect_on(
    fd: OwnedFd,
    peer: BdAddr,
    psm: u16,
    timeout: Duration,
    imtu: Option<u16>,
) -> Result<Channel, ChannelError> {
    // A blocking L2CAP connect waits no longer than the send timeout (l2cap_sock_connect in net/bluetooth/l2cap_sock.c).
    set_socket_timeout(&fd, Timeout::Send, Some(timeout)).map_err(ChannelError::Timeout)?;
    if imtu.is_some() {
        l2cap_options(&fd, imtu)?;
    }
    set_security(&fd)?;
    // No test sees which PSM this dials; only a connect to a second PSM on hardware proves it.
    rustix::net::connect(&fd, &SockaddrL2::new(peer, psm)).map_err(ChannelError::Connect)?;
    Ok(Channel { fd })
}

fn set_security(fd: &OwnedFd) -> Result<(), ChannelError> {
    let security = BtSecurity {
        level: BT_SECURITY_MEDIUM,
        key_size: 0,
    };
    #[expect(
        unsafe_code,
        reason = "rustix 1.1.6 has no BT_SECURITY socket option binding"
    )]
    // SAFETY: the descriptor stays open and security is an initialized 2-byte C struct, checked by the layout test; setsockopt reads those 2 bytes.
    let result = unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            SOL_BLUETOOTH,
            BT_SECURITY,
            (&raw const security).cast(),
            BT_SECURITY_LEN,
        )
    };
    if result < 0 {
        let errno = Errno::from_io_error(&std::io::Error::last_os_error()).unwrap_or(Errno::IO);
        return Err(ChannelError::Security(errno));
    }
    Ok(())
}

fn l2cap_options(fd: &OwnedFd, imtu: Option<u16>) -> Result<L2capOptions, ChannelError> {
    let mut options = L2capOptions::default();
    let mut len = L2CAP_OPTIONS_LEN;
    #[expect(unsafe_code, reason = "rustix 1.1.6 has no L2CAP option binding")]
    #[expect(
        clippy::multiple_unsafe_ops_per_block,
        reason = "the two calls share the same kernel options layout"
    )]
    // SAFETY: the descriptor stays open and options is an initialized 12-byte C struct, checked by the layout test; getsockopt writes at most len bytes and updates len, and setsockopt reads those same 12 bytes.
    unsafe {
        if libc::getsockopt(
            fd.as_raw_fd(),
            SOL_L2CAP,
            L2CAP_OPTIONS,
            (&raw mut options).cast(),
            &raw mut len,
        ) < 0
        {
            return Err(option_error("getsockopt", imtu));
        }
        if len != L2CAP_OPTIONS_LEN {
            return Err(ChannelError::Option {
                call: "getsockopt",
                imtu,
                errno: Errno::INVAL,
            });
        }
        if let Some(imtu) = imtu {
            options.imtu = imtu;
            if libc::setsockopt(
                fd.as_raw_fd(),
                SOL_L2CAP,
                L2CAP_OPTIONS,
                (&raw const options).cast(),
                len,
            ) < 0
            {
                return Err(option_error("setsockopt", Some(imtu)));
            }
        }
    }
    Ok(options)
}

fn option_error(call: &'static str, imtu: Option<u16>) -> ChannelError {
    let errno = Errno::from_io_error(&std::io::Error::last_os_error()).unwrap_or(Errno::IO);
    ChannelError::Option { call, imtu, errno }
}

/// Waits until one of `channels` has something to read or has hung up and returns its index, the lowest when several do; `None` is `timeout` passing first. A signal that runs a handler ends the wait as `Err(ChannelError::Wait(Errno::INTR))`, whatever its restart flag, and is never retried here, so the caller can check its stop flag.
pub fn wait_any(channels: &[&Channel], timeout: Duration) -> Result<Option<usize>, ChannelError> {
    // A wait longer than the kernel's seconds field holds is refused with the errno the kernel gives a bad timeout.
    let Ok(timeout) = Timespec::try_from(timeout) else {
        return Err(ChannelError::Wait(Errno::INVAL));
    };
    let mut fds: Vec<PollFd<'_>> = channels
        .iter()
        .map(|channel| PollFd::new(&channel.fd, PollFlags::IN))
        .collect();
    poll(&mut fds, Some(&timeout)).map_err(ChannelError::Wait)?;
    // The kernel reports a hang up or an error whether asked or not, and `recv` then says which it was.
    Ok(fds.iter().position(|fd| !fd.revents().is_empty()))
}

/// Wraps any connected `SOCK_SEQPACKET` socket.
#[must_use]
pub fn from_fd(fd: OwnedFd) -> Channel {
    Channel { fd }
}

/// For a caller that waits on the socket through its own poller.
impl AsRawFd for Channel {
    fn as_raw_fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }
}

impl Channel {
    /// Reads the incoming and outgoing MTUs in bytes from the socket.
    pub fn mtus(&self) -> Result<Mtus, ChannelError> {
        let options = l2cap_options(&self.fd, None)?;
        Ok(Mtus {
            incoming: options.imtu,
            outgoing: options.omtu,
        })
    }

    /// Makes `recv` return `TimedOut` after waiting this long; zero is refused.
    pub fn set_recv_timeout(&self, timeout: Duration) -> Result<(), ChannelError> {
        set_socket_timeout(&self.fd, Timeout::Recv, Some(timeout)).map_err(ChannelError::Timeout)
    }

    /// Reads one SDU into `buf`; with a receive timeout set, a signal ends the wait as `Err(ChannelError::Recv(Errno::INTR))` and is never retried here, so the caller can check its stop flag (with none set, the kernel restarts the read for a handler installed with `SA_RESTART`).
    pub fn recv(&self, buf: &mut [u8]) -> Result<Received, ChannelError> {
        self.recv_with(buf, RecvFlags::empty())
    }

    /// Reads one SDU into `buf` without waiting; `TimedOut` means none has come yet.
    pub fn try_recv(&self, buf: &mut [u8]) -> Result<Received, ChannelError> {
        self.recv_with(buf, RecvFlags::DONTWAIT)
    }

    fn recv_with(&self, buf: &mut [u8], flags: RecvFlags) -> Result<Received, ChannelError> {
        // `TRUNC` makes the kernel return the length of the whole SDU, not of the part that fitted.
        match rustix::net::recv(&self.fd, buf, RecvFlags::TRUNC | flags) {
            Ok((_, 0)) => Ok(Received::Closed),
            Ok((copied, full_len)) if full_len > copied => Ok(Received::Truncated { full_len }),
            Ok((copied, _)) => Ok(Received::Sdu(copied)),
            Err(Errno::AGAIN) => Ok(Received::TimedOut),
            Err(errno) => Err(ChannelError::Recv(errno)),
        }
    }

    pub fn send(&self, sdu: &[u8]) -> Result<(), ChannelError> {
        self.send_with(sdu, SendFlags::empty())
    }

    /// Writes one SDU without waiting; a full send buffer is `Err(ChannelError::Send(Errno::AGAIN))`.
    pub fn try_send(&self, sdu: &[u8]) -> Result<(), ChannelError> {
        self.send_with(sdu, SendFlags::DONTWAIT)
    }

    fn send_with(&self, sdu: &[u8], flags: SendFlags) -> Result<(), ChannelError> {
        let len = sdu.len();
        let sent = rustix::net::send(&self.fd, sdu, flags).map_err(ChannelError::Send)?;
        if sent == len {
            Ok(())
        } else {
            Err(ChannelError::ShortSend { sent, len })
        }
    }
}

#[cfg(test)]
mod tests;
