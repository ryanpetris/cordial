//! Operations shared by the selected Bluetooth adapters. Vendor callbacks copy
//! into their event queue and wake the application; they do not reenter it.
pub use crate::model::link::{ConnectionSecurity, DeviceKind};
use crate::model::{errors::ErrorCode as Error, identifiers::Transport, link::PromptMethod};
use crate::{
    devices::Peer,
    hid,
    link::{LinkId, ServiceId, WriteId},
};
use alloc::{boxed::Box, vec::Vec};

/// A peer and its interval class at connection setup.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConnectionPeer {
    pub peer: Peer,
    pub fast: bool,
}
impl From<Peer> for ConnectionPeer {
    fn from(peer: Peer) -> Self {
        Self { peer, fast: false }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Capabilities {
    pub classic: bool,
    pub ble: bool,
    /// The backend and controller can actively scan while initiating a BLE link.
    pub ble_scan_and_connect: bool,
}
impl Capabilities {
    pub fn supports(self, transport: Transport) -> bool {
        match transport {
            Transport::Classic => self.classic,
            Transport::Ble => self.ble,
        }
    }
}
/// The report types used by the Bluetooth HID transport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReportType {
    Input,
    Output,
    Feature,
}
/// Evidence of a peer's database change without a usable application link.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CacheChange {
    Confirmed,
    /// A possible Service Changed indication. `None` means the handle was lost.
    Candidate(Option<u16>),
}
/// A service's parsed report map, owned from discovery through admission.
pub struct Descriptor {
    pub service: ServiceId,
    pub map: hid::Map,
}
impl Descriptor {
    pub fn from_slice(service: ServiceId, bytes: &[u8]) -> Result<Self, Error> {
        let map = hid::Map::compile(bytes).map_err(|e| {
            if e == hid::Error::Capacity {
                Error::Capacity
            } else {
                Error::UnsupportedHid
            }
        })?;
        Ok(Self { service, map })
    }
    /// Release the transport's transient read buffer before retaining the map.
    pub fn from_owned(service: ServiceId, owned: Vec<u8>) -> Result<Self, Error> {
        if owned.len() > hid::DESCRIPTOR_BYTES {
            return Err(Error::UnsupportedHid);
        }
        let mut scratch = [0; hid::DESCRIPTOR_BYTES];
        let length = owned.len();
        scratch[..length].copy_from_slice(&owned);
        drop(owned);
        Self::from_slice(service, &scratch[..length])
    }
}
/// Most report characteristics a saved BLE layout may describe.
pub const LAYOUT_REPORTS: usize = 32;
/// Most HID services a saved layout may describe.
pub const LAYOUT_SERVICES: usize = 3;

/// A bonded device's HID layout. The application saves it after discovery and
/// supplies it to later connections, which admit input without rediscovering
/// it. The backend then verifies it in the background and reports a change.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Layout {
    /// The raw report map of each HID service, indexed by `ServiceId`.
    /// Classic devices have exactly one.
    pub maps: Vec<ReportMap>,
    /// The device's GATT table. Classic devices have none.
    pub table: Option<crate::gatt::Table>,
    /// The device's GATT Database Hash when it exposes one. A backend given a
    /// layout with a hash reads the device's current hash before using the
    /// layout and discovers the device instead when they differ.
    pub hash: Option<DatabaseHash>,
}
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ReportMap(pub Vec<u8>);
/// The value of the GATT Database Hash characteristic (0x2B2A).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DatabaseHash(pub [u8; 16]);

/// One HID Report characteristic of a BLE device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LayoutReport {
    /// Index of the owning service in `Layout::maps`.
    pub service: u16,
    pub kind: ReportType,
    /// Report ID from the Report Reference descriptor; zero when unnumbered.
    pub id: u8,
    /// Characteristic value handle.
    pub value: u16,
    /// GATT characteristic properties.
    pub properties: u8,
    /// Client Characteristic Configuration descriptor handle; zero when absent.
    pub cccd: u16,
}
impl Layout {
    /// Whether a backend can use this layout for `transport` without discovery.
    pub fn valid(&self, transport: Transport) -> bool {
        let services = self.maps.len();
        (1..=LAYOUT_SERVICES).contains(&services)
            && self
                .maps
                .iter()
                .all(|m| !m.0.is_empty() && m.0.len() <= hid::DESCRIPTOR_BYTES)
            && match transport {
                Transport::Classic => services == 1 && self.table.is_none(),
                Transport::Ble => self
                    .table
                    .as_ref()
                    .and_then(|table| table.interpret().ok())
                    .is_some_and(|handles| handles.services.len() == services),
            }
    }
}

/// Inline data keeps ordinary input free of allocator calls.
pub struct InputReport {
    pub link: LinkId,
    pub service: ServiceId,
    pub report_id: u8,
    length: u16,
    bytes: [u8; hid::REPORT_BYTES],
}
impl InputReport {
    pub fn new(
        link: LinkId,
        service: ServiceId,
        report_id: u8,
        payload: &[u8],
    ) -> Result<Self, Error> {
        if payload.len() > hid::REPORT_BYTES {
            return Err(Error::InputOverflow);
        }
        let mut report = Self {
            link,
            service,
            report_id,
            length: payload.len() as u16,
            bytes: [0; hid::REPORT_BYTES],
        };
        report.bytes[..payload.len()].copy_from_slice(payload);
        Ok(report)
    }
    pub fn payload(&self) -> &[u8] {
        &self.bytes[..self.length as usize]
    }
}
#[allow(clippy::large_enum_variant)] // The bounded callback queue owns input bytes, with no per-report heap allocation.
pub enum Event {
    Ready,
    Failed(Error),
    /// Release all logical links while the backend restarts through its public
    /// lifecycle API. A later Ready resumes ordinary saved-device reconnects.
    Restarting(Error),
    Found {
        scan: u64,
        /// Fresh-pair address when known; identity alone still signals presence.
        address: Option<Peer>,
        peer: Peer,
        connectable: bool,
        kind: DeviceKind,
        name: Box<str>,
        rssi: Option<i16>,
    },
    Incoming {
        attempt: u32,
        peer: Peer,
    },
    Prompt {
        link: LinkId,
        method: PromptMethod,
        value: Option<Box<str>>,
    },
    /// The backend has stored the new bond using its supported native facility.
    /// It waits for adopt() before admitting HID data for an unsaved pairing.
    Bonded {
        link: LinkId,
        identity: Peer,
    },
    /// Security and all report-map setup have completed. Descriptors belong to
    /// their service, and all reports below exclude any prefixed report ID.
    /// `layout` is the newly discovered layout when the backend could not use
    /// a supplied one. BLE can deliver a discovered layout separately after subscriptions finish.
    Connected {
        link: LinkId,
        descriptors: Vec<Descriptor>,
        max_output: usize,
        layout: Option<Layout>,
    },
    /// The backend can route input while it completes HID setup.
    InputReady {
        link: LinkId,
        descriptors: Vec<Descriptor>,
        max_output: usize,
    },
    /// HID setup failed after the backend started forwarding input.
    SetupFailed {
        link: LinkId,
        error: Error,
    },
    /// BLE subscriptions have finished for a link that already forwards input.
    SubscriptionsReady {
        reused: bool,
        link: LinkId,
        layout: Option<Layout>,
    },
    /// Background verification of a supplied layout found a different one.
    /// The backend already routes reports by the new layout; input after this
    /// event belongs to these descriptors.
    Layout {
        link: LinkId,
        descriptors: Vec<Descriptor>,
        layout: Layout,
    },
    /// The link's handles are no longer usable. A new Connected event admits
    /// input again after discovery, or Disconnected ends the link.
    LayoutInvalidated {
        link: LinkId,
    },
    /// A bonded peer may have changed its database before admission or during teardown.
    PeerCacheChange {
        peer: Peer,
        change: CacheChange,
    },
    Security {
        link: LinkId,
        security: ConnectionSecurity,
    },
    Disconnected {
        link: LinkId,
        error: Option<Error>,
    },
    Input(InputReport),
    /// Optional service observation, scoped to a live connection generation.
    Information {
        link: LinkId,
        uuid: u16,
        instance: u8,
        success: bool,
        bytes: Box<[u8]>,
    },
    Written {
        id: WriteId,
        result: Result<(), Error>,
    },
    Read {
        id: WriteId,
        report_type: ReportType,
        result: Result<InputReport, Error>,
    },
}

/// Calls occur in the adapter's supported context. An adapter may marshal them
/// to its vendor task. An accepted call owns all borrowed bytes before returning.
/// Its later completion must carry the supplied generation/operation token.
#[allow(async_fn_in_trait)]
pub trait Bluetooth {
    fn refresh_info(&mut self, _link: LinkId) -> Result<(), Error> {
        Ok(())
    }
    fn info_busy(&self, _link: LinkId) -> bool {
        false
    }

    /// What the backend and controller support, whether or not a transport is
    /// enabled.
    fn capabilities(&self) -> Capabilities;
    /// Enables or disables a transport. The backend starts with Classic
    /// disabled and BLE enabled, keeps the last values across its own restarts,
    /// and applies them whenever it starts. With Classic disabled it is neither
    /// connectable nor discoverable over BR/EDR, does not page or inquire, and
    /// declines incoming Classic connections. With BLE disabled it does not
    /// scan, initiates no accept-list or explicit LE connection, and declines
    /// incoming LE connections. For each transport in `capabilities`, the
    /// application calls it after loading its saved adapter preference and
    /// whenever the backend reports Ready; for a changed transport, it calls it
    /// on every change. An error is a radio failure.
    fn set_transport(&mut self, _transport: Transport, _enabled: bool) -> Result<(), Error> {
        Ok(())
    }
    /// Native database capacity, including the temporary pairing entry.
    fn bond_capacity(&self, _transport: Transport) -> usize {
        0
    }
    /// Replace the BLE peers eligible for controller accept-list reconnection.
    /// Connections are offered through Incoming and must still be admitted.
    fn reconnect(&mut self, peers: &[ConnectionPeer]) -> Result<(), Error>;
    fn scan(&mut self, id: u64, classic: bool, ble: bool) -> Result<(), Error>;
    /// `layout` is the device's saved layout, never supplied when pairing. A
    /// backend that cannot use it discovers the device instead.
    fn connect(
        &mut self,
        link: LinkId,
        peer: ConnectionPeer,
        pairing: bool,
        layout: Option<&Layout>,
    ) -> Result<(), Error>;
    fn incoming(
        &mut self,
        attempt: u32,
        accept: Option<LinkId>,
        layout: Option<&Layout>,
    ) -> Result<(), Error>;
    /// Reject further authentication for this generation. Before Disconnected,
    /// finish native cleanup for a pairing that has not been adopted. Do not
    /// publish later callbacks under a reused slot or remove another live bond.
    fn disconnect(&mut self, link: LinkId);
    /// Accept the bond without releasing the pairing connection reserve.
    fn adopt(&mut self, link: LinkId) -> Result<(), Error>;
    /// Charge an adopted, resident link to its normal transport allowance.
    /// This synchronous handoff cannot fail after the bond has been committed.
    fn promote(&mut self, link: LinkId);
    fn pair_reply(
        &mut self,
        link: LinkId,
        method: PromptMethod,
        accept: bool,
        value: Option<&str>,
    ) -> Result<(), Error>;
    /// Reserve transport capacity before asking Link for the next write. Only
    /// this owner submits requests, so capacity cannot be consumed by a callback.
    fn can_write(&self, link: LinkId) -> bool;
    fn write(
        &mut self,
        id: WriteId,
        service: ServiceId,
        kind: ReportType,
        report_id: Option<u8>,
        payload: &[u8],
    ) -> Result<(), Error>;
    fn read(
        &mut self,
        id: WriteId,
        service: ServiceId,
        kind: ReportType,
        report_id: Option<u8>,
    ) -> Result<(), Error>;
    /// Import/export the portable active database. These operations never change
    /// the committed application store.
    async fn import_bond(&mut self, _bond: &crate::bonds::Bond) -> Result<(), Error> {
        Err(Error::UnsupportedTransport)
    }
    async fn export_bond(&mut self, _peer: Peer) -> Result<crate::bonds::Bond, Error> {
        Err(Error::AuthenticationFailed)
    }
    async fn bonds(&mut self) -> Result<Vec<Peer>, Error>;
    async fn forget(&mut self, peer: Peer) -> Result<(), Error>;
}

/// Application-side event pump. Concrete adapters decide whether vendor work
/// runs in this owner or on a native task; the application loop is unchanged.
#[allow(async_fn_in_trait)]
pub trait EventSource: Bluetooth {
    async fn poll(&mut self);
    fn next_event(&mut self) -> Option<Event>;
    async fn changed(&self);
}

/// Bluetooth SIG Appearance values and Peripheral Class of Device bits.
/// These are discovery hints, not proof of HID support or pairing capability.
pub fn discovery_kind(transport: Transport, value: u32) -> DeviceKind {
    match transport {
        Transport::Ble => match value {
            0x03c1 => DeviceKind::Keyboard,
            0x03c2 => DeviceKind::Mouse,
            0x03c4 => DeviceKind::Gamepad,
            _ => DeviceKind::Unknown,
        },
        Transport::Classic if value & 0x1f00 == 0x0500 && value & 3 == 0 => match value & 0xc0 {
            0x40 => DeviceKind::Keyboard,
            0x80 => DeviceKind::Mouse,
            0xc0 => DeviceKind::KeyboardMouse,
            _ if value & 0x3c == 0x08 => DeviceKind::Gamepad,
            _ => DeviceKind::Unknown,
        },
        _ => DeviceKind::Unknown,
    }
}

#[cfg(test)]
mod discovery_tests {
    use super::*;

    #[test]
    fn advertised_input_kinds_require_the_correct_category() {
        for (transport, value, expected) in [
            (Transport::Ble, 0x03c1, DeviceKind::Keyboard),
            (Transport::Ble, 0x03c2, DeviceKind::Mouse),
            (Transport::Ble, 0x03c0, DeviceKind::Unknown),
            (Transport::Ble, 0x03c4, DeviceKind::Gamepad),
            (Transport::Ble, 0, DeviceKind::Unknown),
            (Transport::Classic, 0x0540, DeviceKind::Keyboard),
            (Transport::Classic, 0x0508, DeviceKind::Gamepad),
            (Transport::Classic, 0x0108, DeviceKind::Unknown),
            (Transport::Classic, 0x2580, DeviceKind::Mouse),
            (Transport::Classic, 0x05c0, DeviceKind::KeyboardMouse),
            (Transport::Classic, 0x05c4, DeviceKind::KeyboardMouse),
            (Transport::Classic, 0x0140, DeviceKind::Unknown),
            (Transport::Classic, 0x0541, DeviceKind::Unknown),
            (Transport::Classic, 0, DeviceKind::Unknown),
        ] {
            assert_eq!(discovery_kind(transport, value), expected);
        }
    }
}
