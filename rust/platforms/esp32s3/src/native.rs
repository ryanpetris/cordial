//! Native GAP/GATT callbacks copy into a bounded queue. Only the application
//! owner runs the common BLE HID profile; native tasks retain their own bonds.
use crate::ble as ffi;
use cordial_ble_hid::native::{Data, Event, Host};
use cordial_core::bluetooth::ConnectionPeer;
use cordial_core::devices::{Peer, display_name};
use cordial_core::gatt::Uuid;
use cordial_core::model::{errors::ErrorCode as Error, identifiers::Transport, link::PromptMethod};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex as Raw},
    channel::Channel,
    signal::Signal,
};
use esp_idf_sys as sys;
use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering},
};

static EVENTS: Channel<Raw, Event, 40> = Channel::new();
static FAULT: AtomicBool = AtomicBool::new(false);
/// The host has failed and its events are no longer read.
static FAILED: AtomicBool = AtomicBool::new(false);
static TAKEN: AtomicBool = AtomicBool::new(false);
static BOND_RESULT: Signal<Raw, (u32, Result<Vec<u8>, Error>)> = Signal::new();
static FORGOTTEN: Signal<Raw, (u32, Result<(), Error>)> = Signal::new();
static CHANGED: Signal<Raw, ()> = Signal::new();
/// Returns when the native host has queued an event.
pub async fn changed() {
    CHANGED.wait().await;
}
// Identities only, not a mirror of opaque keys. Updated by native store owners
// before Ready, after bonding, and after explicit removal.
type BondIdentities = ([ffi::Peer; cordial_core::devices::BLE_DEVICES + 1], usize);
static BONDS: Mutex<Raw, RefCell<Option<BondIdentities>>> = Mutex::new(RefCell::new(None));
type LostChanges = [Option<(Peer, Option<u16>)>; cordial_core::devices::BLE_DEVICES + 1];
static LOST_CHANGES: Mutex<Raw, RefCell<LostChanges>> =
    Mutex::new(RefCell::new([None; cordial_core::devices::BLE_DEVICES + 1]));

fn error(code: u8) -> Error {
    match u32::from(code) {
        ffi::BUSY => Error::Busy,
        ffi::CAPACITY => Error::Capacity,
        ffi::CONNECTION => Error::ConnectionFailed,
        ffi::AUTH => Error::AuthenticationFailed,
        ffi::UNSUPPORTED => Error::UnsupportedHid,
        ffi::STORAGE => Error::StorageFailed,
        ffi::OVERFLOW => Error::InputOverflow,
        ffi::TIMEOUT => Error::Timeout,
        ffi::REPORT_SIZE => Error::HidReportTooLarge,
        _ => Error::RadioUnavailable,
    }
}
fn result(code: i32) -> Result<(), Error> {
    if code == 0 {
        Ok(())
    } else {
        Err(error(code as u8))
    }
}
fn peer(p: ffi::Peer) -> Peer {
    Peer {
        address: p.address,
        random: p.random != 0,
        transport: Transport::Ble,
    }
}
fn native(p: Peer) -> ffi::Peer {
    ffi::Peer {
        address: p.address,
        random: u8::from(p.random),
    }
}
thread_local! {
    // The native callback owns this slot. Payload construction finishes before
    // the event moves into the application queue.
    #[allow(clippy::missing_const_for_thread_local)]
    static PENDING_EVENT: RefCell<Event> = const { RefCell::new(Event::Ready) };
}
unsafe extern "C" fn receive(pointer: *const ffi::Event) {
    let event = unsafe { &*pointer };
    let result = PENDING_EVENT.with_borrow_mut(|pending| {
        let enqueue = if u32::from(event.kind) == ffi::BONDS {
            copy_bonds(event)?
        } else {
            copy_event(event, pending)?
        };
        if enqueue {
            send_event(pending)?;
        }
        Ok::<(), Error>(())
    });
    if result.is_err() {
        if matches!(
            u32::from(event.kind),
            ffi::CACHE_CANDIDATE | ffi::CACHE_CHANGED
        ) {
            let peer = peer(event.peer);
            let handle = (event.handle != 0).then_some(event.handle);
            LOST_CHANGES.lock(|entries| {
                let mut entries = entries.borrow_mut();
                if let Some(entry) = entries.iter_mut().flatten().find(|e| e.0 == peer) {
                    if entry.1 != handle {
                        entry.1 = None;
                    }
                } else if let Some(entry) = entries.iter_mut().find(|e| e.is_none()) {
                    *entry = Some((peer, handle));
                }
            });
        }
        FAULT.store(true, Ordering::Release);
    }
    CHANGED.signal(());
}
#[inline(never)]
fn send_event(event: &mut Event) -> Result<(), Error> {
    wait_for_room();
    EVENTS
        .try_send(std::mem::replace(event, Event::Ready))
        .map_err(|_| Error::Capacity)
}
// Inventory callbacks update identities without constructing a payload event.
#[inline(never)]
fn copy_bonds(e: &ffi::Event) -> Result<bool, Error> {
    let size = std::mem::size_of::<ffi::Peer>();
    let length = usize::from(e.length);
    if !length.is_multiple_of(size)
        || length / size > cordial_core::devices::BLE_DEVICES + 1
        || length != 0 && e.data.is_null()
    {
        return Err(Error::StorageFailed);
    }
    let mut peers = [ffi::Peer {
        address: [0; 6],
        random: 0,
    }; cordial_core::devices::BLE_DEVICES + 1];
    for (i, out) in peers.iter_mut().take(length / size).enumerate() {
        *out = unsafe { std::ptr::read_unaligned(e.data.add(i * size).cast()) };
    }
    BONDS.lock(|b| *b.borrow_mut() = Some((peers, length / size)));
    Ok(false)
}
#[inline(never)]
fn copy_event(e: &ffi::Event, event: &mut Event) -> Result<bool, Error> {
    let bytes = if e.length == 0 {
        &[]
    } else {
        if e.data.is_null() {
            return Err(Error::InputOverflow);
        }
        unsafe { std::slice::from_raw_parts(e.data, usize::from(e.length)) }
    };
    let token = e.token;
    let request = e.request;
    *event = match u32::from(e.kind) {
        ffi::READY => Event::Ready,
        ffi::FAILED => Event::Failed(error(e.code)),
        ffi::RESTARTING => Event::Restarting(error(e.code)),
        ffi::FOUND => {
            if EVENTS.is_full() {
                return Ok(false);
            }
            Event::Found {
                scan: e.scan,
                address: Some(peer(e.address)),
                peer: peer(e.peer),
                connectable: e.code != 0,
                kind: cordial_core::bluetooth::discovery_kind(Transport::Ble, e.number),
                name: display_name(bytes),
                rssi: e.rssi,
            }
        }
        ffi::INCOMING => Event::Incoming {
            attempt: e.number,
            peer: peer(e.peer),
        },
        ffi::CONNECTED => Event::Connected {
            token,
            max_output: e.number.min(cordial_core::hid::REPORT_BYTES as u32) as u16,
        },
        ffi::SECURITY => Event::Security {
            token,
            identity: peer(e.peer),
            security: cordial_core::bluetooth::ConnectionSecurity {
                bonded: Some(e.bonded != 0),
                encrypted: Some(e.encrypted != 0),
                authenticated: reported_bool(e.authenticated),
                secure_connections: reported_bool(e.secure_connections),
                key_size: (7..=16).contains(&e.key_size).then_some(e.key_size),
            },
        },
        ffi::PROMPT => {
            let method = match u32::from(e.code) {
                ffi::CONFIRM => PromptMethod::ConfirmPasskey,
                ffi::ENTER => PromptMethod::EnterPasskey,
                ffi::DISPLAY => PromptMethod::DisplayPasskey,
                _ => return Err(Error::AuthenticationFailed),
            };
            let value = (method != PromptMethod::EnterPasskey)
                .then(|| format!("{:06}", e.number).into_boxed_str());
            Event::Prompt {
                token,
                method,
                value,
            }
        }
        ffi::DISCONNECTED => Event::Disconnected {
            token,
            error: (e.code != 0).then(|| error(e.code)),
        },
        ffi::SERVICE => Event::Service {
            request,
            start: e.start,
            end: e.end,
            uuid: Uuid::from_wire(bytes)?,
        },
        ffi::INCLUDE => Event::Include {
            request,
            handle: e.handle,
            start: e.start,
            end: e.end,
            uuid: bytes.try_into().ok().map(u16::from_le_bytes),
        },
        ffi::CHARACTERISTIC => Event::Characteristic {
            request,
            declaration: e.start,
            value: e.handle,
            properties: e.properties,
            uuid: Uuid::from_wire(bytes)?,
        },
        ffi::DESCRIPTOR => Event::Descriptor {
            request,
            handle: e.handle,
            uuid: Uuid::from_wire(bytes)?,
        },
        ffi::DATA => Event::Data {
            request,
            offset: e.offset,
            data: Data {
                length: 0,
                bytes: [0; 512],
            },
        },
        ffi::COMPLETE => Event::Complete {
            request,
            result: result(i32::from(e.code)),
            att_error: e.att_error != 0,
        },
        ffi::DATABASE_OUT_OF_SYNC => Event::DatabaseOutOfSync { request },
        ffi::CACHE_CANDIDATE => Event::CacheCandidate {
            peer: peer(e.peer),
            handle: (e.handle != 0).then_some(e.handle),
        },
        ffi::CACHE_CHANGED => Event::CacheChanged {
            token,
            revision: e.number,
            peer: peer(e.peer),
            handle: e.handle,
        },
        ffi::NOTIFICATION => Event::Notification {
            token,
            handle: e.handle,
            early: false,
            data: Data {
                length: 0,
                bytes: [0; 512],
            },
        },
        ffi::BOND_RESULT => {
            BOND_RESULT.signal((request, result(i32::from(e.code)).map(|()| bytes.to_vec())));
            return Ok(false);
        }
        ffi::FORGOTTEN => {
            FORGOTTEN.signal((request, result(i32::from(e.code))));
            return Ok(false);
        }
        _ => return Err(Error::RadioUnavailable),
    };
    if let Event::Data { data, .. } | Event::Notification { data, .. } = event {
        if bytes.len() > data.bytes.len() {
            return Err(Error::InputOverflow);
        }
        data.bytes[..bytes.len()].copy_from_slice(bytes);
        data.length = bytes.len() as u16;
    }
    Ok(true)
}
/// Gives the application up to 100 ms to make room in a full event channel. One ATT response can
/// carry more rows than the channel holds, and the host task delivers them without yielding.
/// The wait happens before the event is queued so the host task's stack holds one copy of it.
#[inline(never)]
fn wait_for_room() {
    if !EVENTS.is_full() {
        return;
    }
    CHANGED.signal(());
    let deadline = unsafe { sys::esp_timer_get_time() } + 100_000;
    // A host that has already failed is never drained again, and after an overflow the
    // application may be waiting for a host command slot. Neither case can make room.
    while EVENTS.is_full()
        && !FAULT.load(Ordering::Acquire)
        && !FAILED.load(Ordering::Acquire)
        && unsafe { sys::esp_timer_get_time() } < deadline
    {
        unsafe { sys::vTaskDelay(1) };
    }
}

pub struct Native {
    sequence: u32,
}
impl Native {
    async fn bond_command(&mut self, mut c: ffi::Command) -> Result<Vec<u8>, Error> {
        self.sequence = self.sequence.checked_add(1).ok_or(Error::Capacity)?;
        c.request = self.sequence;
        BOND_RESULT.reset();
        Self::submit(&c)?;
        let deadline = embassy_time::Instant::now() + embassy_time::Duration::from_secs(10);
        loop {
            match embassy_time::with_deadline(deadline, BOND_RESULT.wait()).await {
                Ok((request, result)) if request == self.sequence => return result,
                Ok(_) => {}
                Err(_) => return Err(Error::Timeout),
            }
        }
    }

    pub fn new() -> Result<Self, Error> {
        if TAKEN.swap(true, Ordering::AcqRel) {
            return Err(Error::Busy);
        }
        Ok(Self { sequence: 0 })
    }
    fn command(kind: u32, token: u32, request: u32) -> ffi::Command {
        ffi::Command {
            kind: kind as u8,
            token,
            request,
            revision: if request != 0 && token != 0 {
                ffi::revision(token)
            } else {
                0
            },
            ..Default::default()
        }
    }
    fn submit(command: &ffi::Command) -> Result<(), Error> {
        result(ffi::submit(command))
    }
}
impl Host for Native {
    fn watch_change(&mut self, token: u32, handle: Option<u16>) {
        ffi::watch_change(token, handle);
    }
    fn acknowledge_change(&mut self, token: u32, revision: u32) {
        ffi::acknowledge_change(token, revision);
    }
    fn scan_and_connect(&self) -> bool {
        false
    }
    fn bond_capacity(&self) -> usize {
        ffi::bond_capacity() as usize
    }
    fn adopt(&mut self, token: u32) -> Result<(), Error> {
        Self::submit(&Self::command(ffi::ADOPT, token, 0))
    }
    fn promote(&mut self, token: u32) {
        ffi::promote(token);
    }
    async fn changed(&self) {
        changed().await;
    }
    fn start(&mut self) -> Result<(), Error> {
        result(ffi::start(Some(receive)))
    }
    fn next_event(&mut self) -> Option<Event> {
        let failed = FAILED.load(Ordering::Acquire);
        if failed || FAULT.load(Ordering::Acquire) {
            // The host may still confirm a change while its failed links close.
            while let Ok(event) = EVENTS.try_receive() {
                match event {
                    Event::CacheCandidate { .. } | Event::CacheChanged { .. } => {
                        return Some(event);
                    }
                    _ => {}
                }
            }
            if let Some((peer, handle)) =
                LOST_CHANGES.lock(|entries| entries.borrow_mut().iter_mut().find_map(Option::take))
            {
                return Some(Event::CacheCandidate { peer, handle });
            }
            if failed {
                return None;
            }
            FAILED.store(true, Ordering::Release);
            return Some(Event::Failed(Error::Capacity));
        }
        let event = EVENTS.try_receive().ok();
        if let Some(Event::Disconnected { token, .. }) = event.as_ref() {
            ffi::forget_change(*token);
        }
        if matches!(event, Some(Event::Failed(_))) {
            FAILED.store(true, Ordering::Release);
        }
        event
    }
    fn scan(&mut self, id: u64, enabled: bool) -> Result<(), Error> {
        let mut c = Self::command(ffi::SCAN, 0, 0);
        c.scan = id;
        c.enabled = u8::from(enabled);
        Self::submit(&c)
    }
    fn reconnect(&mut self, peers: &[ConnectionPeer]) -> Result<(), Error> {
        if peers.len() > self.bond_capacity().saturating_sub(1) {
            return Err(Error::Capacity);
        }
        let mut c = Self::command(ffi::RECONNECT, 0, 0);
        let data = c.data.get_mut(..peers.len() * 8).ok_or(Error::Capacity)?;
        for (entry, target) in data.chunks_exact_mut(8).zip(peers) {
            let peer = target.peer;
            if peer.transport != Transport::Ble {
                return Err(Error::UnsupportedTransport);
            }
            entry[..6].copy_from_slice(&peer.address);
            entry[6] = u8::from(peer.random);
            entry[7] = u8::from(target.fast);
        }
        c.length = data.len() as u16;
        Self::submit(&c).map_err(|e| if e == Error::Capacity { Error::Busy } else { e })
    }
    fn incoming(&mut self, attempt: u32, token: Option<u32>) -> Result<(), Error> {
        let mut c = Self::command(ffi::ACCEPT, token.unwrap_or(0), 0);
        c.number = attempt;
        Self::submit(&c)
    }
    fn connect(&mut self, token: u32, target: ConnectionPeer, pairing: bool) -> Result<(), Error> {
        let mut c = Self::command(ffi::CONNECT, token, 0);
        c.peer = native(target.peer);
        c.fast = u8::from(target.fast);
        c.pairing = u8::from(pairing);
        Self::submit(&c)
    }
    fn disconnect(&mut self, token: u32) -> Result<(), Error> {
        Self::submit(&Self::command(ffi::DISCONNECT, token, 0))
    }
    fn pair_reply(
        &mut self,
        token: u32,
        method: PromptMethod,
        accept: bool,
        value: Option<&str>,
    ) -> Result<(), Error> {
        let mut c = Self::command(ffi::REPLY, token, 0);
        c.method = match method {
            PromptMethod::ConfirmPasskey => ffi::CONFIRM,
            PromptMethod::EnterPasskey => ffi::ENTER,
            PromptMethod::DisplayPasskey => ffi::DISPLAY,
            _ => return Err(Error::InvalidArgs),
        } as u8;
        c.accept = u8::from(accept);
        if let Some(value) = value {
            if value.len() != 6 || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Error::InvalidArgs);
            }
            c.number = value.parse().map_err(|_| Error::InvalidArgs)?;
        }
        Self::submit(&c)
    }
    fn services(&mut self, token: u32, request: u32) -> Result<(), Error> {
        Self::submit(&Self::command(ffi::SERVICES, token, request))
    }
    fn includes(&mut self, token: u32, request: u32, start: u16, end: u16) -> Result<(), Error> {
        let mut c = Self::command(ffi::INCLUDES, token, request);
        c.start = start;
        c.end = end;
        Self::submit(&c)
    }
    fn characteristics(
        &mut self,
        token: u32,
        request: u32,
        start: u16,
        end: u16,
    ) -> Result<(), Error> {
        let mut c = Self::command(ffi::CHARACTERISTICS, token, request);
        c.start = start;
        c.end = end;
        Self::submit(&c)
    }
    fn descriptors(&mut self, token: u32, request: u32, start: u16, end: u16) -> Result<(), Error> {
        let mut c = Self::command(ffi::DESCRIPTORS, token, request);
        c.start = start;
        c.end = end;
        Self::submit(&c)
    }
    fn read(
        &mut self,
        token: u32,
        request: u32,
        handle: u16,
        descriptor: bool,
    ) -> Result<(), Error> {
        let mut c = Self::command(ffi::READ, token, request);
        c.handle = handle;
        c.descriptor = u8::from(descriptor);
        Self::submit(&c)
    }
    fn read_by_uuid(&mut self, token: u32, request: u32, uuid: u16) -> Result<(), Error> {
        let mut c = Self::command(ffi::READ_UUID, token, request);
        c.number = uuid.into();
        Self::submit(&c)
    }
    fn write(
        &mut self,
        token: u32,
        request: u32,
        handle: u16,
        bytes: &[u8],
        response: bool,
    ) -> Result<(), Error> {
        let mut c = Self::command(ffi::WRITE, token, request);
        c.handle = handle;
        c.response = u8::from(response);
        if bytes.len() > c.data.len() {
            return Err(Error::InputOverflow);
        }
        c.length = bytes.len() as u16;
        c.data[..bytes.len()].copy_from_slice(bytes);
        Self::submit(&c)
    }
    fn subscribe(
        &mut self,
        token: u32,
        request: u32,
        value: u16,
        cccd: u16,
        indications: bool,
    ) -> Result<(), Error> {
        let mut c = Self::command(ffi::SUBSCRIBE, token, request);
        c.handle = value;
        c.start = cccd;
        c.enabled = u8::from(indications);
        Self::submit(&c)
    }
    async fn import_bond(&mut self, bond: &cordial_core::bonds::Bond) -> Result<(), Error> {
        let bytes = bond.encode().map_err(|_| Error::StorageFailed)?;
        let mut c = Self::command(ffi::IMPORT, 0, 0);
        c.length = bytes.len() as u16;
        c.data[..bytes.len()].copy_from_slice(&bytes);
        self.bond_command(c).await.map(|_| ())
    }
    async fn export_bond(&mut self, peer: Peer) -> Result<cordial_core::bonds::Bond, Error> {
        let mut c = Self::command(ffi::EXPORT, 0, 0);
        c.peer = native(peer);
        let bytes = self.bond_command(c).await?;
        cordial_core::bonds::Bond::decode(&bytes).map_err(|_| Error::StorageFailed)
    }
    fn bonds(&mut self) -> Result<Vec<Peer>, Error> {
        let (peers, length) = BONDS
            .lock(|b| b.borrow().as_ref().copied())
            .ok_or(Error::StorageFailed)?;
        let mut out = Vec::new();
        out.try_reserve_exact(length).map_err(|_| Error::Capacity)?;
        out.extend(peers[..length].iter().copied().map(peer));
        Ok(out)
    }
    async fn forget(&mut self, peer: Peer) -> Result<(), Error> {
        self.sequence = self.sequence.checked_add(1).ok_or(Error::Capacity)?;
        let mut c = Self::command(ffi::FORGET, 0, self.sequence);
        c.peer = native(peer);
        FORGOTTEN.reset();
        Self::submit(&c)?;
        let deadline = embassy_time::Instant::now() + embassy_time::Duration::from_secs(10);
        loop {
            match embassy_time::with_deadline(deadline, FORGOTTEN.wait()).await {
                Ok((request, result)) if request == self.sequence => return result,
                Ok(_) => {}
                Err(_) => return Err(Error::Timeout),
            }
        }
    }
}

fn reported_bool(value: u8) -> Option<bool> {
    match value {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

#[cfg(all(test, not(target_os = "espidf")))]
#[path = "../../../adapters/esp-platform/tests/support/native_cases.rs"]
mod tests;
