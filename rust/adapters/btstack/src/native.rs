//! Shared BTstack radio owner and BLE host for the HID-over-GATT profile.
use crate::{runtime::Runtime, storage::Storage, sys, transport::Io};
use alloc::{boxed::Box, collections::VecDeque, vec::Vec};
use cordial_ble_hid::native::{ChangeFence, Data, Event, Host as NativeHost};
use cordial_core::{
    bluetooth::{ConnectionPeer, ConnectionSecurity},
    devices::{BLE_CONNECTIONS, BLE_DEVICES, Peer},
    model::{errors::ErrorCode as Error, identifiers::Transport, link::PromptMethod},
    storage::RecordStore,
};
use core::{
    cell::{Cell, RefCell},
    ptr,
    sync::atomic::{AtomicPtr, Ordering},
};
use embassy_sync::{blocking_mutex::raw::NoopRawMutex, signal::Signal};
#[cfg(feature = "classic")]
mod classic;
#[path = "combined.rs"]
pub mod combined;
mod filter;
mod gap;
#[cfg(test)]
pub(crate) use gap::tests::fixture;
mod gatt;
mod queue;
use filter::{FilterRepair, FilterUpdate};
use gatt::{Operation, Request};

const EVENTS: usize = 40;
const CLASSIC_LINKS: usize = if cfg!(feature = "classic") {
    cordial_core::devices::CLASSIC_CONNECTIONS + 1
} else {
    0
};
const CONTROL_PACKETS: usize = 4 + 2 * (BLE_CONNECTIONS + CLASSIC_LINKS);
const DATA_PACKETS: usize = BLE_CONNECTIONS * 64 + CLASSIC_LINKS * 8;
const CONTROL_BYTES: usize = 257;
const PACKET_BASELINE: usize = CONTROL_PACKETS + ROW_BATCH;
const INVALID: u16 = 0xffff;
const HCI_TIMEOUT_MS: u64 = 10_000;
const _: () = assert!(BLE_CONNECTIONS <= u8::MAX as usize);
static OWNER: AtomicPtr<Core> = AtomicPtr::new(ptr::null_mut());

pub(crate) fn command_queued(kind: u8, bytes: &[u8]) {
    if u32::from(kind) != sys::HCI_COMMAND_DATA_PACKET || bytes.len() < 3 {
        return;
    }
    // The transport runs on the owner task, possibly while Radio is borrowed.
    let core = unsafe { &*OWNER.load(Ordering::Acquire) };
    let opcode = word(bytes, 0) as sys::hci_opcode_t;
    #[cfg(feature = "classic")]
    if opcode == sys::HCI_OPCODE_HCI_PIN_CODE_REQUEST_REPLY {
        // The transport callback sees the command after BTstack copies the PIN.
        core.pin_copied.set(true);
    }
    if let Some(update) = FilterUpdate::from_command(opcode, bytes) {
        core.filter_command.set(Some(update));
    }
    let filter_policy = match opcode {
        sys::HCI_OPCODE_HCI_LE_CREATE_CONNECTION => bytes.get(7),
        sys::HCI_OPCODE_HCI_LE_EXTENDED_CREATE_CONNECTION => bytes.get(3),
        _ => None,
    };
    if filter_policy == Some(&1) {
        core.auto_ack.set(Some(AutoAck::Queued(opcode)));
    }
}

/// State is pinned for the lifetime of BTstack's callbacks and used on one task.
pub struct State<S: 'static> {
    runtime: Runtime<S>,
    core: Core,
}
pub struct Host<S: 'static> {
    state: &'static State<S>,
}
type LostChange = (Binding, Option<u16>);
struct Core {
    inner: RefCell<Radio>,
    packets: RefCell<VecDeque<Packet>>,
    controls: RefCell<Vec<Vec<u8>>>,
    #[cfg(feature = "classic")]
    classic_overflow: [Cell<u16>; cordial_core::devices::CLASSIC_CONNECTIONS + 1],
    #[cfg(feature = "classic")]
    pin_copied: Cell<bool>,
    filter_command: Cell<Option<FilterUpdate>>,
    filter_reply: Cell<Option<(FilterUpdate, u8)>>,
    auto_ack: Cell<Option<AutoAck>>,
    bindings: [Cell<Binding>; BLE_CONNECTIONS],
    fences: [Cell<ChangeFence>; BLE_CONNECTIONS],
    request_revisions: [Cell<u32>; BLE_CONNECTIONS],
    lost_changes: [Cell<Option<LostChange>>; BLE_CONNECTIONS],
    waits: [Cell<SecurityWait>; BLE_CONNECTIONS],
    overflow: [Cell<bool>; BLE_CONNECTIONS],
    att_fragments: [Cell<bool>; BLE_CONNECTIONS],
    receiving_att: Cell<bool>,
    hardware_error: Cell<bool>,
    pending_pair: Cell<bool>,
    pair_handle: Cell<u16>,
    changed: Signal<NoopRawMutex, ()>,
    now: fn() -> u64,
}
#[derive(Clone, Copy)]
enum AutoAck {
    Queued(sys::hci_opcode_t),
    Waiting(sys::hci_opcode_t, u64),
}
#[derive(Clone, Copy)]
struct Binding {
    handle: u16,
    token: Option<u32>,
    request: Option<u32>,
    attempt: Option<u32>,
}
impl Binding {
    const EMPTY: Self = Self {
        handle: INVALID,
        token: None,
        request: None,
        attempt: None,
    };
}
#[derive(Clone, Copy)]
struct SecurityWait {
    handle: u16,
    until: u64,
    reencrypt: bool,
}
impl SecurityWait {
    const EMPTY: Self = Self {
        handle: INVALID,
        until: 0,
        reencrypt: false,
    };
}
#[cfg(target_pointer_width = "32")]
const _: () = assert!(core::mem::size_of::<Packet>() <= 52);
struct Packet {
    kind: Kind,
    bytes: Vec<u8>,
    control: bool,
    binding: Binding,
    slot: Option<u8>,
    secure: bool,
    att_response: bool,
    change_revision: u32,
}
#[derive(Clone, Copy)]
enum Kind {
    Hci,
    Scan,
    #[cfg(feature = "classic")]
    Refresh,
    Sm,
    Gatt,
}
struct Radio {
    #[cfg(feature = "classic")]
    classic: classic::Classic,
    #[cfg(feature = "classic")]
    serialize_initiation: bool,
    #[cfg(feature = "classic")]
    le_resync: bool,
    #[cfg(feature = "classic")]
    le_requeue: bool,
    #[cfg(feature = "classic")]
    resync_sent: bool,
    events: queue::Events,
    links: [Option<Link>; BLE_CONNECTIONS],
    ready: bool,
    startup_until: Option<u64>,
    states: Option<bool>,
    scan_and_connect: bool,
    scan: u64,
    scanning: bool,
    direct: Option<usize>,
    auto: Initiation,
    reconnect: Vec<Peer>,
    filter_repairs: Vec<FilterRepair>,
    dirty: bool,
    consumed: bool,
    retry_at: u64,
    retry_delay: u32,
    next_attempt: u32,
    restarting: bool,
    stopping: bool,
    restart_notice: bool,
    restart_at: u64,
    restart_delay: u32,
    failed: bool,
    stop_deadline: u64,
    reports: Vec<Advertisement>,
    rpa_read: Option<Advertisement>,
}
#[derive(Clone, Copy, Default)]
enum Initiation {
    #[default]
    Idle,
    Queued,
    Active,
    Cancelling(u64),
}
struct Link {
    token: Option<u32>,
    // Keep the offer identity after admission so queued packets cannot follow a reused handle.
    attempt: Option<u32>,
    offered: bool,
    peer: Peer,
    handle: u16,
    pairing: bool,
    adopted: bool,
    security_requested: bool,
    secured: bool,
    reported: bool,
    mtu_started: bool,
    prompt: Option<PromptMethod>,
    started: bool,
    acknowledged: bool,
    closing: Option<u64>,
    ended: bool,
    published: bool,
    abandoned: bool,
    error: Option<Error>,
    supervision: u32,
    offer_deadline: u64,
    request: Option<Request>,
    early: VecDeque<u8>,
}
struct Advertisement {
    peer: Peer,
    scan: u64,
    connectable: bool,
    rssi: i16,
    appearance: u16,
    name: Box<str>,
}
impl Link {
    fn new(token: Option<u32>, peer: Peer, pairing: bool) -> Self {
        Self {
            token,
            peer,
            pairing,
            attempt: None,
            offered: false,
            handle: INVALID,
            adopted: !pairing,
            security_requested: false,
            secured: false,
            reported: false,
            mtu_started: false,
            prompt: None,
            started: false,
            acknowledged: false,
            closing: None,
            ended: false,
            published: false,
            abandoned: false,
            error: None,
            supervision: 0,
            offer_deadline: 0,
            request: None,
            early: VecDeque::new(),
        }
    }
}
impl Radio {
    fn new() -> Self {
        Self {
            events: queue::Events::new(),
            #[cfg(feature = "classic")]
            classic: classic::Classic::new(),
            #[cfg(feature = "classic")]
            serialize_initiation: false,
            #[cfg(feature = "classic")]
            le_resync: false,
            #[cfg(feature = "classic")]
            le_requeue: false,
            #[cfg(feature = "classic")]
            resync_sent: false,
            links: core::array::from_fn(|_| None),
            ready: false,
            startup_until: None,
            states: None,
            scan_and_connect: false,
            scan: 0,
            scanning: false,
            direct: None,
            auto: Initiation::Idle,
            reconnect: Vec::new(),
            filter_repairs: Vec::new(),
            dirty: false,
            consumed: false,
            retry_at: 0,
            retry_delay: 0,
            next_attempt: 0,
            restarting: false,
            stopping: false,
            restart_notice: false,
            restart_at: 0,
            restart_delay: 0,
            failed: false,
            stop_deadline: 0,
            reports: Vec::with_capacity(BLE_DEVICES + 1),
            rpa_read: None,
        }
    }
    fn slot(&self, token: u32) -> Result<usize, Error> {
        self.links
            .iter()
            .position(|l| {
                l.as_ref()
                    .is_some_and(|l| l.token == Some(token) && !l.ended)
            })
            .ok_or(Error::ConnectionFailed)
    }
    fn handle_slot(&self, handle: u16) -> Option<usize> {
        if handle == INVALID {
            return None;
        }
        self.links
            .iter()
            .position(|l| l.as_ref().is_some_and(|l| l.handle == handle && !l.ended))
    }
    fn emit(&mut self, slot: Option<usize>, event: Event, core: &Core) {
        if !self.events.accepts(slot, &event) {
            if let Some(slot) = slot {
                self.fail(slot, Error::InputOverflow, core);
            }
            return;
        }
        if !self.events.push(slot, event) {
            if let Some(slot) = slot {
                self.fail(slot, Error::Capacity, core);
            }
            return;
        }
        core.changed.signal(());
    }
    fn healthy(&self) -> Result<(), Error> {
        if self.ready {
            Ok(())
        } else if self.restarting {
            Err(Error::Busy)
        } else {
            Err(Error::RadioUnavailable)
        }
    }
    fn binding(&self, slot: usize, core: &Core) {
        let binding = self.links[slot]
            .as_ref()
            .filter(|l| !l.ended)
            .map_or(Binding::EMPTY, |l| Binding {
                handle: l.handle,
                token: l.token,
                request: l.request.as_ref().map(|r| r.id),
                attempt: l.attempt,
            });
        if binding.token != core.bindings[slot].replace(binding).token {
            core.fences[slot].set(ChangeFence::default());
        }
    }
}
impl<S: RecordStore> State<S> {
    pub fn new(
        storage: &'static Storage<S>,
        io: &'static Io,
        now: fn() -> u64,
        fatal: fn() -> !,
    ) -> Self {
        Self {
            runtime: Runtime::new(storage, io, now, fatal),
            core: Core {
                inner: RefCell::new(Radio::new()),
                packets: RefCell::new(VecDeque::with_capacity(PACKET_BASELINE)),
                controls: RefCell::new(
                    (0..CONTROL_PACKETS)
                        .map(|_| Vec::with_capacity(CONTROL_BYTES))
                        .collect(),
                ),
                #[cfg(feature = "classic")]
                classic_overflow: core::array::from_fn(|_| Cell::new(0)),
                #[cfg(feature = "classic")]
                pin_copied: Cell::new(false),
                filter_command: Cell::new(None),
                filter_reply: Cell::new(None),
                auto_ack: Cell::new(None),
                bindings: core::array::from_fn(|_| Cell::new(Binding::EMPTY)),
                fences: core::array::from_fn(|_| Cell::new(ChangeFence::default())),
                request_revisions: core::array::from_fn(|_| Cell::new(0)),
                lost_changes: core::array::from_fn(|_| Cell::new(None)),
                waits: core::array::from_fn(|_| Cell::new(SecurityWait::EMPTY)),
                overflow: core::array::from_fn(|_| Cell::new(false)),
                att_fragments: core::array::from_fn(|_| Cell::new(false)),
                receiving_att: Cell::new(false),
                hardware_error: Cell::new(false),
                pending_pair: Cell::new(false),
                pair_handle: Cell::new(INVALID),
                changed: Signal::new(),
                now,
            },
        }
    }
    pub async fn changed(&self) {
        embassy_futures::select::select(self.runtime.changed(), self.core.changed.wait()).await;
    }
    /// Upper bound on the next owner poll, including security and close deadlines.
    pub fn timeout_ms(&self) -> u32 {
        self.runtime.timeout_ms().min(10)
    }
    /// Drives transport completions, native callbacks, and radio deadlines.
    pub fn poll(&self) {
        let mut error = None;
        self.runtime.poll(
            |packet| self.core.receiving(packet),
            || self.core.transferred(),
            || {
                self.core.receiving_att.set(false);
                self.core.drain();
            },
            |failure| {
                self.core.auto_ack.set(None);
                error = Some(failure);
            },
        );
        self.core.drain();
        let transport_failed = error.is_some();
        let error = if self.runtime.storage.take_error().is_some()
            || self.runtime.storage.error().is_some()
        {
            Some(Error::StorageFailed)
        } else {
            error
        };
        if let Some(error) = error {
            self.core.inner.borrow_mut().failure(error, &self.core);
            if transport_failed {
                self.core.inner.borrow_mut().restart(&self.core, true);
            }
        }
        self.core.inner.borrow_mut().tick(&self.core);
        self.core.drain();
    }
}
impl Core {
    fn transferred(&self) {
        if let Some(AutoAck::Queued(opcode)) = self.auto_ack.get() {
            self.auto_ack.set(Some(AutoAck::Waiting(
                opcode,
                (self.now)() + HCI_TIMEOUT_MS,
            )));
        }
    }
    fn receiving(&self, packet: &crate::transport::Packet) {
        self.receiving_att.set(false);
        let p = packet.data();
        if u32::from(packet.kind) == sys::HCI_EVENT_PACKET && p.len() >= 6 {
            // Correlate before BTstack consumes the response and can send the next command.
            match u32::from(p[0]) {
                sys::HCI_EVENT_COMMAND_COMPLETE => {
                    if let Some(update) = self.filter_command.get()
                        && update.opcode() == word(p, 3) as sys::hci_opcode_t
                    {
                        self.filter_command.set(None);
                        self.filter_reply.set(Some((update, p[5])));
                    }
                }
                sys::HCI_EVENT_COMMAND_STATUS
                    if matches!(
                        self.auto_ack.get(),
                        Some(AutoAck::Queued(opcode) | AutoAck::Waiting(opcode, _))
                            if opcode == word(p, 4) as sys::hci_opcode_t
                    ) =>
                {
                    self.auto_ack.set(None);
                }
                _ => {}
            }
        }
        if packet.kind != 2 || p.len() < 4 {
            return;
        }
        let header = word(p, 0);
        let Some(i) = self
            .bindings
            .iter()
            .position(|b| b.get().handle == header & 0xfff)
        else {
            return;
        };
        if header >> 12 & 3 != 1 {
            self.att_fragments[i].set(p.len() >= 8 && word(p, 6) == 4);
        }
        // Peer ATT errors can use the same status bytes as native timeout errors.
        // Keep their source through ACL reassembly and synchronous GATT callbacks.
        self.receiving_att.set(self.att_fragments[i].get());
    }
    fn drain(&self) {
        for (i, lost) in self.lost_changes.iter().enumerate() {
            if let Some((binding, candidate)) = lost.take() {
                let mut radio = self.inner.borrow_mut();
                if radio.links[i].as_ref().is_some_and(|link| {
                    link.handle == binding.handle
                        && (link.token == binding.token
                            || binding.attempt.is_some() && link.attempt == binding.attempt)
                }) {
                    radio.cold_candidate(i, candidate, self);
                }
            }
        }
        if self.hardware_error.replace(false) {
            let mut radio = self.inner.borrow_mut();
            let native = unsafe { sys::hci_get_state() };
            if radio.ready
                || radio.stopping
                || radio.restarting
                || !matches!(native, sys::HCI_STATE_OFF | sys::HCI_STATE_HALTING)
            {
                radio.restart(self, true);
            }
        }
        for i in 0..BLE_CONNECTIONS {
            if self.overflow[i].replace(false) {
                self.inner.borrow_mut().fail(i, Error::InputOverflow, self);
            }
        }
        loop {
            let packet = self.packets.borrow_mut().pop_front();
            let Some(mut packet) = packet else {
                shrink_rows(&mut self.packets.borrow_mut(), PACKET_BASELINE);
                break;
            };
            let mut radio = self.inner.borrow_mut();
            match packet.kind {
                Kind::Hci | Kind::Scan => radio.hci(&packet.bytes, self),
                #[cfg(feature = "classic")]
                Kind::Refresh => {
                    radio.classic.hold_input(word(&packet.bytes, 3), self);
                    radio.hci(&packet.bytes, self);
                }
                Kind::Sm => radio.sm(&packet.bytes, self),
                Kind::Gatt => radio.gatt(&packet, self),
            }
            if packet.control {
                packet.bytes.clear();
                self.controls.borrow_mut().push(packet.bytes);
            }
        }
        if let Some((update, status)) = self.filter_reply.take() {
            self.inner
                .borrow_mut()
                .filter_reply(update, status, (self.now)());
        }
        #[cfg(feature = "classic")]
        for overflow in &self.classic_overflow {
            let cid = overflow.replace(0);
            if cid != 0 {
                let mut radio = self.inner.borrow_mut();
                if let Some(i) = radio
                    .classic
                    .links
                    .iter()
                    .position(|l| l.as_ref().is_some_and(|l| l.cid == cid))
                {
                    radio.classic.fail(i, Error::Capacity, self);
                }
            }
        }
        for i in 0..BLE_CONNECTIONS {
            if self.overflow[i].replace(false) {
                self.inner.borrow_mut().fail(i, Error::InputOverflow, self);
            }
        }
    }
}
impl<S: RecordStore> Host<S> {
    /// # Safety
    /// Initialize only one BTstack owner per boot. Call all methods on its task.
    pub unsafe fn new(
        state: &'static State<S>,
        chipset: Option<&'static sys::btstack_chipset_t>,
    ) -> Self {
        assert!(
            OWNER.load(Ordering::Acquire).is_null(),
            "BTstack owner already exists"
        );
        OWNER.store(
            core::ptr::from_ref(&state.core).cast_mut(),
            Ordering::Release,
        );
        unsafe {
            state.runtime.initialize(chipset);
            gap::initialize();
            #[cfg(feature = "classic")]
            classic::initialize();
        }
        Self { state }
    }
    fn checked(&self) -> Result<(), Error> {
        if self.state.runtime.storage.error().is_some() {
            return Err(Error::StorageFailed);
        }
        Ok(())
    }
}
#[cfg(test)]
static ALLOCATION_FAILS: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);
const ROW_BATCH: usize = 16;
fn reserve_rows<T>(queue: &mut VecDeque<T>, reserved: usize) -> Result<(), Error> {
    if queue.capacity() - queue.len() <= reserved {
        queue
            .try_reserve_exact(reserved + ROW_BATCH)
            .map_err(|_| Error::Capacity)?;
    }
    Ok(())
}
fn shrink_rows<T>(queue: &mut VecDeque<T>, baseline: usize) {
    if queue.capacity() > baseline {
        #[cfg(test)]
        if ALLOCATION_FAILS.load(Ordering::Relaxed) {
            return;
        }
        let mut empty = VecDeque::new();
        if empty.try_reserve_exact(baseline).is_ok() {
            *queue = empty;
        }
    }
}
fn copy_bytes(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    #[cfg(test)]
    if ALLOCATION_FAILS.load(Ordering::Relaxed) {
        return Err(Error::Capacity);
    }
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len())
        .map_err(|_| Error::Capacity)?;
    copy.extend_from_slice(bytes);
    Ok(copy)
}
fn display_name(bytes: &[u8]) -> Result<Box<str>, Error> {
    let chars = || {
        bytes.utf8_chunks().flat_map(|chunk| {
            chunk
                .valid()
                .chars()
                .chain((!chunk.invalid().is_empty()).then_some('?'))
                .map(|ch| {
                    if ch == '\u{fffd}' {
                        '?'
                    } else if ch.is_ascii_control() {
                        ' '
                    } else {
                        ch
                    }
                })
        })
    };
    let mut length = 0;
    for ch in chars() {
        if length + ch.len_utf8() > 128 {
            break;
        }
        length += ch.len_utf8();
    }
    let mut name = alloc::string::String::new();
    name.try_reserve_exact(length)
        .map_err(|_| Error::Capacity)?;
    for ch in chars() {
        if name.len() == length {
            break;
        }
        name.push(ch);
    }
    Ok(name.into_boxed_str())
}
fn prompt_number(number: u32) -> Result<Box<str>, Error> {
    use core::fmt::Write;
    let mut text = alloc::string::String::new();
    let length = (number.checked_ilog10().unwrap_or(0) as usize + 1).max(6);
    text.try_reserve_exact(length)
        .map_err(|_| Error::Capacity)?;
    write!(&mut text, "{number:06}").map_err(|_| Error::Capacity)?;
    Ok(text.into_boxed_str())
}
fn word(p: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([p[offset], p[offset + 1]])
}
fn peer(address: [u8; 6], random: bool) -> Peer {
    Peer {
        address,
        random,
        transport: Transport::Ble,
    }
}
fn identity(index: i32) -> Option<Peer> {
    if index < 0 || index >= unsafe { sys::le_device_db_max_count() } {
        return None;
    }
    let mut kind = 0xff;
    let mut address = [0; 6];
    let mut irk = [0; 16];
    unsafe {
        sys::le_device_db_info(index, &mut kind, address.as_mut_ptr(), irk.as_mut_ptr());
    }
    (kind == 0 || kind == 1).then_some(peer(address, kind == 1))
}
fn index(peer: Peer) -> Option<i32> {
    (0..unsafe { sys::le_device_db_max_count() }).find(|&i| identity(i) == Some(peer))
}
fn has_key(peer: Peer) -> bool {
    let Some(index) = index(peer) else {
        return false;
    };
    let mut size = 0;
    unsafe {
        sys::le_device_db_encryption_get(
            index,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut size,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
    }
    size >= 7
}
fn status(value: u8) -> Result<(), Error> {
    match u32::from(value) {
        0 => Ok(()),
        sys::BTSTACK_MEMORY_ALLOC_FAILED | sys::ERROR_CODE_CONNECTION_LIMIT_EXCEEDED => {
            Err(Error::Capacity)
        }
        sys::ERROR_CODE_COMMAND_DISALLOWED | sys::ERROR_CODE_CONTROLLER_BUSY => Err(Error::Busy),
        _ => Err(Error::ConnectionFailed),
    }
}
impl<S: RecordStore> NativeHost for Host<S> {
    fn watch_change(&mut self, token: u32, handle: Option<u16>) {
        self.update_change(token, |fence| fence.watch(handle));
    }
    fn acknowledge_change(&mut self, token: u32, revision: u32) {
        self.update_change(token, |fence| fence.acknowledged = revision);
    }
    fn scan_and_connect(&self) -> bool {
        let r = self.state.core.inner.borrow();
        r.ready && r.scan_and_connect
    }
    fn bond_capacity(&self) -> usize {
        crate::bond_db::capacity(2)
    }
    fn start(&mut self) -> Result<(), Error> {
        self.state
            .runtime
            .storage
            .cache_identity()
            .map_err(|_| Error::StorageFailed)?;
        self.state.core.inner.borrow_mut().start(&self.state.core)
    }
    fn next_event(&mut self) -> Option<Event> {
        self.state.poll();
        let mut r = self.state.core.inner.borrow_mut();
        let event = r.events.pop_front()?;
        if let Event::Disconnected { token, .. } = &event
            && let Some(i) = r.links.iter().position(|l| {
                l.as_ref()
                    .is_some_and(|l| l.token == Some(*token) && l.ended)
            })
        {
            r.links[i] = None;
            r.binding(i, &self.state.core);
        }
        Some(event)
    }
    async fn changed(&self) {
        self.state.changed().await;
    }
    fn scan(&mut self, id: u64, enabled: bool) -> Result<(), Error> {
        let mut r = self.state.core.inner.borrow_mut();
        r.healthy()?;
        unsafe {
            if r.scanning && !enabled {
                sys::gap_stop_scan();
            }
            // A parameter write resets the controller's duplicate filter for a new scan.
            if enabled && r.scan != id {
                sys::gap_set_scan_parameters(1, 0x60, 0x30);
            }
        }
        if !enabled || id != r.scan {
            r.reports.clear();
        }
        r.scan = id;
        r.scanning = enabled;
        Ok(())
    }
    fn reconnect(&mut self, peers: &[ConnectionPeer]) -> Result<(), Error> {
        let mut r = self.state.core.inner.borrow_mut();
        r.healthy()?;
        if peers.len() > BLE_DEVICES {
            return Err(Error::Capacity);
        }
        if peers.iter().any(|p| p.peer.transport != Transport::Ble) {
            return Err(Error::UnsupportedTransport);
        }
        if !r.reconnect.iter().copied().eq(peers.iter().map(|p| p.peer)) {
            r.reconnect.clear();
            r.reconnect.extend(peers.iter().map(|p| p.peer));
            r.dirty = true;
            r.consumed = false;
        }
        Ok(())
    }
    fn incoming(&mut self, attempt: u32, token: Option<u32>) -> Result<(), Error> {
        let core = &self.state.core;
        let mut r = core.inner.borrow_mut();
        let Some(i) = r.links.iter().position(|l| {
            l.as_ref().is_some_and(|l| {
                l.attempt == Some(attempt) && l.token.is_none() && !l.ended && l.closing.is_none()
            })
        }) else {
            return if token.is_none() {
                Ok(())
            } else {
                Err(Error::ConnectionFailed)
            };
        };
        if let Some(token) = token {
            if r.links.iter().flatten().any(|l| l.token == Some(token)) {
                return Err(Error::Busy);
            }
            let l = r.links[i].as_ref().unwrap();
            if !l.offered || !has_key(l.peer) {
                return Err(Error::AuthenticationFailed);
            }
            let l = r.links[i].as_mut().unwrap();
            l.token = Some(token);
            let error = l.error;
            r.consumed = false;
            r.binding(i, core);
            if let Some(error) = error {
                r.fail(i, error, core);
            } else {
                r.security(i, core);
            }
        } else {
            r.close(i, core);
        }
        Ok(())
    }
    fn connect(&mut self, token: u32, target: ConnectionPeer, pairing: bool) -> Result<(), Error> {
        self.checked()?;
        let core = &self.state.core;
        let mut r = core.inner.borrow_mut();
        r.healthy()?;
        if target.peer.transport != Transport::Ble {
            return Err(Error::UnsupportedTransport);
        }
        #[cfg(feature = "classic")]
        if (pairing && r.classic.pairing())
            || (r.serialize_initiation && r.classic.direct.is_some())
        {
            return Err(Error::Busy);
        }
        if r.direct.is_some()
            || r.links.iter().flatten().any(|l| {
                l.token == Some(token)
                    || l.peer == target.peer
                    || (pairing && l.pairing && !l.adopted)
            })
        {
            return Err(Error::Busy);
        }
        if pairing && r.links.iter().flatten().any(|l| l.pairing && l.adopted) {
            return Err(Error::Capacity);
        }
        #[cfg(feature = "classic")]
        if pairing
            && r.classic
                .links
                .iter()
                .flatten()
                .any(|l| l.pairing && l.adopted)
        {
            return Err(Error::Capacity);
        }
        if has_key(target.peer) == pairing {
            return Err(Error::AuthenticationFailed);
        }
        if pairing
            && self.bond_capacity()
                <= (0..unsafe { sys::le_device_db_max_count() })
                    .filter(|&i| identity(i).is_some())
                    .count()
        {
            return Err(Error::Capacity);
        }
        let i = r
            .links
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        r.links[i] = Some(Link::new(Some(token), target.peer, pairing));
        r.direct = Some(i);
        r.binding(i, core);
        if pairing {
            unsafe {
                sys::gap_set_bondable_mode(1);
            }
        }
        Ok(())
    }
    fn adopt(&mut self, token: u32) -> Result<(), Error> {
        let mut r = self.state.core.inner.borrow_mut();
        let i = r.slot(token)?;
        let l = r.links[i].as_mut().unwrap();
        if !l.pairing || !l.secured || l.closing.is_some() || !has_key(l.peer) {
            return Err(Error::AuthenticationFailed);
        }
        l.adopted = true;
        unsafe {
            sys::gap_set_bondable_mode(0);
        }
        Ok(())
    }
    fn promote(&mut self, token: u32) {
        let mut r = self.state.core.inner.borrow_mut();
        if let Ok(i) = r.slot(token) {
            let l = r.links[i].as_mut().unwrap();
            if l.adopted {
                l.pairing = false;
            }
        }
    }
    fn disconnect(&mut self, token: u32) -> Result<(), Error> {
        let core = &self.state.core;
        let mut r = core.inner.borrow_mut();
        if let Ok(i) = r.slot(token) {
            r.close(i, core);
        }
        Ok(())
    }
    fn pair_reply(
        &mut self,
        token: u32,
        method: PromptMethod,
        accept: bool,
        value: Option<&str>,
    ) -> Result<(), Error> {
        let mut r = self.state.core.inner.borrow_mut();
        let i = r.slot(token)?;
        let l = r.links[i].as_mut().unwrap();
        if !l.pairing || l.adopted || l.closing.is_some() || l.prompt != Some(method) {
            return Err(Error::AuthenticationFailed);
        }
        let number = if method == PromptMethod::EnterPasskey && accept {
            let v = value
                .filter(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_digit()))
                .ok_or(Error::InvalidArgs)?;
            v.parse::<u32>().map_err(|_| Error::InvalidArgs)?
        } else {
            0
        };
        unsafe {
            if !accept {
                sys::sm_bonding_decline(l.handle);
            } else {
                match method {
                    PromptMethod::ConfirmPasskey => sys::sm_numeric_comparison_confirm(l.handle),
                    PromptMethod::EnterPasskey => sys::sm_passkey_input(l.handle, number),
                    _ => return Err(Error::InvalidArgs),
                }
            }
        }
        l.prompt = None;
        Ok(())
    }
    fn services(&mut self, token: u32, request: u32) -> Result<(), Error> {
        self.request(token, request, Operation::Services)
    }
    fn includes(&mut self, token: u32, request: u32, start: u16, end: u16) -> Result<(), Error> {
        self.range(token, request, start, end, Operation::Includes)
    }
    fn characteristics(
        &mut self,
        token: u32,
        request: u32,
        start: u16,
        end: u16,
    ) -> Result<(), Error> {
        self.range(token, request, start, end, Operation::Characteristics)
    }
    fn descriptors(&mut self, token: u32, request: u32, start: u16, end: u16) -> Result<(), Error> {
        self.range(token, request, start, end, Operation::Descriptors)
    }
    fn read(&mut self, token: u32, request: u32, handle: u16, _: bool) -> Result<(), Error> {
        self.request(token, request, Operation::Read(handle))
    }
    fn read_by_uuid(&mut self, token: u32, request: u32, uuid: u16) -> Result<(), Error> {
        self.request(token, request, Operation::ReadUuid { uuid, first: None })
    }
    fn subscribe(
        &mut self,
        token: u32,
        request: u32,
        _: u16,
        cccd: u16,
        indications: bool,
    ) -> Result<(), Error> {
        self.write(
            token,
            request,
            cccd,
            &u16::from(if indications { 2u8 } else { 1u8 }).to_le_bytes(),
            true,
        )
    }
    fn write(
        &mut self,
        token: u32,
        request: u32,
        handle: u16,
        bytes: &[u8],
        response: bool,
    ) -> Result<(), Error> {
        if bytes.len() > 512 {
            return Err(Error::HidReportTooLarge);
        }
        self.request(
            token,
            request,
            Operation::Write {
                handle,
                bytes: bytes.into(),
                response,
            },
        )
    }
    async fn import_bond(&mut self, bond: &cordial_core::bonds::Bond) -> Result<(), Error> {
        self.checked()?;
        let bytes = bond.encode().map_err(|_| Error::StorageFailed)?;
        if crate::bond_db::import(&bytes).is_none() {
            return Err(Error::Capacity);
        }
        self.checked()
    }
    async fn export_bond(&mut self, peer: Peer) -> Result<cordial_core::bonds::Bond, Error> {
        self.checked()?;
        if peer.transport != Transport::Ble {
            return Err(Error::UnsupportedTransport);
        }
        let mut bytes = [0; 145];
        let length = crate::bond_db::export(2, u32::from(peer.random), &peer.address, &mut bytes)
            .ok_or(Error::AuthenticationFailed)?;
        self.checked()?;
        cordial_core::bonds::Bond::decode(&bytes[..length]).map_err(|_| Error::StorageFailed)
    }
    fn bonds(&mut self) -> Result<Vec<Peer>, Error> {
        self.checked()?;
        Ok((0..unsafe { sys::le_device_db_max_count() })
            .filter_map(identity)
            .collect())
    }
    async fn forget(&mut self, peer: Peer) -> Result<(), Error> {
        self.checked()?;
        if peer.transport != Transport::Ble {
            return Err(Error::UnsupportedTransport);
        }
        if let Some(index) = index(peer) {
            unsafe {
                sys::le_device_db_remove(index);
            }
        }
        unsafe {
            sys::gap_load_resolving_list_from_le_device_db();
        }
        self.checked()?;
        if has_key(peer) {
            Err(Error::StorageFailed)
        } else {
            Ok(())
        }
    }
}
