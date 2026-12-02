//! The fake's private D-Bus server, its reaction thread and the connection shared with tests.

use std::future::{Future, poll_fn};
use std::ops::Deref;
use std::panic;
use std::pin::Pin;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;
use std::thread::{self, JoinHandle};

use tokio::runtime::{Builder as RuntimeBuilder, Handle};
use tokio::sync::oneshot;
use tokio::task::JoinSet;
use tokio::time::timeout;
use zbus::connection::Builder;
use zbus::export::futures_core::Stream;
use zbus::export::serde::Serialize;
use zbus::message::Type;
use zbus::names::{InterfaceName, MemberName};
use zbus::zvariant::DynamicType;
use zbus::{Connection, Message, MessageStream};

use super::super::HANG_LIMIT;
use super::monitor::{self, Registration};
use super::{Bluez, Call, DEVICE_INTERFACE, DevicePath, Objects};

const BLUEZ_NAME: &str = "org.bluez";
const BUS_DRIVER: &str = "org.freedesktop.DBus";
/// Every name leaving the bus, which ends the registrations its owner made.
const NAMES_LEAVING: &str = "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged'";
const THREAD_NAME: &str = "fake-bluez";
const REACTOR_THREAD: &str = "fake-bluez-reactions";
/// Answered calls waiting for their reaction; a test makes a handful.
const REACTIONS_QUEUE: usize = 16;

/// The serving thread and the sender that ends it.
type Server = (oneshot::Sender<()>, JoinHandle<()>);

/// Declared in the order they must end: the reactions use the server.
pub(crate) struct FakeBluez {
    bluez: Bluez,
    reactor: Option<JoinHandle<()>>,
    server: Option<Server>,
}

/// What the serving thread does with a call: send these messages in order, the reply last, send them late, send nothing, or read an application.
pub(super) enum Answer {
    Send(Vec<Message>),
    Late(Vec<Message>),
    Held,
    Register(Registration),
}

impl FakeBluez {
    /// Serves the object manager at `/` on the bus at `bus_address`, owning `org.bluez` when `own_name` is set.
    pub(crate) fn start(bus_address: &str, own_name: bool) -> Self {
        let objects = Arc::new(Mutex::new(Objects::default()));
        let (stop, stopped) = oneshot::channel();
        let (ready, started) = mpsc::channel();
        let address = bus_address.to_owned();
        let shared = Arc::clone(&objects);
        let thread = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || run(&address, own_name, &shared, stopped, &ready))
            .unwrap();
        let (connection, handle) = started
            .recv_timeout(HANG_LIMIT)
            .expect("the fake BlueZ on the bus");
        Self {
            bluez: Bluez {
                connection,
                handle,
                objects,
            },
            reactor: None,
            server: Some((stop, thread)),
        }
    }

    /// Runs `reaction` on one thread of its own, in arrival order, for each call `calls` lists that the fake answers with success, except `RegisterMonitor`, `UnregisterMonitor` and a `Connect` to a device already connected when the call arrives; it may run before the reply is sent.
    pub(crate) fn on_call(&mut self, reaction: impl Fn(&Bluez, &Call) + Send + 'static) {
        let (sender, answered) = mpsc::sync_channel(REACTIONS_QUEUE);
        self.lock().reactions = Some(sender);
        let bluez = self.bluez.clone();
        let thread = thread::Builder::new()
            .name(REACTOR_THREAD.to_owned())
            .spawn(move || {
                for call in answered {
                    reaction(&bluez, &call);
                }
            })
            .unwrap();
        self.reactor = Some(thread);
    }

    /// Whether the serving thread has ended on its own.
    pub(crate) fn stopped_serving(&self) -> bool {
        self.server
            .as_ref()
            .is_none_or(|(_, thread)| thread.is_finished())
    }

    /// Ends the reactor once the reactions already queued ran; they emit through the server, so it ends first.
    fn end_reactions(&mut self) -> Option<thread::Result<()>> {
        self.lock().reactions = None;
        self.reactor.take().map(JoinHandle::join)
    }

    /// Ends the reactions and the serving thread, failing the test if either panicked or the serving stopped before.
    pub(crate) fn finish(mut self) {
        if let Some(Err(panic)) = self.end_reactions() {
            panic::resume_unwind(panic);
        }
        let (stop, thread) = self.server.take().expect("a serving fake BlueZ");
        assert!(
            !thread.is_finished(),
            "the fake BlueZ stopped serving before the end of the test"
        );
        // A thread gone by now ended in a panic, which the join reports.
        stop.send(()).ok();
        assert!(thread.join().is_ok(), "the fake BlueZ panicked");
    }
}

impl Deref for FakeBluez {
    type Target = Bluez;

    fn deref(&self) -> &Bluez {
        &self.bluez
    }
}

impl Bluez {
    pub(crate) fn drop_name(&self) {
        let released = self
            .handle
            .block_on(self.connection.release_name(BLUEZ_NAME));
        assert!(released.unwrap(), "the fake BlueZ did not own {BLUEZ_NAME}");
    }

    pub(crate) fn take_name(&self) {
        self.handle
            .block_on(self.connection.request_name(BLUEZ_NAME))
            .unwrap();
    }

    /// Calls `method` on the device's `Device1` over the bus, as the daemon would.
    pub(crate) fn call_device(&self, path: &DevicePath, method: &str) {
        let call = self.connection.call_method(
            Some(BLUEZ_NAME),
            path.0.as_str(),
            Some(DEVICE_INTERFACE),
            method,
            &(),
        );
        self.handle
            .block_on(async { timeout(HANG_LIMIT, call).await })
            .unwrap_or_else(|_| panic!("{method} unanswered after {HANG_LIMIT:?}"))
            .unwrap();
    }

    pub(super) fn emit(
        &self,
        path: &str,
        interface: &str,
        member: &str,
        body: &(impl Serialize + DynamicType),
    ) {
        let emitted = self
            .connection
            .emit_signal(None::<&str>, path, interface, member, body);
        self.handle.block_on(emitted).unwrap();
    }

    pub(super) fn send(&self, messages: Vec<Message>) {
        self.handle.block_on(async {
            for message in messages {
                self.connection.send(&message).await.unwrap();
            }
        });
    }
}

impl Drop for FakeBluez {
    fn drop(&mut self) {
        let reacted = self.end_reactions();
        let served = self.server.take().map(|(stop, thread)| {
            // A thread that already ended dropped its receiver, which is the end wanted.
            stop.send(()).ok();
            thread.join()
        });
        for ended in [reacted, served].into_iter().flatten() {
            if let Err(panic) = ended
                && !thread::panicking()
            {
                panic::resume_unwind(panic);
            }
        }
    }
}

/// The unique name a `NameOwnerChanged` of the bus says has left; sample body `(":1.7", ":1.7", "")`.
fn name_left(message: &Message) -> Option<String> {
    let header = message.header();
    let signal = message.message_type() == Type::Signal
        && header.interface().map(InterfaceName::as_str) == Some(BUS_DRIVER)
        && header.member().map(MemberName::as_str) == Some("NameOwnerChanged");
    if !signal {
        return None;
    }
    let (name, _, owner): (String, String, String) = message.body().deserialize().ok()?;
    owner.is_empty().then_some(name)
}

/// What the serving thread waits on: the stop, the next message, or a registration read that ended.
enum Event {
    Stop,
    Message(Option<zbus::Result<Message>>),
    Read(Result<(), tokio::task::JoinError>),
}

/// The thread's body: connects, owns the name if asked, hands the connection back, then answers calls until stopped.
fn run(
    address: &str,
    own_name: bool,
    objects: &Arc<Mutex<Objects>>,
    mut stopped: oneshot::Receiver<()>,
    ready: &mpsc::Sender<(Connection, Handle)>,
) {
    let runtime = RuntimeBuilder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let connection = Builder::address(address).build().await.unwrap();
        let mut calls = MessageStream::from(&connection);
        let driver = Some(BUS_DRIVER);
        let watch = connection.call_method(
            driver,
            "/org/freedesktop/DBus",
            driver,
            "AddMatch",
            &(NAMES_LEAVING,),
        );
        watch.await.unwrap();
        if own_name {
            connection.request_name(BLUEZ_NAME).await.unwrap();
        }
        ready.send((connection.clone(), Handle::current())).unwrap();
        let mut registrations = JoinSet::new();
        loop {
            let next = poll_fn(|context| {
                if Pin::new(&mut stopped).poll(context).is_ready() {
                    return Poll::Ready(Event::Stop);
                }
                if let Poll::Ready(Some(read)) = registrations.poll_join_next(context) {
                    return Poll::Ready(Event::Read(read));
                }
                Pin::new(&mut calls).poll_next(context).map(Event::Message)
            });
            let call = match next.await {
                Event::Stop => {
                    while let Some(read) = registrations.try_join_next() {
                        if let Err(error) = read
                            && error.is_panic()
                        {
                            panic::resume_unwind(error.into_panic());
                        }
                    }
                    return;
                }
                Event::Read(Ok(())) => continue,
                Event::Read(Err(error)) => panic::resume_unwind(error.into_panic()),
                Event::Message(Some(Ok(call))) => call,
                Event::Message(Some(Err(error))) => {
                    panic!("the fake BlueZ cannot read its bus: {error}")
                }
                Event::Message(None) => {
                    panic!("the fake BlueZ's bus closed before the end of the test")
                }
            };
            let answer = {
                let mut state = objects.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(owner) = name_left(&call) {
                    state.monitors.forget(&owner);
                    continue;
                }
                if call.message_type() != Type::MethodCall {
                    continue;
                }
                state.answer(&call)
            };
            match answer {
                Answer::Send(messages) => {
                    for message in messages {
                        connection.send(&message).await.unwrap();
                    }
                }
                Answer::Late(messages) => {
                    registrations.spawn(monitor::answer_late(connection.clone(), messages));
                }
                Answer::Held => {}
                Answer::Register(registration) => {
                    let shared = Arc::clone(objects);
                    registrations.spawn(monitor::register(
                        connection.clone(),
                        shared,
                        registration,
                    ));
                }
            }
        }
    });
}
