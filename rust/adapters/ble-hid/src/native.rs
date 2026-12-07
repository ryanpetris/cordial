//! Native hosts own GAP, security, ATT transactions, and bond persistence. This
//! boundary carries owned results to the common HID-over-GATT profile owner.
use alloc::{boxed::Box, vec::Vec};
use cordial_core::model::{errors::ErrorCode as Error, link::PromptMethod};
use cordial_core::{bluetooth::ConnectionPeer, devices::Peer, gatt::Uuid};

/// ATT error code emitted for a change-unaware cache.
pub const ATT_DATABASE_OUT_OF_SYNC: u32 = 0x12;

pub struct Data {
    pub length: u16,
    pub bytes: [u8; 512],
}
impl Data {
    pub fn new(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > 512 {
            return Err(Error::InputOverflow);
        }
        let mut value = Self {
            length: bytes.len() as u16,
            bytes: [0; 512],
        };
        value.bytes[..bytes.len()].copy_from_slice(bytes);
        Ok(value)
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.length)]
    }
}
#[allow(clippy::large_enum_variant)]
pub enum Event {
    Ready,
    Failed(Error),
    /// The host has retired its connections and will publish Ready on resync.
    Restarting(Error),
    Found {
        scan: u64,
        /// On-air address, absent for identity-only presence reports.
        address: Option<Peer>,
        peer: Peer,
        connectable: bool,
        kind: cordial_core::bluetooth::DeviceKind,
        name: Box<str>,
        rssi: i16,
    },
    Incoming {
        attempt: u32,
        peer: Peer,
    },
    Connected {
        token: u32,
        max_output: u16,
    },
    Security {
        token: u32,
        identity: Peer,
        security: cordial_core::bluetooth::ConnectionSecurity,
    },
    Prompt {
        token: u32,
        method: PromptMethod,
        value: Option<Box<str>>,
    },
    Disconnected {
        token: u32,
        error: Option<Error>,
    },
    Service {
        request: u32,
        start: u16,
        end: u16,
        uuid: Uuid,
    },
    Include {
        request: u32,
        /// Handle of the included-service declaration.
        handle: u16,
        start: u16,
        end: u16,
        /// UUID present in the declaration, if any.
        uuid: Option<u16>,
    },
    Characteristic {
        request: u32,
        declaration: u16,
        value: u16,
        properties: u8,
        uuid: Uuid,
    },
    Descriptor {
        request: u32,
        handle: u16,
        uuid: Uuid,
    },
    Data {
        request: u32,
        offset: u16,
        data: Data,
    },
    Complete {
        request: u32,
        result: Result<(), Error>,
        /// The device caused the failure: it returned an ATT error response or a malformed
        /// response. Host and transport failures leave this unset.
        att_error: bool,
    },
    /// The peer ended this request with ATT Database Out Of Sync (0x12).
    DatabaseOutOfSync {
        request: u32,
    },
    /// A secure notice without a known change endpoint, or a notice that could not be queued.
    CacheCandidate {
        peer: Peer,
        handle: Option<u16>,
    },
    /// The host matched the watched endpoint and fenced requests until it is acknowledged.
    CacheChanged {
        token: u32,
        revision: u32,
        peer: Peer,
        handle: u16,
    },
    Notification {
        token: u32,
        handle: u16,
        /// Buffered before admission. The host reports cache candidates separately.
        early: bool,
        data: Data,
    },
}

/// A Service Changed value is an inclusive, nonzero range of ATT handles.
pub fn service_changed(bytes: &[u8]) -> bool {
    let &[lo, hi, end_lo, end_hi] = bytes else {
        return false;
    };
    let start = u16::from_le_bytes([lo, hi]);
    start != 0 && start <= u16::from_le_bytes([end_lo, end_hi])
}

/// Native dispatch uses the observed revision. Submission uses the revision the profile has seen.
#[derive(Clone, Copy)]
pub struct ChangeFence {
    handle: Option<u16>,
    pub observed: u32,
    pub acknowledged: u32,
}
impl Default for ChangeFence {
    fn default() -> Self {
        Self::new()
    }
}
impl ChangeFence {
    pub const fn new() -> Self {
        Self {
            handle: None,
            observed: 0,
            acknowledged: 0,
        }
    }
    pub fn watch(&mut self, handle: Option<u16>) {
        self.handle = handle;
    }
    pub fn observe(&mut self, handle: u16) -> Option<u32> {
        if self.handle != Some(handle) {
            return None;
        }
        self.observed = self.observed.wrapping_add(1).max(1);
        Some(self.observed)
    }
    pub fn watched(&self) -> bool {
        self.handle.is_some()
    }
    pub fn watches(&self, handle: u16) -> bool {
        self.handle == Some(handle)
    }
}

#[allow(async_fn_in_trait)]
pub trait Host {
    /// Whether the host and controller can scan while initiating a BLE link.
    fn scan_and_connect(&self) -> bool;
    fn bond_capacity(&self) -> usize {
        0
    }
    /// Callbacks never reenter the profile owner. Tokens are copied, retained
    /// through completion, and never inferred from a reused connection slot.
    /// Notifications are published only from an encrypted, bonded link.
    fn start(&mut self) -> Result<(), Error>;
    fn next_event(&mut self) -> Option<Event>;
    async fn changed(&self);
    fn scan(&mut self, id: u64, enabled: bool) -> Result<(), Error>;
    fn reconnect(&mut self, peers: &[ConnectionPeer]) -> Result<(), Error>;
    fn incoming(&mut self, attempt: u32, token: Option<u32>) -> Result<(), Error>;
    fn watch_change(&mut self, _token: u32, _handle: Option<u16>) {}
    fn acknowledge_change(&mut self, _token: u32, _revision: u32) {}
    fn connect(&mut self, token: u32, peer: ConnectionPeer, pairing: bool) -> Result<(), Error>;
    fn adopt(&mut self, token: u32) -> Result<(), Error>;
    /// Promote an adopted link before any subsequent admission commands.
    fn promote(&mut self, token: u32);
    /// An error means the host could not accept the request now; the link
    /// is unchanged and the profile repeats the request later.
    fn disconnect(&mut self, token: u32) -> Result<(), Error>;
    fn pair_reply(
        &mut self,
        token: u32,
        method: PromptMethod,
        accept: bool,
        value: Option<&str>,
    ) -> Result<(), Error>;
    /// Lists all primary services in handle order, then completes.
    fn services(&mut self, token: u32, request: u32) -> Result<(), Error>;
    /// Issues one Read By Type request for 0x2802 in `start..=end`, emits the
    /// page's Include events, then completes. Attribute Not Found completes
    /// successfully with no rows.
    fn includes(&mut self, token: u32, request: u32, start: u16, end: u16) -> Result<(), Error>;
    fn characteristics(
        &mut self,
        token: u32,
        request: u32,
        start: u16,
        end: u16,
    ) -> Result<(), Error>;
    fn descriptors(&mut self, token: u32, request: u32, start: u16, end: u16) -> Result<(), Error>;
    fn read(
        &mut self,
        token: u32,
        request: u32,
        handle: u16,
        descriptor: bool,
    ) -> Result<(), Error>;
    /// Reads the value of the first attribute of type `uuid` in the whole
    /// database, delivering Data and Complete like `read`.
    fn read_by_uuid(&mut self, token: u32, request: u32, uuid: u16) -> Result<(), Error>;
    fn subscribe(
        &mut self,
        token: u32,
        request: u32,
        value: u16,
        cccd: u16,
        indications: bool,
    ) -> Result<(), Error>;
    /// The host copies all borrowed bytes before returning. Complete means the
    /// acknowledged write finished, or the host accepted a write command.
    fn write(
        &mut self,
        token: u32,
        request: u32,
        handle: u16,
        bytes: &[u8],
        response: bool,
    ) -> Result<(), Error>;
    /// The host refreshes these identities before publishing Disconnected,
    /// including cancellation before security or MTU setup has completed.
    async fn import_bond(&mut self, _bond: &cordial_core::bonds::Bond) -> Result<(), Error> {
        Err(Error::UnsupportedTransport)
    }
    async fn export_bond(&mut self, _peer: Peer) -> Result<cordial_core::bonds::Bond, Error> {
        Err(Error::AuthenticationFailed)
    }
    fn bonds(&mut self) -> Result<Vec<Peer>, Error>;
    async fn forget(&mut self, peer: Peer) -> Result<(), Error>;
}
