//! A unix socket in front of a private bus that copies bytes both ways for each client, can cut every client at once, and can add an undefined header field to one message.

use std::io::{self, BufRead, BufReader, Write};
use std::mem;
use std::net::Shutdown;
use std::ops::Range;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use super::wait_for;

/// The first byte of every message. corner: little endian hosts only
const LITTLE_ENDIAN: u8 = b'l';
/// The part of a message before its header fields, and where it holds the lengths of the body and of the fields.
const FIXED_HEADER: usize = 16;
const BODY_LENGTH: Range<usize> = 4..8;
const FIELDS_LENGTH: Range<usize> = 12..16;
/// Every header field, and the body after them, starts on a multiple of this.
const FIELD_ALIGNMENT: usize = 8;
/// Header field code 200, which the D-Bus specification does not define, with the byte 1 as its variant.
const UNKNOWN_FIELD: [u8; 5] = [200, 1, b'y', 0, 1];

/// Whether the next message to a client is to gain `UNKNOWN_FIELD`, and whether one that did was written.
#[derive(Default)]
struct UnknownField {
    wanted: AtomicBool,
    written: AtomicBool,
}

/// One end of each side of every client relayed so far, and the threads copying between them.
#[derive(Default)]
struct Clients {
    streams: Vec<UnixStream>,
    copies: Vec<JoinHandle<()>>,
}

/// Bytes only, so a file descriptor sent along is lost; nothing the daemon or the fakes do on the system bus passes one.
pub(crate) struct Relay {
    path: PathBuf,
    stopping: Arc<AtomicBool>,
    clients: Arc<Mutex<Clients>>,
    unknown_field: Arc<UnknownField>,
    accepting: Option<JoinHandle<Result<(), String>>>,
}

impl Relay {
    /// Listens at `path` and relays each client to the bus socket at `target`.
    pub(crate) fn start(path: &Path, target: &Path) -> Self {
        let listener = UnixListener::bind(path).unwrap_or_else(|error| {
            panic!("the relay cannot listen at {}: {error}", path.display())
        });
        let stopping = Arc::new(AtomicBool::new(false));
        let clients = Arc::new(Mutex::new(Clients::default()));
        let unknown_field = Arc::new(UnknownField::default());
        let accepting = {
            let stopping = Arc::clone(&stopping);
            let clients = Arc::clone(&clients);
            let unknown_field = Arc::clone(&unknown_field);
            let target = target.to_owned();
            thread::spawn(move || accept(&listener, &target, &stopping, &clients, &unknown_field))
        };
        Self {
            path: path.to_owned(),
            stopping,
            clients,
            unknown_field,
            accepting: Some(accepting),
        }
    }

    pub(crate) fn address(&self) -> String {
        format!("unix:path={}", self.path.display())
    }

    /// Adds an undefined header field to the next message to any client, since `dbus-daemon` drops such a field from what it passes on.
    pub(crate) fn add_unknown_field(&self) {
        self.unknown_field.wanted.store(true, Ordering::SeqCst);
    }

    /// Returns once a client's socket took the message with the added field, failing the test if none does.
    pub(crate) fn wait_unknown_field_written(&self) {
        wait_for("a relayed message with an unknown header field", || {
            let written = self.unknown_field.written.load(Ordering::SeqCst);
            written.then_some(())
        });
    }

    /// Closes every relayed connection; the listener stays, so a client that dials again gets through.
    pub(crate) fn cut(&self) {
        let streams = mem::take(&mut lock(&self.clients).streams);
        for stream in streams {
            // A side its peer already closed refuses the shutdown, which is no fault.
            stream.shutdown(Shutdown::Both).ok();
        }
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        // `accept` blocks, so one connection of the relay's own wakes it to see the flag.
        drop(UnixStream::connect(&self.path));
        let accepted = self.accepting.take().map(JoinHandle::join);
        self.cut();
        let copies = mem::take(&mut lock(&self.clients).copies);
        let mut copies_panicked = false;
        for copy in copies {
            copies_panicked |= copy.join().is_err();
        }
        let failure = match accepted {
            Some(Ok(Err(failure))) => Some(failure),
            Some(Err(_)) => Some("the relay's accept thread panicked".to_owned()),
            Some(Ok(Ok(()))) | None if copies_panicked => {
                Some("a relay copy thread panicked".to_owned())
            }
            Some(Ok(Ok(()))) | None => None,
        };
        if let Some(failure) = failure {
            report(&failure);
        }
    }
}

/// Fails the test with `failure`, or names it beside the panic already unwinding, which a second panic would abort.
#[expect(
    clippy::print_stderr,
    reason = "a relay failure under a test's own panic goes into the test's output"
)]
fn report(failure: &str) {
    if thread::panicking() {
        eprintln!("{failure}");
    } else {
        panic!("{failure}");
    }
}

fn lock(clients: &Mutex<Clients>) -> MutexGuard<'_, Clients> {
    clients.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Relays every client until `stopping` is set.
fn accept(
    listener: &UnixListener,
    target: &Path,
    stopping: &AtomicBool,
    clients: &Mutex<Clients>,
    unknown_field: &Arc<UnknownField>,
) -> Result<(), String> {
    loop {
        let (client, _) = listener
            .accept()
            .map_err(|error| format!("the relay cannot accept: {error}"))?;
        if stopping.load(Ordering::SeqCst) {
            return Ok(());
        }
        let bus = UnixStream::connect(target).map_err(|error| {
            format!(
                "the relay cannot reach the bus at {}: {error}",
                target.display()
            )
        })?;
        relay(client, bus, clients, unknown_field)
            .map_err(|error| format!("the relay cannot copy a socket: {error}"))?;
    }
}

/// Starts the two copy threads of one client and keeps a handle on each side for `cut`.
fn relay(
    client: UnixStream,
    bus: UnixStream,
    clients: &Mutex<Clients>,
    unknown_field: &Arc<UnknownField>,
) -> io::Result<()> {
    let streams = [client.try_clone()?, bus.try_clone()?];
    let back = [bus.try_clone()?, client.try_clone()?];
    let mut clients = lock(clients);
    clients.streams.extend(streams);
    clients
        .copies
        .push(thread::spawn(move || copy(&client, &bus)));
    let [from, to] = back;
    let unknown_field = Arc::clone(unknown_field);
    clients.copies.push(thread::spawn(move || {
        copy_to_client(&from, &to, &unknown_field);
    }));
    Ok(())
}

/// Ends on the peer's close, a cut or an error alike, and passes the end on as a close.
fn copy(mut from: &UnixStream, mut to: &UnixStream) {
    io::copy(&mut from, &mut to).ok();
    to.shutdown(Shutdown::Write).ok();
}

/// As `copy`, but one whole message at a time, so that an added field lands inside a message.
fn copy_to_client(from: &UnixStream, mut to: &UnixStream, unknown_field: &UnknownField) {
    let mut from = BufReader::new(from);
    while let Ok(mut message) = read_one(&mut from)
        && let Some(&first) = message.first()
    {
        let adding = first == LITTLE_ENDIAN && unknown_field.wanted.swap(false, Ordering::SeqCst);
        if adding {
            append_unknown_field(&mut message);
        }
        if to.write_all(&message).is_err() {
            break;
        }
        if adding {
            unknown_field.written.store(true, Ordering::SeqCst);
        }
    }
    to.shutdown(Shutdown::Write).ok();
}

/// One message, or one line of the handshake before them, or nothing at the end; sample `OK 6f1c\r\n`, then a header as at `length`, its fields and its body.
fn read_one(from: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut message = Vec::new();
    if from.fill_buf()?.first() == Some(&LITTLE_ENDIAN) {
        message.resize(FIXED_HEADER, 0);
        from.read_exact(&mut message)?;
        let body_length = length(&message, BODY_LENGTH);
        message.resize(body_start(&message).saturating_add(body_length), 0);
        from.read_exact(&mut message[FIXED_HEADER..])?;
    } else {
        from.read_until(b'\n', &mut message)?;
    }
    Ok(message)
}

/// Puts `UNKNOWN_FIELD` after the last header field and leaves the body as it was.
fn append_unknown_field(message: &mut Vec<u8>) {
    let body = message.split_off(body_start(message));
    message.extend(UNKNOWN_FIELD);
    let fields_length = u32::try_from(message[FIXED_HEADER..].len()).unwrap();
    message[FIELDS_LENGTH].copy_from_slice(&fields_length.to_le_bytes());
    message.resize(message.len().next_multiple_of(FIELD_ALIGNMENT), 0);
    message.extend(body);
}

fn body_start(message: &[u8]) -> usize {
    FIXED_HEADER
        .saturating_add(length(message, FIELDS_LENGTH))
        .next_multiple_of(FIELD_ALIGNMENT)
}

/// One length of a fixed header; sample `6c 04 00 01 18 00 00 00 05 00 00 00 75 00 00 00`: 24 bytes of body, 117 of fields.
fn length(message: &[u8], at: Range<usize>) -> usize {
    let bytes = message[at].try_into().unwrap();
    usize::try_from(u32::from_le_bytes(bytes)).unwrap()
}
