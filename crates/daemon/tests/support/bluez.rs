//! A fake BlueZ on a private bus: the object manager at `/`, adapters and devices, served from one thread of its own.

mod barrier;
mod calls;
pub(crate) mod monitor;
mod objects;
mod properties;
mod server;
pub(crate) mod transport;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::runtime::Handle;
use zbus::Connection;

pub(crate) use calls::{Call, DeviceMethod};
use objects::{Managed, Objects, object};
use server::Answer;
pub(crate) use server::FakeBluez;
pub(crate) use transport::TransportPath;

/// The service UUID AirPods list, the one the daemon looks for.
pub(crate) const AAP_UUID: &str = "74ec2172-0bad-4d01-8f77-997b2be0722a";

pub(crate) const DEVICE_INTERFACE: &str = "org.bluez.Device1";
const ADAPTER_INTERFACE: &str = "org.bluez.Adapter1";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const FAILED: &str = "org.bluez.Error.Failed";
const UNKNOWN: &str = "org.freedesktop.DBus.Error.UnknownMethod";
const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdapterPath(pub(crate) String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DevicePath(pub(crate) String);

/// The fake's connection, its runtime and its objects, which the reactions to calls share.
#[derive(Clone)]
pub(crate) struct Bluez {
    connection: Connection,
    handle: Handle,
    objects: Arc<Mutex<Objects>>,
}

impl Bluez {
    fn lock(&self) -> MutexGuard<'_, Objects> {
        self.objects.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
