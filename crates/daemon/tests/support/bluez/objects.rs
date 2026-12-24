//! The fake's adapters, devices, transports and recorded calls.

use std::collections::HashMap;
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

use pods_proto::addr::BdAddr;
use zbus::names::{InterfaceName, MemberName};
use zbus::{Message, ObjectPath, OwnedObjectPath, OwnedVariant, Str, Variant};

use super::barrier::Barrier;
use super::calls::record;
use super::monitor::{MANAGER_INTERFACE, Monitors};
use super::transport::{TRANSPORT_INTERFACE, Transports};
use super::{
    ADAPTER_INTERFACE, AdapterPath, Answer, Bluez, Call, DEVICE_INTERFACE, DeviceMethod,
    DevicePath, FAILED, OBJECT_MANAGER, PROPERTIES, TransportPath, UNKNOWN,
};

const ADAPTER_PREFIX: &str = "/org/bluez/";

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum FaultScope {
    #[default]
    Off,
    All,
    Recorded,
}

impl FaultScope {
    fn applies(self, recorded: bool) -> bool {
        match self {
            Self::Off => false,
            Self::All => true,
            Self::Recorded => recorded,
        }
    }
}

#[derive(Default)]
pub(super) struct Objects {
    pub(super) adapters: Vec<Adapter>,
    pub(super) devices: HashMap<String, Device>,
    transports: Transports,
    pub(super) monitors: Monitors,
    /// Every change of a device object's connection, its adding and its removal included, oldest first.
    edges: Vec<Edge>,
    /// Each call recorded with when it reached the fake.
    calls: Vec<(Instant, Call)>,
    hold: FaultScope,
    fail: FaultScope,
    pub(super) fail_paired_read: bool,
    /// When each `GetManagedObjects` call reached the fake, held ones included.
    sweeps: Vec<Instant>,
    pub(super) barrier: Barrier,
    pub(super) reactions: Option<SyncSender<Call>>,
}

pub(super) struct Adapter {
    pub(super) path: String,
    pub(super) powered: bool,
}

pub(super) struct Device {
    adapter: String,
    address: BdAddr,
    uuids: Vec<String>,
    connected: bool,
    paired: bool,
    bonded: Option<bool>,
    modalias: Option<String>,
}

struct Edge {
    at: Instant,
    address: BdAddr,
    path: String,
    connected: bool,
}

/// The body of `GetManagedObjects`: path, then interface, then property.
pub(super) type Managed = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>>;

impl Bluez {
    /// Adds a powered adapter named after the count of adapters before it: `hci0` first.
    pub(crate) fn add_adapter(&self) -> AdapterPath {
        let count = self.lock().adapters.len();
        self.add_adapter_at(&format!("hci{count}"))
    }

    /// Adds a powered adapter at `/org/bluez/<name>`.
    pub(crate) fn add_adapter_at(&self, name: &str) -> AdapterPath {
        let adapter = Adapter {
            path: format!("{ADAPTER_PREFIX}{name}"),
            powered: true,
        };
        let interfaces = HashMap::from([(ADAPTER_INTERFACE.to_owned(), adapter.properties())]);
        let path = adapter.path.clone();
        {
            let mut objects = self.lock();
            let taken = objects.adapters.iter().any(|known| known.path == path);
            assert!(!taken, "the fake already has an adapter at {path}");
            objects.adapters.push(adapter);
        }
        self.emit(
            "/",
            OBJECT_MANAGER,
            "InterfacesAdded",
            &(object(&path), interfaces),
        );
        AdapterPath(path)
    }

    /// Powers the adapter on or off and emits `PropertiesChanged` for it; an adapter off hears no advert.
    pub(crate) fn power(&self, adapter: &AdapterPath, on: bool) {
        let lost = {
            let mut objects = self.lock();
            let found = objects
                .adapters
                .iter_mut()
                .find(|known| known.path == adapter.0);
            found.expect("an adapter of the fake").powered = on;
            if on {
                Vec::new()
            } else {
                objects.monitors.power_down(&adapter.0)
            }
        };
        let changed = HashMap::from([("Powered", OwnedVariant::from(on))]);
        let body = (ADAPTER_INTERFACE, changed, Vec::<String>::new());
        self.emit(&adapter.0, PROPERTIES, "PropertiesChanged", &body);
        self.send(lost);
    }

    pub(crate) fn add_device(
        &self,
        adapter: &AdapterPath,
        address: BdAddr,
        uuids: &[&str],
        connected: bool,
    ) -> DevicePath {
        let path = format!("{}/dev_{}", adapter.0, octets(address, "_"));
        let device = Device {
            adapter: adapter.0.clone(),
            address,
            uuids: uuids.iter().map(|uuid| (*uuid).to_owned()).collect(),
            connected,
            paired: true,
            bonded: None,
            modalias: None,
        };
        let interfaces = HashMap::from([(DEVICE_INTERFACE.to_owned(), device.properties())]);
        {
            let mut objects = self.lock();
            objects.edge(&path, address, connected);
            objects.devices.insert(path.clone(), device);
        }
        self.emit(
            "/",
            OBJECT_MANAGER,
            "InterfacesAdded",
            &(object(&path), interfaces),
        );
        DevicePath(path)
    }

    /// Emits a BlueZ 5.83+ `org.bluez.Device1.Disconnected(reason, message)` signal for `path`.
    pub(crate) fn emit_disconnected(&self, path: &DevicePath, reason: &str, message: &str) {
        let body = (reason, message);
        self.emit(&path.0, DEVICE_INTERFACE, "Disconnected", &body);
    }

    /// Changes one property of a device and emits `PropertiesChanged` for it.
    pub(crate) fn set(&self, path: &DevicePath, property: &str, value: OwnedVariant) {
        let dropped = self.apply_property(path, property, &value);
        // corner: a disconnect closes the device's streams, so its transports leave first
        self.transports_removed(dropped);
        let changed = HashMap::from([(property, value)]);
        let body = (DEVICE_INTERFACE, changed, Vec::<String>::new());
        self.emit(&path.0, PROPERTIES, "PropertiesChanged", &body);
    }

    /// Changes one property of a device without emitting `PropertiesChanged`, to exercise TOCTOU races.
    pub(crate) fn set_silent(&self, path: &DevicePath, property: &str, value: &OwnedVariant) {
        let _dropped = self.apply_property(path, property, value);
    }

    fn apply_property(
        &self,
        path: &DevicePath,
        property: &str,
        value: &OwnedVariant,
    ) -> Vec<String> {
        let mut objects = self.lock();
        let Objects {
            devices,
            edges,
            transports,
            ..
        } = &mut *objects;
        let device = devices.get_mut(&path.0).expect("a device of the fake");
        let mut dropped = Vec::new();
        match property {
            "Connected" => {
                device.connected = bool::try_from(value).unwrap();
                edges.push(Edge::now(&path.0, device.address, device.connected));
                if !device.connected {
                    dropped = transports.remove_device(&path.0);
                }
            }
            "UUIDs" => device.uuids = Vec::try_from(value.try_clone().unwrap()).unwrap(),
            "Paired" => device.paired = bool::try_from(value).unwrap(),
            "Bonded" => device.bonded = Some(bool::try_from(value).unwrap()),
            "Modalias" => {
                device.modalias = Some(String::try_from(value.try_clone().unwrap()).unwrap());
            }
            _ => {}
        }
        dropped
    }

    /// Emits a `PropertiesChanged` for a device whose body is not the one the interface defines.
    pub(crate) fn emit_unreadable(&self, path: &DevicePath) {
        let body = (DEVICE_INTERFACE, 7_u32);
        self.emit(&path.0, PROPERTIES, "PropertiesChanged", &body);
    }

    /// Adds a `MediaTransport1` under the device and emits `InterfacesAdded` for it.
    pub(crate) fn add_transport(
        &self,
        device: &DevicePath,
        codec: u8,
        configuration: &[u8],
    ) -> TransportPath {
        let (path, interfaces) = {
            let mut objects = self.lock();
            assert!(
                objects.devices.contains_key(&device.0),
                "a device of the fake"
            );
            let path = objects.transports.add(&device.0, codec, configuration);
            let interfaces = objects.transports.interfaces(&path).unwrap();
            (path, interfaces)
        };
        self.emit(
            "/",
            OBJECT_MANAGER,
            "InterfacesAdded",
            &(object(&path), interfaces),
        );
        TransportPath(path)
    }

    /// Removes a device and emits `InterfacesRemoved` for it, after one for each of its transports as BlueZ does.
    pub(crate) fn remove(&self, path: &DevicePath) {
        let transports = {
            let mut objects = self.lock();
            let device = objects
                .devices
                .remove(&path.0)
                .expect("a device of the fake");
            objects.edge(&path.0, device.address, false);
            objects.transports.remove_device(&path.0)
        };
        self.transports_removed(transports);
        let body = (object(&path.0), vec![DEVICE_INTERFACE]);
        self.emit("/", OBJECT_MANAGER, "InterfacesRemoved", &body);
    }

    fn transports_removed(&self, paths: Vec<String>) {
        for path in paths {
            let body = (object(&path), vec![TRANSPORT_INTERFACE]);
            self.emit("/", OBJECT_MANAGER, "InterfacesRemoved", &body);
        }
    }

    /// While set, no method call is answered.
    pub(crate) fn hold_replies(&self, hold: bool) {
        self.lock().hold = if hold {
            FaultScope::All
        } else {
            FaultScope::Off
        };
    }

    /// While set, every method call is answered with `org.bluez.Error.Failed`.
    pub(crate) fn fail_calls(&self, fail: bool) {
        self.lock().fail = if fail {
            FaultScope::All
        } else {
            FaultScope::Off
        };
    }

    /// While set, recorded device/adapter calls are held while property reads still answer.
    pub(crate) fn hold_device_calls(&self, hold: bool) {
        self.lock().hold = if hold {
            FaultScope::Recorded
        } else {
            FaultScope::Off
        };
    }

    /// While set, recorded device/adapter calls fail while property reads still answer.
    pub(crate) fn fail_device_calls(&self, fail: bool) {
        self.lock().fail = if fail {
            FaultScope::Recorded
        } else {
            FaultScope::Off
        };
    }

    /// When each sweep reached the fake, oldest first.
    pub(crate) fn sweeps(&self) -> Vec<Instant> {
        self.lock().sweeps.clone()
    }

    /// Every `Device1` and `Adapter1` method call, oldest first.
    pub(crate) fn calls(&self) -> Vec<Call> {
        self.lock()
            .calls
            .iter()
            .map(|(_, call)| call.clone())
            .collect()
    }

    /// When each call of `method` reached the fake, oldest first.
    pub(crate) fn call_times(&self, method: &DeviceMethod) -> Vec<Instant> {
        let objects = self.lock();
        let of_method = objects
            .calls
            .iter()
            .filter(|(_, call)| call.method == *method);
        of_method.map(|(at, _)| *at).collect()
    }

    /// Whether any object of `address` was connected at `at` or within `slack` before it.
    pub(crate) fn connected_at(&self, address: BdAddr, at: Instant, slack: Duration) -> bool {
        let from = at.checked_sub(slack).unwrap_or(at);
        let objects = self.lock();
        let mut paths: Vec<&str> = objects
            .edges
            .iter()
            .filter(|edge| edge.address == address)
            .map(|edge| edge.path.as_str())
            .collect();
        paths.sort_unstable();
        paths.dedup();
        paths.into_iter().any(|path| {
            let mut connected_at_from = false;
            for edge in objects.edges.iter().filter(|edge| edge.path == path) {
                if edge.at <= from {
                    connected_at_from = edge.connected;
                } else if edge.at <= at && edge.connected {
                    return true;
                }
            }
            connected_at_from
        })
    }
}

impl Objects {
    fn edge(&mut self, path: &str, address: BdAddr, connected: bool) {
        self.edges.push(Edge::now(path, address, connected));
    }

    fn managed(&self) -> Managed {
        let adapters = self.adapters.iter().map(|adapter| {
            let mut interfaces =
                HashMap::from([(ADAPTER_INTERFACE.to_owned(), adapter.properties())]);
            interfaces.extend(self.monitors.manager_of(&adapter.path));
            (object(&adapter.path).into(), interfaces)
        });
        let devices = self.devices.iter().map(|(path, device)| {
            let interfaces = HashMap::from([(DEVICE_INTERFACE.to_owned(), device.properties())]);
            (object(path).into(), interfaces)
        });
        adapters
            .chain(devices)
            .chain(self.transports.managed())
            .chain(self.monitors.managed_devices())
            .collect()
    }

    /// The properties `Get` and `GetAll` read at `path`, a device's, a transport's or an adapter's.
    pub(super) fn properties(&self, path: &str) -> Option<HashMap<String, OwnedVariant>> {
        let adapter = || {
            let adapter = self.adapters.iter().find(|adapter| adapter.path == path)?;
            Some(adapter.properties())
        };
        self.devices
            .get(path)
            .map(Device::properties)
            .or_else(|| self.transports.properties(path))
            .or_else(|| self.monitors.device_properties(path))
            .or_else(adapter)
            .or_else(|| Barrier::properties(path))
    }

    /// The answer to `call`; a sweep's arrival and a device or adapter method are recorded first.
    pub(super) fn answer(&mut self, call: &Message) -> Answer {
        let header = call.header();
        if header.member().map(MemberName::as_str) == Some("GetManagedObjects") {
            self.sweeps.push(Instant::now());
        }
        self.barrier.note(&header);
        let recorded = record(call);
        if let Some(recorded) = &recorded {
            self.calls.push((Instant::now(), recorded.clone()));
        }
        if self.hold.applies(recorded.is_some()) {
            return Answer::Held;
        }
        if self.fail.applies(recorded.is_some()) {
            let failed = Message::error(&header, FAILED).build(&("Failed",)).unwrap();
            return Answer::Send(vec![failed]);
        }
        let interface = header.interface().map(InterfaceName::as_str);
        let member = header.member().map(MemberName::as_str);
        let path = header.path().map(ObjectPath::as_str);
        let reply = match (interface, member, path) {
            (Some(MANAGER_INTERFACE), Some(member), Some(path)) if self.monitors.serves(path) => {
                return self.monitors.answer(call, path, member);
            }
            (Some(MANAGER_INTERFACE), _, _) => {
                Message::error(&header, UNKNOWN).build(&("No manager on this adapter",))
            }
            (Some(OBJECT_MANAGER), Some("GetManagedObjects"), Some("/")) => {
                Message::method_return(&header).build(&self.managed())
            }
            _ if recorded.is_some() => {
                if let (Some(recorded), Some(reactions)) = (recorded, &self.reactions) {
                    // BlueZ emits Connected only on a change; Connect on a connected device only adds profiles.
                    let already_connected = recorded.method == DeviceMethod::Connect
                        && self
                            .devices
                            .get(&recorded.object)
                            .is_some_and(|device| device.connected);
                    if !already_connected && let Err(error) = reactions.try_send(recorded) {
                        panic!("the reaction to a call was lost: {error}");
                    }
                }
                Message::method_return(&header).build(&())
            }
            (Some(PROPERTIES), Some("GetAll"), Some(path)) => match self.properties(path) {
                Some(properties) => {
                    let reply = Message::method_return(&header).build(&properties).unwrap();
                    // Sent on this connection ahead of the reply, so the daemon holds the change before the read can end.
                    let mut messages = Vec::from_iter(self.monitors.advert_at_read(path));
                    messages.push(reply);
                    return Answer::Send(messages);
                }
                None => Message::error(&header, UNKNOWN).build(&("No such object",)),
            },
            (Some(PROPERTIES), Some("Get"), Some(path)) => {
                return self.read_property(call, path);
            }
            _ => Message::error(&header, UNKNOWN).build(&("Not served by the fake",)),
        };
        Answer::Send(vec![reply.unwrap()])
    }
}

impl Adapter {
    fn properties(&self) -> HashMap<String, OwnedVariant> {
        HashMap::from([("Powered".to_owned(), OwnedVariant::from(self.powered))])
    }
}

impl Device {
    /// Every property of `Device1` the daemon may read, and a name holding the address that it must never log.
    fn properties(&self) -> HashMap<String, OwnedVariant> {
        let address = octets(self.address, ":");
        let uuids = OwnedVariant::try_from(Variant::from(self.uuids.clone())).unwrap();
        let modalias = self.modalias.iter().map(|modalias| {
            (
                "Modalias".to_owned(),
                OwnedVariant::from(Str::from(modalias.clone())),
            )
        });
        let mut properties = HashMap::from([
            (
                "Address".to_owned(),
                OwnedVariant::from(Str::from(address.clone())),
            ),
            (
                "Name".to_owned(),
                OwnedVariant::from(Str::from(format!("Pods {address}"))),
            ),
            (
                "Adapter".to_owned(),
                OwnedVariant::from(object(&self.adapter)),
            ),
            ("Paired".to_owned(), OwnedVariant::from(self.paired)),
            ("UUIDs".to_owned(), uuids),
            ("Connected".to_owned(), OwnedVariant::from(self.connected)),
            (
                "ServicesResolved".to_owned(),
                OwnedVariant::from(self.connected),
            ),
        ]);
        properties.extend(modalias);
        if let Some(bonded) = self.bonded {
            properties.insert("Bonded".to_owned(), OwnedVariant::from(bonded));
        }
        properties
    }
}

impl Edge {
    fn now(path: &str, address: BdAddr, connected: bool) -> Self {
        Self {
            at: Instant::now(),
            address,
            path: path.to_owned(),
            connected,
        }
    }
}

pub(super) fn object(path: &str) -> ObjectPath<'static> {
    ObjectPath::try_from(path.to_owned()).unwrap()
}

/// The address as BlueZ writes it, upper case, with `separator` between octets.
fn octets(address: BdAddr, separator: &str) -> String {
    address
        .octets()
        .map(|octet| format!("{octet:02X}"))
        .join(separator)
}
