//! GAP and GATT run on the NimBLE host task. Command submission and the
//! Service Changed fence are shared with the application task.
use crate::{ble::*, bonds, native};
use cordial_ble_hid::native::{ATT_DATABASE_OUT_OF_SYNC, ChangeFence, service_changed};
use cordial_esp_platform::{
    bonds::Direction,
    radio::{self, Error, Load},
};
use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex as Raw};
use esp_idf_sys::{self as idf, platform as sys};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicPtr, Ordering},
    },
};

// Host-buildable policies use the SDK error encoding.
const _: () = {
    assert!(sys::BLE_HS_EALREADY == radio::codes::BLE_HS_EALREADY);
    assert!(sys::BLE_HS_EINVAL == radio::codes::BLE_HS_EINVAL);
    assert!(sys::BLE_HS_EMSGSIZE == radio::codes::BLE_HS_EMSGSIZE);
    assert!(sys::BLE_HS_ENOENT == radio::codes::BLE_HS_ENOENT);
    assert!(sys::BLE_HS_ENOMEM == radio::codes::BLE_HS_ENOMEM);
    assert!(sys::BLE_HS_ENOTCONN == radio::codes::BLE_HS_ENOTCONN);
    assert!(sys::BLE_HS_ENOTSUP == radio::codes::BLE_HS_ENOTSUP);
    assert!(sys::BLE_HS_EBADDATA == radio::codes::BLE_HS_EBADDATA);
    assert!(sys::BLE_HS_ETIMEOUT == radio::codes::BLE_HS_ETIMEOUT);
    assert!(sys::BLE_HS_EDONE == radio::codes::BLE_HS_EDONE);
    assert!(sys::BLE_HS_EBUSY == radio::codes::BLE_HS_EBUSY);
    assert!(sys::BLE_HS_ETIMEOUT_HCI == radio::codes::BLE_HS_ETIMEOUT_HCI);
    assert!(sys::BLE_HS_ESTORE_FAIL == radio::codes::BLE_HS_ESTORE_FAIL);
    assert!(sys::BLE_HS_EPREEMPTED == radio::codes::BLE_HS_EPREEMPTED);
    assert!(sys::BLE_HS_ERR_ATT_BASE == radio::codes::BLE_HS_ERR_ATT_BASE);
    assert!(sys::BLE_HS_ERR_HCI_BASE == radio::codes::BLE_HS_ERR_HCI_BASE);
    assert!(sys::BLE_HS_ERR_SM_US_BASE == radio::codes::BLE_HS_ERR_SM_US_BASE);
    assert!(sys::BLE_HS_ERR_SM_PEER_BASE == radio::codes::BLE_HS_ERR_SM_PEER_BASE);
    assert!(sys::BLE_HS_ERR_HW_BASE == radio::codes::BLE_HS_ERR_HW_BASE);
    assert!(sys::BLE_ATT_ERR_READ_NOT_PERMITTED == radio::codes::BLE_ATT_ERR_READ_NOT_PERMITTED);
    assert!(sys::BLE_ATT_ERR_WRITE_NOT_PERMITTED == radio::codes::BLE_ATT_ERR_WRITE_NOT_PERMITTED);
    assert!(sys::BLE_ATT_ERR_REQ_NOT_SUPPORTED == radio::codes::BLE_ATT_ERR_REQ_NOT_SUPPORTED);
    assert!(sys::BLE_ATT_ERR_ATTR_NOT_FOUND == radio::codes::BLE_ATT_ERR_ATTR_NOT_FOUND);
    assert!(sys::BLE_ATT_ERR_ATTR_NOT_LONG == radio::codes::BLE_ATT_ERR_ATTR_NOT_LONG);
    assert!(
        sys::BLE_ATT_ERR_INVALID_ATTR_VALUE_LEN == radio::codes::BLE_ATT_ERR_INVALID_ATTR_VALUE_LEN
    );
    assert!(sys::ble_error_codes_BLE_ERR_UNK_CONN_ID == radio::codes::BLE_ERR_UNK_CONN_ID);
    assert!(sys::ble_error_codes_BLE_ERR_AUTH_FAIL == radio::codes::BLE_ERR_AUTH_FAIL);
    assert!(sys::ble_error_codes_BLE_ERR_PINKEY_MISSING == radio::codes::BLE_ERR_PINKEY_MISSING);
    assert!(sys::ble_error_codes_BLE_ERR_MEM_CAPACITY == radio::codes::BLE_ERR_MEM_CAPACITY);
    assert!(sys::ble_error_codes_BLE_ERR_CONN_SPVN_TMO == radio::codes::BLE_ERR_CONN_SPVN_TMO);
    assert!(sys::ble_error_codes_BLE_ERR_CONN_LIMIT == radio::codes::BLE_ERR_CONN_LIMIT);
    assert!(sys::ble_error_codes_BLE_ERR_CMD_DISALLOWED == radio::codes::BLE_ERR_CMD_DISALLOWED);
    assert!(
        sys::ble_error_codes_BLE_ERR_CONN_REJ_RESOURCES == radio::codes::BLE_ERR_CONN_REJ_RESOURCES
    );
    assert!(
        sys::ble_error_codes_BLE_ERR_REM_USER_CONN_TERM == radio::codes::BLE_ERR_REM_USER_CONN_TERM
    );
    assert!(sys::ble_error_codes_BLE_ERR_CONN_PARMS == radio::codes::BLE_ERR_CONN_PARMS);
    assert!(sys::ble_error_codes_BLE_ERR_CONN_TERM_MIC == radio::codes::BLE_ERR_CONN_TERM_MIC);
};

const NONE: u16 = sys::BLE_HS_CONN_HANDLE_NONE as u16;
const CONNECTIONS: usize = sys::MYNEWT_VAL_BLE_MAX_CONNECTIONS as usize;
const BOND_CAPACITY: usize = bonds::CAPACITY;
const CLOSE_RETRY_MS: [u32; 3] = [250, 500, 1000];
const _: () = assert!(sys::MYNEWT_VAL_BLE_GATTS != 0);
const _: () = assert!(sys::MYNEWT_VAL_BLE_STATIC_TO_DYNAMIC == 0);
const _: () = assert!(sys::MYNEWT_VAL_BLE_ENABLE_CONN_REATTEMPT == 0);
const _: () = assert!(sys::MYNEWT_VAL_BLE_EATT_CHAN_NUM == 0);
const _: () = assert!(sys::MYNEWT_VAL_BLE_GATTC_AUTO_PAIR == 0);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Settling {
    #[default]
    Idle,
    WaitPeer,
    Retry,
    Submitted,
}
enum LongWritePhase {
    Preparing,
    Executing,
    Cancelling,
}
struct LongWrite {
    request: u32,
    revision: u32,
    phase: LongWritePhase,
}
#[derive(Default)]
struct Link {
    token: u32,
    read: radio::Read,
    long_write: Option<LongWrite>,
    peer: Peer,
    started: bool,
    connection: u16,
    interval: u16,
    create_interval: u16,
    mtu: u16,
    prompt: u8,
    error: u8,
    settling: Settling,
    pairing: bool,
    fast: bool,
    adopted: bool,
    closing: bool,
    secure: bool,
    mtu_done: bool,
    reported: bool,
}
struct Incoming {
    attempt: u32,
    handle: u16,
    fast: bool,
    deadline: u32,
}
struct Close {
    handle: u16,
    refusals: usize,
    retry_at: Option<u32>,
}
enum SecurityAction {
    Start {
        token: u32,
        handle: u16,
    },
    Reply {
        token: u32,
        handle: u16,
        io: sys::ble_sm_io,
        prompt: Option<Event>,
    },
}
struct Host {
    security: [Option<SecurityAction>; CONNECTIONS],
    links: [Link; CONNECTIONS],
    closes: [Option<Close>; CONNECTIONS],
    scan_id: u64,
    running_scan: u64,
    synced: bool,
    scan_unresolved: bool,
    reconnect: [sys::ble_addr_t; BOND_CAPACITY - 1],
    reconnect_fast: [bool; BOND_CAPACITY - 1],
    reconnect_count: usize,
    auto_active: bool,
    auto_cancel: bool,
    auto_dirty: bool,
    auto_consumed: bool,
    incoming: Incoming,
    next_attempt: u32,
    auto_attempt: u32,
    auto_interval: u16,
    retry_interval: u16,
    incoming_timeout: Timer,
    retry: Timer,
    lengthening: Timer,
    radio_wake: Timer,
    create_timeout: Timer,
    lengthening_deadline: u32,
    create_deadline: u32,
    retry_deadline: u32,
    retry_delay: u32,
    radio_delay: u32,
    retry_pending: bool,
    create_waiting: bool,
}
thread_local! {
    #[allow(clippy::missing_const_for_thread_local)]
    static HOST: RefCell<Option<Box<Host>>> = const { RefCell::new(None) };
    #[allow(clippy::missing_const_for_thread_local)]
    static COMMAND_BUFFER: RefCell<Command> = RefCell::new(Command::default());
    #[allow(clippy::missing_const_for_thread_local)]
    static SECURITY_RUNNING: Cell<bool> = const { Cell::new(false) };
}
// Initialization publishes these once before the host task starts. Only their
// SDK-owned queue and event internals change after publication.
static COMMANDS: AtomicPtr<idf::QueueDefinition> = AtomicPtr::new(ptr::null_mut());
static COMMAND_EVENT: AtomicPtr<sys::ble_npl_event> = AtomicPtr::new(ptr::null_mut());
static EMIT: OnceLock<unsafe extern "C" fn(*const Event)> = OnceLock::new();
static IRK: OnceLock<[u8; 16]> = OnceLock::new();
type Fences = [(u32, ChangeFence); cordial_core::devices::ACTIVE_CONNECTIONS];
static FENCES: Mutex<Raw, RefCell<Fences>> = Mutex::new(RefCell::new(
    [(0, ChangeFence::new()); cordial_core::devices::ACTIVE_CONNECTIONS],
));

pub(crate) fn watch_change(token: u32, handle: Option<u16>) {
    FENCES.lock(|fences| {
        let mut fences = fences.borrow_mut();
        let i = fences
            .iter()
            .position(|f| f.0 == token)
            .or_else(|| fences.iter().position(|f| f.0 == 0))
            .expect("one fence per admitted link");
        fences[i].0 = token;
        fences[i].1.watch(handle);
    });
}
fn fence<T>(token: u32, f: impl FnOnce(&mut ChangeFence) -> T) -> T {
    FENCES.lock(|fences| {
        let mut fences = fences.borrow_mut();
        let mut absent = ChangeFence::default();
        f(fences
            .iter_mut()
            .find(|f| f.0 == token && token != 0)
            .map_or(&mut absent, |f| &mut f.1))
    })
}
pub(crate) fn forget_change(token: u32) {
    FENCES.lock(|fences| {
        if let Some(f) = fences.borrow_mut().iter_mut().find(|f| f.0 == token) {
            *f = (0, ChangeFence::default());
        }
    });
}
pub(crate) fn acknowledge_change(token: u32, revision: u32) {
    fence(token, |f| f.acknowledged = revision);
}
pub(crate) fn revision(token: u32) -> u32 {
    fence(token, |f| f.acknowledged)
}

fn with_host<R>(f: impl FnOnce(&mut Host) -> R) -> R {
    let result = HOST.with_borrow_mut(|h| f(h.as_mut().expect("NimBLE host task")));
    security_actions();
    result
}
// Security APIs can synchronously deliver GAP pairing events. Release the
// host borrow before calling them; drain nested requests without growing the
// host task's stack with another SDK security operation.
#[inline(never)]
fn security_actions() {
    if SECURITY_RUNNING.replace(true) {
        return;
    }
    loop {
        let action = HOST.with_borrow_mut(|h| h.as_mut().unwrap().pop_security());
        let Some(action) = action else {
            break;
        };
        let (token, handle) = match &action {
            SecurityAction::Start { token, handle }
            | SecurityAction::Reply { token, handle, .. } => (*token, *handle),
        };
        if !HOST.with_borrow(|h| {
            h.as_ref()
                .unwrap()
                .links
                .iter()
                .any(|l| l.token == token && l.connection == handle && !l.closing)
        }) {
            continue;
        }
        let (status, error, prompt) = match action {
            SecurityAction::Start { .. } => {
                let status = unsafe { sys::ble_gap_security_initiate(handle) };
                (
                    if status == sys::BLE_HS_EALREADY as i32 {
                        0
                    } else {
                        status
                    },
                    radio::security_error(status),
                    None,
                )
            }
            SecurityAction::Reply { mut io, prompt, .. } => (
                unsafe { sys::ble_sm_inject_io(handle, &mut io) },
                Error::Auth,
                prompt,
            ),
        };
        if status != 0 {
            HOST.with_borrow_mut(|h| {
                let h = h.as_mut().unwrap();
                if let Some(i) = h.by_token(token) {
                    h.fail(i, error);
                }
            });
        } else if let Some(prompt) = prompt {
            emit(prompt);
        }
    }
    SECURITY_RUNNING.set(false);
}
fn emit(event: Event) {
    unsafe { EMIT.get().unwrap()(&event) };
}
fn event(kind: u32) -> Event {
    Event {
        kind: kind as u8,
        ..Event::default()
    }
}
fn peer(address: sys::ble_addr_t) -> Peer {
    let mut bytes = address.val;
    bytes.reverse();
    Peer {
        address: bytes,
        random: address.type_ & 1,
    }
}
fn address(peer: Peer) -> sys::ble_addr_t {
    let mut val = peer.address;
    val.reverse();
    sys::ble_addr_t {
        type_: u8::from(peer.random != 0),
        val,
    }
}
fn now() -> u32 {
    unsafe { idf::xTaskGetTickCount() }
}
fn ticks(ms: u32) -> u32 {
    let mut ticks = 0;
    unsafe { sys::npl_freertos_time_ms_to_ticks(ms, &mut ticks) };
    ticks
}
pub(crate) fn schedule() {
    unsafe {
        sys::npl_freertos_eventq_put(
            sys::nimble_port_get_dflt_eventq(),
            COMMAND_EVENT.load(Ordering::Acquire),
        )
    };
}
struct Timer(Box<sys::ble_npl_callout>);
impl Timer {
    fn new(callback: unsafe extern "C" fn(*mut sys::ble_npl_event)) -> Result<Self, i32> {
        let mut timer = Box::<sys::ble_npl_callout>::default();
        let status = unsafe {
            sys::npl_freertos_callout_init(
                &mut *timer,
                sys::nimble_port_get_dflt_eventq(),
                Some(callback),
                ptr::null_mut(),
            )
        };
        if status == 0 {
            Ok(Self(timer))
        } else {
            Err(status)
        }
    }
    fn reset(&mut self, ticks: u32) -> i32 {
        unsafe { sys::npl_freertos_callout_reset(&mut *self.0, ticks) as i32 }
    }
    fn stop(&mut self) {
        unsafe { sys::npl_freertos_callout_stop(&mut *self.0) };
    }
    fn active(&mut self) -> bool {
        unsafe { sys::npl_freertos_callout_is_active(&mut *self.0) }
    }
}
fn complete(request: u32, status: i32, uuid: bool) {
    if database_out_of_sync(status) {
        emit(Event {
            request,
            ..event(DATABASE_OUT_OF_SYNC)
        });
        return;
    }
    let (code, att) = radio::completion(status, uuid);
    emit(Event {
        request,
        code: code as u8,
        att_error: u8::from(att),
        ..event(COMPLETE)
    });
}
fn database_out_of_sync(status: i32) -> bool {
    status as u32 == sys::BLE_HS_ERR_ATT_BASE + ATT_DATABASE_OUT_OF_SYNC
}
fn bond_complete(c: &Command, status: i32) {
    emit(Event {
        request: c.request,
        code: radio::bond_error(status) as u8,
        ..event(if c.kind as u32 == FORGET {
            FORGOTTEN
        } else {
            BOND_RESULT
        })
    });
}
fn inventory(absent: Option<sys::ble_addr_t>) -> bool {
    let mut peers = [Peer::default(); BOND_CAPACITY];
    let count = bonds::with(|b| {
        let mut count = 0;
        for p in b.peers() {
            if absent.is_some_and(|a| bonds::address(a) == p) {
                return None;
            }
            peers[count] = peer(bonds::native(p));
            count += 1;
        }
        Some(count)
    });
    let Some(count) = count else {
        return false;
    };
    emit(Event {
        data: peers.as_ptr().cast(),
        length: (count * size_of::<Peer>()) as u16,
        ..event(BONDS)
    });
    true
}
fn connection(handle: u16) -> Result<sys::ble_gap_conn_desc, i32> {
    let mut desc = sys::ble_gap_conn_desc::default();
    let status = unsafe { sys::ble_gap_conn_find(handle, &mut desc) };
    if status == 0 { Ok(desc) } else { Err(status) }
}
fn live(peer: &sys::ble_addr_t) -> bool {
    let mut desc = sys::ble_gap_conn_desc::default();
    unsafe { sys::ble_gap_conn_find_by_addr(peer, &mut desc) == 0 }
}
fn cancel_accepted(status: i32) -> bool {
    [
        0,
        sys::BLE_HS_EALREADY as i32,
        (sys::BLE_HS_ERR_HCI_BASE + sys::ble_error_codes_BLE_ERR_CMD_DISALLOWED) as i32,
    ]
    .contains(&status)
}
fn conn_active() -> bool {
    unsafe { sys::ble_gap_conn_active() != 0 }
}
fn scan_active() -> bool {
    unsafe { sys::ble_gap_disc_active() != 0 }
}
fn connection_params(interval: u16) -> sys::ble_gap_conn_params {
    sys::ble_gap_conn_params {
        scan_itvl: 0x10,
        scan_window: 0x10,
        itvl_min: interval,
        itvl_max: interval,
        latency: sys::BLE_GAP_INITIAL_CONN_LATENCY as u16,
        supervision_timeout: sys::BLE_GAP_INITIAL_SUPERVISION_TIMEOUT as u16,
        min_ce_len: sys::BLE_GAP_INITIAL_CONN_MIN_CE_LEN as u16,
        max_ce_len: sys::BLE_GAP_INITIAL_CONN_MAX_CE_LEN as u16,
    }
}
struct Handles {
    values: [u16; CONNECTIONS],
    count: usize,
}
unsafe extern "C" fn collect(handle: u16, arg: *mut c_void) -> i32 {
    let handles = unsafe { &mut *arg.cast::<Handles>() };
    if let Some(slot) = handles.values.get_mut(handles.count) {
        *slot = handle;
        handles.count += 1;
    }
    i32::from(handles.count == CONNECTIONS)
}
fn handles() -> Handles {
    let mut handles = Handles {
        values: [0; CONNECTIONS],
        count: 0,
    };
    // The pinned SDK requires the host lock for its handle iterator. Central
    // ACLs occupy radio time before CONNECT, during feature/version exchange.
    unsafe {
        sys::ble_hs_lock();
        sys::ble_gap_conn_foreach_handle(Some(collect), (&mut handles as *mut Handles).cast());
        sys::ble_hs_unlock();
    }
    handles
}
impl Host {
    fn new() -> Result<Self, i32> {
        Ok(Host {
            security: std::array::from_fn(|_| None),
            links: std::array::from_fn(|_| Link::default()),
            closes: std::array::from_fn(|_| None),
            scan_id: 0,
            running_scan: 0,
            synced: false,
            scan_unresolved: false,
            reconnect: [sys::ble_addr_t::default(); BOND_CAPACITY - 1],
            reconnect_fast: [false; BOND_CAPACITY - 1],
            reconnect_count: 0,
            auto_active: false,
            auto_cancel: false,
            auto_dirty: false,
            auto_consumed: false,
            incoming: Incoming {
                attempt: 0,
                handle: NONE,
                fast: false,
                deadline: 0,
            },
            next_attempt: 0,
            auto_attempt: 0,
            auto_interval: 0,
            retry_interval: 0,
            incoming_timeout: Timer::new(incoming_expired)?,
            retry: Timer::new(retry_expired)?,
            lengthening: Timer::new(lengthening_expired)?,
            radio_wake: Timer::new(wake)?,
            create_timeout: Timer::new(create_expired)?,
            lengthening_deadline: 0,
            create_deadline: 0,
            retry_deadline: 0,
            retry_delay: 0,
            radio_delay: 0,
            retry_pending: false,
            create_waiting: false,
        })
    }
}
impl Host {
    #[inline(never)]
    fn pop_security(&mut self) -> Option<SecurityAction> {
        let action = self.security[0].take();
        for i in 0..self.security.len() - 1 {
            self.security[i] = self.security[i + 1].take();
        }
        action
    }
    fn queue_security(&mut self, action: SecurityAction) {
        if let Some(slot) = self.security.iter_mut().find(|s| s.is_none()) {
            *slot = Some(action);
        } else {
            let token = match action {
                SecurityAction::Start { token, .. } | SecurityAction::Reply { token, .. } => token,
            };
            if let Some(i) = self.by_token(token) {
                self.fail(i, Error::Capacity);
            }
        }
    }
    fn by_token(&self, token: u32) -> Option<usize> {
        self.links
            .iter()
            .position(|l| token != 0 && l.token == token)
    }
    fn by_handle(&self, handle: u16) -> Option<usize> {
        self.links
            .iter()
            .position(|l| l.token != 0 && l.connection == handle)
    }
    fn started(&self) -> Option<usize> {
        self.links
            .iter()
            .position(|l| l.started && l.connection == NONE)
    }
    fn fail(&mut self, index: usize, code: Error) {
        let l = &mut self.links[index];
        if l.closing {
            return;
        }
        if l.connection != NONE || l.started {
            // Keep the owner until GAP retires its initiation or connection.
            l.error = code as u8;
            l.closing = true;
            if l.connection != NONE {
                let handle = l.connection;
                self.close(handle);
            } else {
                unsafe { sys::ble_gap_conn_cancel() };
            }
        } else {
            emit(Event {
                token: l.token,
                code: code as u8,
                ..event(DISCONNECTED)
            });
            *l = Link::default();
        }
    }
    fn stop_scan(&mut self) -> i32 {
        if scan_active() {
            let status = unsafe { sys::ble_gap_disc_cancel() };
            if status != 0 {
                return status;
            }
        }
        if self.scan_unresolved {
            let status = unsafe { sys::ble_hs_pvcy_set_resolve_enabled(1) };
            if status != 0 {
                return status;
            }
            self.scan_unresolved = false;
        }
        self.running_scan = 0;
        0
    }
    fn start_scan(&mut self) -> i32 {
        if scan_active() {
            return 0;
        }
        let status = unsafe { sys::ble_hs_pvcy_set_resolve_enabled(0) };
        if status != 0 {
            return status;
        }
        self.scan_unresolved = true;
        let mut params = sys::ble_gap_disc_params {
            itvl: 0x60,
            window: 0x30,
            ..Default::default()
        };
        params.set_filter_duplicates(1);
        let status = unsafe {
            sys::ble_gap_disc(
                sys::BLE_OWN_ADDR_PUBLIC as u8,
                i32::MAX,
                &params,
                Some(gap),
                ptr::null_mut(),
            )
        };
        if status == 0 {
            self.running_scan = self.scan_id;
        } else {
            self.stop_scan();
        }
        status
    }
    fn cancel_auto(&mut self) -> i32 {
        if self.auto_cancel {
            return 0;
        }
        let status = unsafe { sys::ble_gap_conn_cancel() };
        // HCI can finish initiation before NimBLE delivers CONNECT.
        if !cancel_accepted(status) {
            return status;
        }
        self.auto_cancel = true;
        0
    }
    fn clear_retry(&mut self) {
        if self.retry_pending {
            self.retry.stop();
        }
        self.retry_pending = false;
        self.retry_delay = 0;
        self.retry_interval = 0;
    }
    #[inline(never)]
    fn delay_auto(&mut self) {
        if self.reconnect_count == 0 || self.retry_pending {
            return;
        }
        self.retry_delay = radio::backoff(self.retry_delay);
        let delay = ticks(self.retry_delay);
        self.retry_deadline = now().wrapping_add(delay);
        // Disconnect and interval-change callbacks can also wake a failed timer.
        self.retry.reset(delay);
        self.retry_pending = true;
    }
    fn defer_auto(&mut self, status: i32) -> bool {
        if !radio::resource_refusal(status) {
            return false;
        }
        if self.reconnect_count != 0 && !self.retry_pending {
            self.retry_interval = radio::longer(self.auto_interval);
        }
        self.delay_auto();
        true
    }
    fn wake_retry(&mut self) {
        if self.retry_pending {
            self.retry.stop();
            self.retry_pending = false;
            schedule();
        }
    }
    fn budget_changed(&mut self) {
        self.retry_interval = 0;
        self.wake_retry();
    }
    fn update_wake(&mut self, refused: bool) {
        if !self.synced {
            self.radio_delay = 0;
            self.radio_wake.stop();
            return;
        }
        self.radio_delay = if refused {
            radio::backoff(self.radio_delay)
        } else {
            0
        };
        let current = now();
        let close_delay = self
            .closes
            .iter()
            .flatten()
            .filter_map(|c| c.retry_at)
            .map(|at| {
                if radio::due(current, at) {
                    1
                } else {
                    at.wrapping_sub(current)
                }
            })
            .min();
        let delay = close_delay
            .into_iter()
            .chain(refused.then(|| ticks(self.radio_delay)))
            .min();
        if let Some(delay) = delay {
            if self.radio_wake.reset(delay) != 0 && close_delay.is_some() {
                self.reset_radio();
            }
        } else if self.radio_wake.active() {
            self.radio_wake.stop();
        }
    }
    fn close_index(&self, handle: u16) -> Option<usize> {
        self.closes
            .iter()
            .position(|c| c.as_ref().is_some_and(|c| c.handle == handle))
    }
    fn close(&mut self, handle: u16) {
        if !self.synced || self.close_index(handle).is_some() {
            return;
        }
        let Some(i) = self.closes.iter().position(Option::is_none) else {
            if connection(handle).is_ok() {
                self.reset_radio();
            }
            return;
        };
        self.closes[i] = Some(Close {
            handle,
            refusals: 0,
            retry_at: None,
        });
        self.try_close(i);
        if self.closes[i]
            .as_ref()
            .is_some_and(|c| c.retry_at.is_some())
        {
            schedule();
        }
    }
    fn close_unowned(&mut self, handle: u16) {
        if self.by_handle(handle).is_none() && self.incoming.handle != handle {
            self.close(handle);
        }
    }
    fn try_close(&mut self, i: usize) {
        let close = self.closes[i].as_mut().unwrap();
        let handle = close.handle;
        let status = unsafe {
            sys::ble_gap_terminate(
                handle,
                sys::ble_error_codes_BLE_ERR_REM_USER_CONN_TERM as u8,
            )
        };
        close.retry_at = None;
        match status as u32 {
            0 | sys::BLE_HS_EALREADY => {}
            sys::BLE_HS_ENOTCONN => {
                self.disconnected(handle, status);
                schedule();
            }
            _ => {
                if let Some(&delay) = CLOSE_RETRY_MS.get(close.refusals) {
                    close.refusals += 1;
                    close.retry_at = Some(now().wrapping_add(ticks(delay)));
                } else {
                    self.reset_radio();
                }
            }
        }
    }
    fn reset_radio(&mut self) {
        // Let NimBLE retire the live ACLs and resynchronize the controller.
        if self.synced {
            native::invalidate_sync();
            self.synced = false;
            unsafe { sys::ble_hs_sched_reset(sys::BLE_HS_ECONTROLLER as i32) };
        }
    }
    fn reject_incoming(&mut self) {
        if self.incoming.handle == NONE {
            return;
        }
        self.incoming.attempt = 0;
        self.incoming_timeout.stop();
        self.close(self.incoming.handle);
    }
    fn reconcile(&mut self) -> bool {
        if !self.synced {
            return false;
        }
        let current = now();
        for i in 0..CONNECTIONS {
            if self.closes[i]
                .as_ref()
                .and_then(|c| c.retry_at)
                .is_some_and(|at| radio::due(current, at))
            {
                self.try_close(i);
                if !self.synced {
                    return false;
                }
            }
        }
        let direct = self.started();
        let owner = self.auto_active || direct.is_some();
        let busy = conn_active();
        let mut refused = false;
        let mut waiting = false;
        if busy && !owner {
            refused = !cancel_accepted(unsafe { sys::ble_gap_conn_cancel() });
        }
        let live = handles();
        for &handle in &live.values[..live.count] {
            let index = self.by_handle(handle);
            if handle == self.incoming.handle || index.is_some_and(|i| !self.links[i].closing) {
                continue;
            }
            if index.is_none() && owner && !busy {
                waiting = true;
                // Bound feature exchange so a silent peer cannot hold the initiator.
                if !self.create_waiting {
                    let delay = ticks(5000);
                    self.create_deadline = now().wrapping_add(delay);
                    self.create_timeout.reset(delay);
                    self.create_waiting = true;
                }
                if !radio::due(now(), self.create_deadline) {
                    if !self.create_timeout.active() {
                        self.create_timeout.reset(ticks(1000));
                    }
                    continue;
                }
                if self.create_timeout.active() {
                    self.create_timeout.stop();
                }
            }
            self.close(handle);
        }
        if !waiting && (self.create_waiting || !busy && self.create_timeout.active()) {
            self.create_timeout.stop();
            self.create_waiting = false;
        }
        if busy || waiting {
            return refused;
        }
        if let Some(i) = direct {
            self.links[i].started = false;
            if self.links[i].closing {
                self.retire(i, self.links[i].error);
            }
        }
        if self.auto_active {
            self.delay_auto();
            self.auto_active = false;
            self.auto_cancel = false;
        }
        refused
    }
    fn load(&self, exclude: u16) -> Load {
        let mut load = Load::default();
        let live = handles();
        for &handle in &live.values[..live.count] {
            if handle == exclude {
                continue;
            }
            let Ok(desc) = connection(handle) else {
                continue;
            };
            let fast = self
                .by_handle(handle)
                .map_or(handle == self.incoming.handle && self.incoming.fast, |i| {
                    self.links[i].fast
                });
            load.add(desc.conn_itvl, fast);
        }
        load
    }
    fn retry_direct(&mut self, i: usize, status: i32) -> bool {
        let l = &mut self.links[i];
        if l.closing || !radio::resource_refusal(status) || l.create_interval == radio::SLOW {
            return false;
        }
        l.create_interval = radio::longer(l.create_interval);
        l.started = false;
        true
    }
    fn finish_lengthening(&mut self, i: usize) {
        if self.links[i].settling != Settling::Idle {
            self.links[i].settling = Settling::Idle;
            self.lengthening.stop();
        }
    }
    fn settle(&mut self, i: usize, desc: &sys::ble_gap_conn_desc) {
        let l = &self.links[i];
        let load = self.load(l.connection);
        let interval = load.entitlement(l.fast, CONNECTIONS);
        if l.closing
            || load.live != 0
            || l.create_interval >= interval
            || desc.conn_itvl >= interval
        {
            self.finish_lengthening(i);
            return;
        }
        let params = sys::ble_gap_upd_params {
            itvl_min: interval,
            itvl_max: interval,
            latency: desc.conn_latency,
            supervision_timeout: desc.supervision_timeout,
            min_ce_len: sys::BLE_GAP_INITIAL_CONN_MIN_CE_LEN as u16,
            max_ce_len: sys::BLE_GAP_INITIAL_CONN_MAX_CE_LEN as u16,
        };
        let status = unsafe { sys::ble_gap_update_params(l.connection, &params) };
        if status != 0 && status != sys::BLE_HS_EALREADY as i32 {
            self.finish_lengthening(i);
            return;
        }
        if l.settling == Settling::Idle {
            let delay = ticks(2000);
            self.lengthening_deadline = now().wrapping_add(delay);
            if self.lengthening.reset(delay) != 0 {
                return;
            }
        }
        self.links[i].settling = if status == sys::BLE_HS_EALREADY as i32 {
            Settling::WaitPeer
        } else {
            Settling::Submitted
        };
    }
    fn interval_updated(&mut self, handle: u16, status: i32) {
        let Some(i) = self.by_handle(handle) else {
            return;
        };
        match self.links[i].settling {
            Settling::Submitted => {
                self.finish_lengthening(i);
                schedule();
            }
            // A disconnect can complete an update. Retry after GAP retires that link.
            Settling::WaitPeer => {
                self.links[i].settling = Settling::Retry;
                schedule();
            }
            _ => {}
        }
        if status != 0 {
            return;
        }
        if let Ok(desc) = connection(handle) {
            let old = self.links[i].interval;
            self.links[i].interval = desc.conn_itvl;
            if old != 0 && desc.conn_itvl > old {
                self.budget_changed();
            }
        }
    }
    #[inline(never)]
    fn resume(&mut self) -> bool {
        if !self.synced {
            return false;
        }
        if (self.scan_id == 0 || self.running_scan != self.scan_id)
            && (scan_active() || self.scan_unresolved)
            && self.stop_scan() != 0
        {
            return true;
        }
        let pending = self.started().or_else(|| {
            self.links
                .iter()
                .position(|l| l.token != 0 && l.connection == NONE)
        });
        let mut lengthening = self
            .links
            .iter()
            .position(|l| l.token != 0 && l.settling != Settling::Idle);
        let normal = self
            .links
            .iter()
            .filter(|l| l.token != 0 && !l.pairing)
            .count();
        let pairing = self.links.iter().any(|l| l.token != 0 && l.pairing);
        if let Some(i) = lengthening
            && self.links[i].settling == Settling::Retry
            && !radio::due(now(), self.lengthening_deadline)
        {
            if let Ok(desc) = connection(self.links[i].connection) {
                self.settle(i, &desc);
            } else {
                self.finish_lengthening(i);
            }
            if self.links[i].settling == Settling::Idle {
                lengthening = None;
            }
        }
        if self.auto_active {
            return if pending.is_some()
                || self.scan_id != 0
                || self.auto_dirty
                || self.reconnect_count == 0
            {
                self.cancel_auto() != 0
            } else {
                false
            };
        }
        if conn_active() || self.incoming.handle != NONE {
            return false;
        }
        if let Some(i) = pending {
            if self.links[i].started || lengthening.is_some() {
                return false;
            }
            if self.stop_scan() != 0 {
                return true;
            }
            let load = self.load(NONE);
            let l = &mut self.links[i];
            let desired = load.entitlement(l.fast, CONNECTIONS);
            l.create_interval = l.create_interval.max(desired);
            let params = connection_params(l.create_interval);
            let address = address(l.peer);
            let status = unsafe {
                sys::ble_gap_connect(
                    sys::BLE_OWN_ADDR_PUBLIC as u8,
                    &address,
                    30000,
                    &params,
                    Some(gap),
                    l.token as usize as *mut c_void,
                )
            };
            if status == 0 {
                l.started = true;
            } else {
                if !self.retry_direct(i, status) {
                    self.fail(i, Error::Connection);
                }
                schedule();
            }
            return false;
        }
        if self.scan_id != 0 {
            return self.start_scan() != 0;
        }
        if self.reconnect_count == 0
            || self.auto_consumed
            || normal + usize::from(pairing) >= CONNECTIONS
            || self.retry_pending
            || lengthening.is_some()
        {
            return false;
        }
        // A fast peer's entitlement is never slower than a normal peer's. Finish
        // the sole-link update before initiating another connection.
        let desired = self.load(NONE).entitlement(
            self.reconnect_fast[..self.reconnect_count].contains(&true),
            CONNECTIONS,
        );
        self.auto_interval = self.retry_interval.max(desired);
        let mut status =
            unsafe { sys::ble_gap_wl_set(self.reconnect.as_ptr(), self.reconnect_count as u8) };
        if status == 0 {
            self.auto_dirty = false;
            self.auto_attempt = self.auto_attempt.wrapping_add(1).max(1);
            let params = connection_params(self.auto_interval);
            status = unsafe {
                sys::ble_gap_connect(
                    sys::BLE_OWN_ADDR_PUBLIC as u8,
                    ptr::null(),
                    i32::MAX,
                    &params,
                    Some(auto_gap),
                    self.auto_attempt as usize as *mut c_void,
                )
            };
        }
        if status == 0 {
            self.auto_active = true;
        } else if !self.defer_auto(status) {
            self.delay_auto();
        }
        false
    }
    fn retire(&mut self, i: usize, code: u8) {
        emit(Event {
            token: self.links[i].token,
            code,
            ..event(DISCONNECTED)
        });
        self.links[i] = Link::default();
    }
    fn disconnected(&mut self, handle: u16, reason: i32) {
        if let Some(i) = self.close_index(handle) {
            self.closes[i] = None;
        }
        if self.incoming.handle == handle {
            self.incoming.attempt = 0;
            self.incoming.handle = NONE;
            self.auto_consumed = false;
            self.incoming_timeout.stop();
            self.budget_changed();
        }
        let Some(i) = self.by_handle(handle) else {
            return;
        };
        self.finish_lengthening(i);
        self.budget_changed();
        let l = &self.links[i];
        let mut code = if l.closing {
            l.error
        } else {
            Error::Connection as u8
        };
        // A peer can reject stored keys before it reports an encryption result.
        if !l.reported
            && code == Error::Connection as u8
            && radio::security_error(reason) == Error::Auth
        {
            code = Error::Auth as u8;
        }
        if !inventory(None) {
            code = Error::Storage as u8;
        }
        self.retire(i, code);
    }
}
impl Host {
    fn security_ready(&mut self, i: usize) {
        let l = &self.links[i];
        if l.closing || !l.secure || !l.mtu_done {
            return;
        }
        let Ok(desc) = connection(l.connection) else {
            self.fail(i, Error::Connection);
            return;
        };
        if !inventory(None) {
            self.fail(i, Error::Storage);
            return;
        }
        if !l.reported {
            emit(Event {
                token: l.token,
                number: u32::from(l.mtu - 3),
                ..event(CONNECTED)
            });
        }
        let mut e = Event {
            token: l.token,
            peer: peer(desc.peer_id_addr),
            bonded: (desc.sec_state.bonded() as u8),
            encrypted: (desc.sec_state.encrypted() as u8),
            authenticated: 1 + (desc.sec_state.authenticated() as u8),
            key_size: (desc.sec_state.key_size() as u8),
            ..event(SECURITY)
        };
        // NimBLE exposes SC on the bond, not the connection. Report it only
        // after matching the peer LTK to this encrypted session's metadata.
        if (desc.sec_state.encrypted() as u8) != 0 && (desc.sec_state.bonded() as u8) != 0 {
            bonds::with(|b| {
                if let Ok(value) =
                    b.read(Direction::Peer, Some(bonds::address(desc.peer_id_addr)), 0)
                    && value.flags & 1 != 0
                    && value.key_size == (desc.sec_state.key_size() as u8)
                    && (value.flags >> 3) & 1 == (desc.sec_state.authenticated() as u8)
                {
                    e.secure_connections = 1 + ((value.flags >> 5) & 1);
                }
            });
        }
        self.links[i].reported = true;
        emit(e);
    }
    fn connected(&mut self, i: usize) {
        let handle = self.links[i].connection;
        if !self.synced {
            self.fail(i, Error::Radio);
            return;
        }
        if self.links[i].closing {
            self.close(handle);
            return;
        }
        if self.close_index(handle).is_some() {
            self.fail(i, Error::Connection);
            return;
        }
        let l = &mut self.links[i];
        if unsafe {
            sys::ble_gattc_exchange_mtu(
                l.connection,
                Some(mtu_callback),
                l.token as usize as *mut c_void,
            )
        } != 0
        {
            l.mtu = 23;
            l.mtu_done = true;
        }
        if let Ok(desc) = connection(l.connection) {
            l.interval = desc.conn_itvl;
            self.settle(i, &desc);
            if (desc.sec_state.encrypted() as u8) != 0 && (desc.sec_state.bonded() as u8) != 0 {
                self.links[i].secure = true;
                self.security_ready(i);
                return;
            }
        }
        self.queue_security(SecurityAction::Start {
            token: self.links[i].token,
            handle: self.links[i].connection,
        });
    }
}
unsafe extern "C" fn mtu_callback(
    _: u16,
    error: *const sys::ble_gatt_error,
    mtu: u16,
    arg: *mut c_void,
) -> i32 {
    let status = unsafe { (*error).status };
    with_host(|h| {
        if let Some(i) = h.by_token(arg as usize as u32) {
            h.links[i].mtu = if status == 0 { mtu } else { 23 };
            h.links[i].mtu_done = true;
            h.security_ready(i);
        }
    });
    0
}
pub(crate) unsafe extern "C" fn auto_gap(event: *mut sys::ble_gap_event, arg: *mut c_void) -> i32 {
    let e = unsafe { &*event };
    let attempt = arg as usize as u32;
    let stale = with_host(|h| {
        if e.type_ as u32 == sys::BLE_GAP_EVENT_CONNECT
            && (attempt != h.auto_attempt || !h.auto_active)
        {
            let connected = unsafe { e.__bindgen_anon_1.connect };
            if connected.status == 0 {
                h.close_unowned(connected.conn_handle);
            }
            schedule();
            return true;
        }
        // An ACL can disconnect during version exchange, before CONNECT.
        // Previously accepted links keep their own callback attempt ID.
        if e.type_ as u32 == sys::BLE_GAP_EVENT_DISCONNECT
            && attempt == h.auto_attempt
            && h.auto_active
        {
            let handle = unsafe { e.__bindgen_anon_1.disconnect.conn.conn_handle };
            if handle != h.incoming.handle && h.by_handle(handle).is_none() {
                h.auto_active = false;
                h.auto_cancel = false;
                h.delay_auto();
            }
        }
        false
    });
    if stale {
        0
    } else {
        unsafe { gap(event, ptr::null_mut()) }
    }
}
#[inline(never)]
fn resolve_advertiser(addr: sys::ble_addr_t) -> sys::ble_addr_t {
    if addr.type_ == 1 {
        bonds::with(|b| {
            b.resolve(addr.val, |irk, raw| {
                let mut raw = *raw;
                raw.reverse();
                cordial_core::bonds::resolves_rpa(irk, &raw)
            })
        })
        .filter(|a| a.kind <= 1 && a.bytes != [0; 6])
        .map(bonds::native)
        .unwrap_or(addr)
    } else {
        addr
    }
}
#[inline(never)]
fn advertisement(e: &sys::ble_gap_event) {
    let scan = HOST.with_borrow(|h| {
        let h = h.as_ref().unwrap();
        (h.scan_id != 0 && h.running_scan == h.scan_id && h.scan_unresolved).then_some(h.scan_id)
    });
    let Some(scan) = scan else {
        return;
    };
    let d = unsafe { &e.__bindgen_anon_1.disc };
    let mut fields = sys::ble_hs_adv_fields::default();
    if d.addr.type_ > 1
        || unsafe { sys::ble_hs_adv_parse_fields(&mut fields, d.data, d.length_data) } != 0
    {
        return;
    }
    // Keep the on-air address for pairing; resolve only the identity
    // with application-owned IRKs, without changing saved records.
    let resolved = resolve_advertiser(d.addr);
    emit(Event {
        scan,
        peer: peer(resolved),
        address: peer(d.addr),
        rssi: i16::from(d.rssi),
        code: u8::from(matches!(
            d.event_type as u32,
            sys::BLE_HCI_ADV_RPT_EVTYPE_ADV_IND | sys::BLE_HCI_ADV_RPT_EVTYPE_DIR_IND
        )),
        number: if fields.appearance_is_present() != 0 {
            u32::from(fields.appearance)
        } else {
            0
        },
        data: fields.name,
        length: u16::from(fields.name_len),
        ..event(FOUND)
    });
}
pub(crate) unsafe extern "C" fn gap(event_ptr: *mut sys::ble_gap_event, arg: *mut c_void) -> i32 {
    let e = unsafe { &mut *event_ptr };
    if u32::from(e.type_) == sys::BLE_GAP_EVENT_DISC {
        advertisement(e);
        return 0;
    }
    if u32::from(e.type_) == sys::BLE_GAP_EVENT_NOTIFY_RX {
        notification(e);
        return 0;
    }
    with_host(|h| dispatch(h, e, arg))
}
#[inline(never)]
fn dispatch(h: &mut Host, e: &mut sys::ble_gap_event, arg: *mut c_void) -> i32 {
    let direct = h.by_token(arg as usize as u32);
    match e.type_ as u32 {
        sys::BLE_GAP_EVENT_DISC_COMPLETE => schedule(),
        sys::BLE_GAP_EVENT_CONNECT => {
            let c = unsafe { e.__bindgen_anon_1.connect };
            if arg.is_null() {
                let expected = h.auto_active;
                h.auto_active = false;
                h.auto_cancel = false;
                if c.status == 0 {
                    h.clear_retry();
                    match connection(c.conn_handle) {
                        Ok(desc)
                            if h.synced
                                && expected
                                && h.incoming.handle == NONE
                                && h.close_index(c.conn_handle).is_none() =>
                        {
                            h.next_attempt = h.next_attempt.wrapping_add(1).max(1);
                            h.incoming.attempt = h.next_attempt;
                            h.incoming.handle = c.conn_handle;
                            h.incoming.fast = h.reconnect[..h.reconnect_count]
                                .iter()
                                .position(|p| {
                                    p.type_ == desc.peer_id_addr.type_ & 1
                                        && p.val == desc.peer_id_addr.val
                                })
                                .is_some_and(|i| h.reconnect_fast[i]);
                            h.auto_consumed = true;
                            let delay = ticks(5000);
                            h.incoming.deadline = now().wrapping_add(delay);
                            if h.incoming_timeout.reset(delay) != 0 {
                                h.reject_incoming();
                                return 0;
                            }
                            emit(Event {
                                number: h.incoming.attempt,
                                peer: peer(desc.peer_id_addr),
                                ..event(INCOMING)
                            });
                        }
                        _ => {
                            h.close_unowned(c.conn_handle);
                        }
                    }
                } else if !h.defer_auto(c.status)
                    && ![sys::BLE_HS_EAPP as i32, sys::BLE_HS_EPREEMPTED as i32].contains(&c.status)
                {
                    h.delay_auto();
                }
                // An initiation failure releases the master state; keep
                // waiting for peers. Host resets arrive through reset_cb.
                schedule();
                return 0;
            }
            let Some(i) = direct else {
                if c.status == 0 {
                    h.close_unowned(c.conn_handle);
                }
                schedule();
                return 0;
            };
            h.links[i].started = false;
            if c.status != 0 {
                if h.links[i].closing {
                    h.retire(i, h.links[i].error);
                } else if c.status != sys::BLE_HS_EPREEMPTED as i32 && !h.retry_direct(i, c.status)
                {
                    h.fail(i, Error::Connection);
                }
            } else {
                h.links[i].connection = c.conn_handle;
                h.connected(i);
            }
            schedule();
        }
        sys::BLE_GAP_EVENT_TERM_FAILURE => {
            let handle = unsafe { e.__bindgen_anon_1.term_failure.conn_handle };
            if connection(handle).is_ok() {
                // NimBLE keeps the ACL marked terminating after a failed completion.
                h.reset_radio();
            }
        }
        sys::BLE_GAP_EVENT_DISCONNECT => {
            let d = unsafe { &e.__bindgen_anon_1.disconnect };
            schedule();
            if let Some(i) = direct
                && h.links[i].started
                && h.links[i].connection == NONE
            {
                h.links[i].started = false;
                if h.links[i].closing {
                    h.retire(i, h.links[i].error);
                }
            }
            h.disconnected(d.conn.conn_handle, d.reason);
        }
        sys::BLE_GAP_EVENT_CONN_UPDATE => {
            let c = unsafe { e.__bindgen_anon_1.conn_update };
            h.interval_updated(c.conn_handle, c.status);
        }
        sys::BLE_GAP_EVENT_ENC_CHANGE => {
            let c = unsafe { e.__bindgen_anon_1.enc_change };
            let Some(i) = h.by_handle(c.conn_handle) else {
                return 0;
            };
            if h.links[i].closing {
                return 0;
            }
            if c.status != 0 {
                h.fail(i, radio::security_error(c.status));
                return 0;
            }
            let Ok(desc) = connection(c.conn_handle) else {
                h.fail(i, Error::Connection);
                return 0;
            };
            if (desc.sec_state.encrypted() as u8) == 0 || (desc.sec_state.bonded() as u8) == 0 {
                h.fail(i, Error::Auth);
                return 0;
            }
            h.links[i].secure = true;
            h.security_ready(i);
        }
        sys::BLE_GAP_EVENT_PASSKEY_ACTION => {
            let p = unsafe { e.__bindgen_anon_1.passkey };
            let Some(i) = h.by_handle(p.conn_handle) else {
                return 0;
            };
            let l = &mut h.links[i];
            if !l.pairing || l.adopted || l.closing {
                h.fail(i, Error::Auth);
                return 0;
            }
            l.prompt = p.params.action;
            let mut e = Event {
                token: l.token,
                ..event(PROMPT)
            };
            match u32::from(l.prompt) {
                sys::BLE_SM_IOACT_DISP => {
                    let passkey = unsafe { idf::esp_random() } % 1_000_000;
                    let io = sys::ble_sm_io {
                        action: l.prompt,
                        __bindgen_anon_1: sys::ble_sm_io__bindgen_ty_1 { passkey },
                    };
                    e.code = DISPLAY as u8;
                    e.number = passkey;
                    let action = SecurityAction::Reply {
                        token: l.token,
                        handle: l.connection,
                        io,
                        prompt: Some(e),
                    };
                    h.queue_security(action);
                    return 0;
                }
                sys::BLE_SM_IOACT_INPUT => e.code = ENTER as u8,
                sys::BLE_SM_IOACT_NUMCMP => {
                    e.code = CONFIRM as u8;
                    e.number = p.params.numcmp;
                }
                _ => {
                    h.fail(i, Error::Auth);
                    return 0;
                }
            }
            emit(e);
        }
        sys::BLE_GAP_EVENT_REPEAT_PAIRING => {
            let handle = unsafe { e.__bindgen_anon_1.repeat_pairing.conn_handle };
            let Some(i) = h.by_handle(handle) else {
                return sys::BLE_GAP_REPEAT_PAIRING_IGNORE as i32;
            };
            let l = &h.links[i];
            // A saved device that asks to pair again has lost its bond.
            if (!l.pairing || l.adopted) && !l.closing {
                h.fail(i, Error::Auth);
                return sys::BLE_GAP_REPEAT_PAIRING_IGNORE as i32;
            }
            if !l.pairing || l.adopted || l.closing {
                return sys::BLE_GAP_REPEAT_PAIRING_IGNORE as i32;
            }
            let Ok(desc) = connection(handle) else {
                return sys::BLE_GAP_REPEAT_PAIRING_IGNORE as i32;
            };
            let addr = bonds::address(desc.peer_id_addr);
            if bonds::with_mut(|b| {
                b.read(Direction::Peer, Some(addr), 0)
                    .is_ok_and(|v| v.flags & 2 != 0)
                    && b.mark_dirty(addr).is_err()
            }) || unsafe { sys::ble_store_util_delete_peer(&desc.peer_id_addr) } != 0
            {
                return sys::BLE_GAP_REPEAT_PAIRING_IGNORE as i32;
            }
            return sys::BLE_GAP_REPEAT_PAIRING_RETRY as i32;
        }
        sys::BLE_GAP_EVENT_CONN_UPDATE_REQ | sys::BLE_GAP_EVENT_L2CAP_UPDATE_REQ => {
            let r = unsafe { &mut e.__bindgen_anon_1.conn_update_req };
            let p = unsafe { &*r.peer_params };
            let index = direct.or_else(|| h.by_handle(r.conn_handle));
            let choice = connection(r.conn_handle).ok().and_then(|desc| {
                if index.is_some_and(|i| h.links[i].settling != Settling::Idle) {
                    None
                } else {
                    h.load(r.conn_handle).requested(
                        desc.conn_itvl,
                        p.itvl_min,
                        p.itvl_max,
                        CONNECTIONS,
                    )
                }
            });
            let Some(chosen) = choice else {
                return sys::ble_error_codes_BLE_ERR_CONN_PARMS as i32;
            };
            // NimBLE uses the request's mutable storage for L2CAP updates.
            let params = if r.self_params.is_null() {
                r.peer_params.cast_mut()
            } else {
                r.self_params
            };
            unsafe {
                (*params).itvl_min = chosen;
                (*params).itvl_max = chosen;
            }
        }
        _ => {}
    }
    0
}
// Keep the ATT payload buffer off pairing and connection callback frames.
#[inline(never)]
fn notification(e: &sys::ble_gap_event) {
    let n = unsafe { e.__bindgen_anon_1.notify_rx };
    let owner = HOST.with_borrow(|host| {
        let h = host.as_ref().unwrap();
        h.by_handle(n.conn_handle)
            .map(|i| {
                let link = &h.links[i];
                (link.token, link.secure && !link.closing, !link.mtu_done)
            })
            .or_else(|| (h.incoming.handle == n.conn_handle).then_some((0, false, true)))
    });
    let Some((token, input, awaiting_mtu)) = owner else {
        return;
    };
    if n.attr_handle != 0
        && (!input || awaiting_mtu || fence(token, |f| f.watches(n.attr_handle)))
        && is_change_candidate(n.om)
        && let Ok(desc) = connection(n.conn_handle)
        && desc.sec_state.encrypted() != 0
        && desc.sec_state.bonded() != 0
    {
        let (revision, watched) = fence(token, |f| (f.observe(n.attr_handle), f.watched()));
        if revision.is_some() || (!input || awaiting_mtu) && !watched {
            emit(Event {
                token,
                peer: peer(desc.peer_id_addr),
                handle: n.attr_handle,
                number: revision.unwrap_or_default(),
                ..event(if revision.is_some() {
                    CACHE_CHANGED
                } else {
                    CACHE_CANDIDATE
                })
            });
            if revision.is_some() || !input {
                return;
            }
            // The profile needs the original bytes for an early input report.
        }
    }
    if !input {
        return;
    }
    let status = unsafe {
        emit_mbuf(
            Event {
                token,
                handle: n.attr_handle,
                ..event(NOTIFICATION)
            },
            n.om,
        )
    };
    if status != 0 {
        with_host(|h| {
            if let Some(i) = h.by_token(token) {
                h.fail(i, Error::Overflow);
            }
        });
    }
}
fn is_change_candidate(buffer: *const sys::os_mbuf) -> bool {
    let mut bytes = [0; 4];
    (unsafe { copy_mbuf(buffer, &mut bytes) } == Ok(4)) && service_changed(&bytes)
}
// Single-segment ATT values remain owned by NimBLE until this callback returns.
unsafe fn emit_mbuf(mut event: Event, buffer: *const sys::os_mbuf) -> i32 {
    let length = unsafe { (*buffer.add(1).cast::<sys::os_mbuf_pkthdr>()).omp_len };
    if length > 512 {
        return sys::BLE_HS_EMSGSIZE as i32;
    }
    if unsafe { (*buffer).om_len } == length {
        event.data = unsafe { (*buffer).om_data };
        event.length = length;
        emit(event);
        0
    } else {
        unsafe { emit_fragmented(event, buffer) }
    }
}
#[inline(never)]
unsafe fn emit_fragmented(mut event: Event, buffer: *const sys::os_mbuf) -> i32 {
    let mut data = [0; 512];
    match unsafe { copy_mbuf(buffer, &mut data) } {
        Ok(length) => {
            event.data = data.as_ptr();
            event.length = length;
            emit(event);
            0
        }
        Err(status) => status,
    }
}
// The SDK places os_mbuf_pkthdr immediately after os_mbuf for packet buffers.
unsafe fn copy_mbuf(buffer: *const sys::os_mbuf, out: &mut [u8]) -> Result<u16, i32> {
    let length = unsafe { (*buffer.add(1).cast::<sys::os_mbuf_pkthdr>()).omp_len };
    if usize::from(length) > out.len()
        || unsafe { sys::os_mbuf_copydata(buffer, 0, i32::from(length), out.as_mut_ptr().cast()) }
            != 0
    {
        return Err(sys::BLE_HS_EMSGSIZE as i32);
    }
    Ok(length)
}
fn emit_uuid(mut event: Event, uuid: &sys::ble_uuid_t) -> i32 {
    let mut data = [0u8; 16];
    let status = unsafe { sys::ble_uuid_flat(uuid, data.as_mut_ptr().cast()) };
    if status != 0 {
        complete(event.request, status, false);
        return status;
    }
    event.data = data.as_ptr();
    event.length = unsafe { sys::ble_uuid_length(uuid) } as u16;
    emit(event);
    0
}
unsafe extern "C" fn service_callback(
    _: u16,
    error: *const sys::ble_gatt_error,
    service: *const sys::ble_gatt_svc,
    arg: *mut c_void,
) -> i32 {
    let request = arg as usize as u32;
    let status = i32::from(unsafe { (*error).status });
    if status != 0 {
        complete(
            request,
            if status == sys::BLE_HS_EDONE as i32 {
                0
            } else {
                status
            },
            false,
        );
        return 0;
    }
    let s = unsafe { &*service };
    emit_uuid(
        Event {
            request,
            start: s.start_handle,
            end: s.end_handle,
            ..event(SERVICE)
        },
        unsafe { &s.uuid.u },
    )
}
unsafe extern "C" fn characteristic_callback(
    _: u16,
    error: *const sys::ble_gatt_error,
    characteristic: *const sys::ble_gatt_chr,
    arg: *mut c_void,
) -> i32 {
    let request = arg as usize as u32;
    let status = i32::from(unsafe { (*error).status });
    if status != 0 {
        complete(
            request,
            if status == sys::BLE_HS_EDONE as i32 {
                0
            } else {
                status
            },
            false,
        );
        return 0;
    }
    let c = unsafe { &*characteristic };
    emit_uuid(
        Event {
            request,
            start: c.def_handle,
            handle: c.val_handle,
            properties: c.properties,
            ..event(CHARACTERISTIC)
        },
        unsafe { &c.uuid.u },
    )
}
unsafe extern "C" fn descriptor_callback(
    _: u16,
    error: *const sys::ble_gatt_error,
    _: u16,
    descriptor: *const sys::ble_gatt_dsc,
    arg: *mut c_void,
) -> i32 {
    let request = arg as usize as u32;
    let status = i32::from(unsafe { (*error).status });
    if status != 0 {
        complete(
            request,
            if status == sys::BLE_HS_EDONE as i32 {
                0
            } else {
                status
            },
            false,
        );
        return 0;
    }
    let d = unsafe { &*descriptor };
    emit_uuid(
        Event {
            request,
            handle: d.handle,
            ..event(DESCRIPTOR)
        },
        unsafe { &d.uuid.u },
    )
}
unsafe extern "C" fn include_callback(
    conn: u16,
    error: *const sys::ble_gatt_error,
    attr: *mut sys::ble_gatt_attr,
    arg: *mut c_void,
) -> i32 {
    let request = arg as usize as u32;
    let mut status = i32::from(unsafe { (*error).status });
    with_host(|h| {
        let Some(i) = h.by_handle(conn) else {
            return 0;
        };
        if h.links[i].read.request != request {
            return 0;
        }
        if [
            sys::BLE_HS_EDONE as i32,
            (sys::BLE_HS_ERR_ATT_BASE + sys::BLE_ATT_ERR_ATTR_NOT_FOUND) as i32,
        ]
        .contains(&status)
        {
            status = 0;
        } else if status == 0 {
            let a = unsafe { &*attr };
            let mut data = [0u8; 6];
            let length = unsafe { (*a.om.add(1).cast::<sys::os_mbuf_pkthdr>()).omp_len };
            if !matches!(length, 4 | 6) {
                return 0;
            }
            if unsafe { copy_mbuf(a.om, &mut data) }.is_ok() {
                emit(Event {
                    request,
                    handle: a.handle,
                    start: u16::from_le_bytes([data[0], data[1]]),
                    end: u16::from_le_bytes([data[2], data[3]]),
                    data: data[4..].as_ptr(),
                    length: length - 4,
                    ..event(INCLUDE)
                });
                return 0;
            }
            status = sys::BLE_HS_EMSGSIZE as i32;
        }
        h.links[i].read.request = 0;
        complete(request, status, false);
        status
    })
}
unsafe extern "C" fn read_callback(
    conn: u16,
    error: *const sys::ble_gatt_error,
    attr: *mut sys::ble_gatt_attr,
    arg: *mut c_void,
) -> i32 {
    let request = arg as usize as u32;
    let status = i32::from(unsafe { (*error).status });
    with_host(|h| {
        let Some(i) = h.by_handle(conn) else {
            return 0;
        };
        let read = &mut h.links[i].read;
        if read.request != request {
            return 0;
        }
        if status != 0 {
            if let Some(status) = read.finish(request, status) {
                complete(request, status, false);
            }
            return 0;
        }
        let a = unsafe { &*attr };
        let length = unsafe { (*a.om.add(1).cast::<sys::os_mbuf_pkthdr>()).omp_len };
        let status = if read.chunk(request, a.offset, length) == Ok(true) {
            unsafe {
                emit_mbuf(
                    Event {
                        request,
                        offset: a.offset,
                        ..event(DATA)
                    },
                    a.om,
                )
            }
        } else {
            sys::BLE_HS_EMSGSIZE as i32
        };
        if status != 0 {
            read.request = 0;
            complete(request, status, false);
        }
        status
    })
}
unsafe extern "C" fn uuid_callback(
    conn: u16,
    error: *const sys::ble_gatt_error,
    attr: *mut sys::ble_gatt_attr,
    arg: *mut c_void,
) -> i32 {
    let request = arg as usize as u32;
    let status = i32::from(unsafe { (*error).status });
    with_host(|h| {
        let Some(i) = h.by_handle(conn) else {
            return 0;
        };
        let read = &mut h.links[i].read;
        if read.request != request {
            return 0;
        }
        if status != 0 {
            read.request = 0;
            complete(
                request,
                if status == sys::BLE_HS_EDONE as i32 {
                    0
                } else {
                    status
                },
                true,
            );
            return 0;
        }
        if read.found {
            return 0;
        }
        let a = unsafe { &*attr };
        let length = unsafe { (*a.om.add(1).cast::<sys::os_mbuf_pkthdr>()).omp_len };
        let status = if read.uuid(request, length) == Ok(true) {
            unsafe {
                emit_mbuf(
                    Event {
                        request,
                        ..event(DATA)
                    },
                    a.om,
                )
            }
        } else {
            sys::BLE_HS_EMSGSIZE as i32
        };
        if status != 0 {
            read.request = 0;
            complete(request, status, true);
        }
        status
    })
}
unsafe extern "C" fn write_callback(
    _: u16,
    error: *const sys::ble_gatt_error,
    _: *mut sys::ble_gatt_attr,
    arg: *mut c_void,
) -> i32 {
    complete(
        arg as usize as u32,
        i32::from(unsafe { (*error).status }),
        false,
    );
    0
}

#[cfg(not(test))]
unsafe extern "C" {
    #[link_name = "__real_esp_vhci_host_send_packet"]
    fn vhci_send(data: *mut u8, len: u16);
}
#[cfg(test)]
use crate::mock::vhci_send;

// NimBLE can queue an Execute for ACL credits. Change the flag only at the
// controller handoff, after the queue and VHCI send semaphore.
#[cfg_attr(not(test), unsafe(no_mangle))]
pub(crate) unsafe extern "C" fn __wrap_esp_vhci_host_send_packet(data: *mut u8, len: u16) {
    if len == 11 {
        fence_execute(unsafe { &mut *data.cast::<[u8; 11]>() });
    }
    unsafe { vhci_send(data, len) }
}

fn fence_execute(packet: &mut [u8; 11]) {
    // H4 ACL, first non-flush fragment, complete two-byte Execute on fixed ATT.
    let &[0x02, lo, hi, 6, 0, 2, 0, 4, 0, 0x18, 1] = &*packet else {
        return;
    };
    if hi & 0xf0 != 0 {
        return;
    }
    let conn = u16::from_le_bytes([lo, hi]);
    HOST.with_borrow_mut(|host| {
        let Some(h) = host.as_mut() else {
            return;
        };
        let Some(i) = h.by_handle(conn) else {
            return;
        };
        let l = &mut h.links[i];
        // Cordial owns the only prepare/execute procedure on this bearer.
        if let Some(write) = &mut l.long_write
            && matches!(write.phase, LongWritePhase::Preparing)
        {
            if l.closing || write.revision != fence(l.token, |f| f.observed) {
                packet[10] = 0;
                write.phase = LongWritePhase::Cancelling;
            } else {
                write.phase = LongWritePhase::Executing;
            }
        } else if l.closing {
            // A timeout can release the write before NimBLE drains its ACL queue.
            packet[10] = 0;
        }
    });
}

unsafe extern "C" fn long_write_callback(
    conn: u16,
    error: *const sys::ble_gatt_error,
    _: *mut sys::ble_gatt_attr,
    arg: *mut c_void,
) -> i32 {
    let request = arg as usize as u32;
    let status = i32::from(unsafe { (*error).status });
    with_host(|h| {
        let Some(i) = h.by_handle(conn) else {
            return;
        };
        let l = &mut h.links[i];
        if !l.long_write.as_ref().is_some_and(|w| w.request == request) {
            return;
        }
        let write = l.long_write.take().unwrap();
        let cancelled = matches!(write.phase, LongWritePhase::Cancelling)
            || matches!(write.phase, LongWritePhase::Preparing)
                && write.revision != fence(l.token, |f| f.observed);
        let close = status != 0 && !l.closing && !matches!(write.phase, LongWritePhase::Executing);
        complete(
            request,
            if cancelled && !database_out_of_sync(status) {
                sys::BLE_HS_ENOTCONN as i32
            } else {
                status
            },
            false,
        );
        if close {
            // NimBLE can end a failed Prepare without confirming a Cancel.
            h.fail(i, Error::Connection);
        }
    });
    0
}

struct Privacy;
impl cordial_esp_platform::privacy::Backend for Privacy {
    fn live(&mut self, peer: cordial_esp_platform::bonds::Address) -> bool {
        live(&bonds::native(peer))
    }
    fn dirty(&mut self, peer: cordial_esp_platform::bonds::Address) -> bool {
        bonds::with(|b| b.dirty(peer))
    }
    fn read(
        &mut self,
        peer: cordial_esp_platform::bonds::Address,
    ) -> Result<cordial_esp_platform::bonds::Security, i32> {
        bonds::with(|b| {
            b.read(Direction::Peer, Some(peer), 0)
                .map_err(|e| bonds::status(Err(e)))
        })
    }
    fn remove_controller(&mut self, peer: cordial_esp_platform::bonds::Address) -> i32 {
        unsafe { sys::ble_hs_pvcy_remove_entry(peer.kind, peer.bytes.as_ptr()) }
    }
    fn delete_host(&mut self, peer: cordial_esp_platform::bonds::Address) -> i32 {
        unsafe { sys::ble_store_util_delete_peer(&bonds::native(peer)) }
    }
    fn clean(&mut self, peer: cordial_esp_platform::bonds::Address) {
        bonds::with_mut(|b| b.clean(peer));
    }
    fn mark_dirty(&mut self, peer: cordial_esp_platform::bonds::Address) -> i32 {
        bonds::with_mut(|b| bonds::status(b.mark_dirty(peer)))
    }
    fn same_privacy(&mut self, bytes: &[u8]) -> bool {
        bonds::with(|b| b.same_privacy(bytes))
    }
    fn import(&mut self, bytes: &[u8]) -> i32 {
        bonds::with_mut(|b| bonds::status(b.import(bytes)))
    }
    fn install_controller(&mut self, value: &cordial_esp_platform::bonds::Security) -> i32 {
        unsafe { sys::ble_store_write_peer_sec(&bonds::security(*value)) }
    }
    fn stop_scan(&mut self) -> i32 {
        with_host(Host::stop_scan)
    }
    fn inventory(&mut self, absent: Option<cordial_esp_platform::bonds::Address>) -> bool {
        inventory(absent.map(bonds::native))
    }
}
impl Host {
    fn changes_privacy(&mut self, c: &Command) -> bool {
        match u32::from(c.kind) {
            FORGET => cordial_esp_platform::privacy::changes(
                &mut Privacy,
                bonds::address(address(c.peer)),
                None,
            ),
            IMPORT => cordial_esp_platform::privacy::changes(
                &mut Privacy,
                bonds::address(address(c.peer)),
                Some(&c.data[..usize::from(c.length)]),
            ),
            _ => false,
        }
    }
}
impl Host {
    #[inline(never)]
    fn bond_command(c: &Command) {
        let mut data = [0u8; 145];
        let import = u32::from(c.kind) == IMPORT;
        let status = if import {
            cordial_esp_platform::privacy::import(&mut Privacy, &c.data[..usize::from(c.length)])
        } else {
            let mut status = bonds::with(|b| {
                bonds::status(b.export(bonds::address(address(c.peer)), &mut data))
            });
            if status == 0 && !inventory(None) {
                status = sys::BLE_HS_ESTORE_FAIL as i32;
            }
            status
        };
        emit(Event {
            request: c.request,
            code: radio::bond_error(status) as u8,
            data: data.as_ptr(),
            length: if status == 0 && !import { 145 } else { 0 },
            ..event(BOND_RESULT)
        });
    }
    #[inline(never)]
    fn command(&mut self, c: &Command) {
        let index = self.by_token(c.token);
        if !self.synced && u32::from(c.kind) != FORGET {
            match u32::from(c.kind) {
                CONNECT => emit(Event {
                    token: c.token,
                    code: Error::Radio as u8,
                    ..event(DISCONNECTED)
                }),
                IMPORT | EXPORT => bond_complete(c, sys::BLE_HS_ENOTSYNCED as i32),
                _ if c.request != 0 => complete(c.request, sys::BLE_HS_ENOTSYNCED as i32, false),
                _ => {}
            }
            return;
        }
        match u32::from(c.kind) {
            RECONNECT => {
                if usize::from(c.length) / 8 > self.reconnect.len() || !c.length.is_multiple_of(8) {
                    return;
                }
                self.reconnect_count = usize::from(c.length) / 8;
                self.retry_interval = 0;
                if self.reconnect_count == 0 {
                    self.clear_retry();
                }
                for (i, bytes) in c.data[..usize::from(c.length)]
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .enumerate()
                {
                    self.reconnect[i] = address(Peer {
                        address: bytes[..6].try_into().unwrap(),
                        random: bytes[6],
                    });
                    self.reconnect_fast[i] = bytes[7] != 0;
                }
                self.auto_dirty = true;
                self.auto_consumed = false;
                return;
            }
            ACCEPT => {
                if self.incoming.attempt == 0 || self.incoming.attempt != c.number {
                    if c.token != 0 {
                        emit(Event {
                            token: c.token,
                            code: Error::Connection as u8,
                            ..event(DISCONNECTED)
                        });
                    }
                    return;
                }
                let handle = self.incoming.handle;
                self.incoming.attempt = 0;
                self.incoming_timeout.stop();
                if c.token == 0 {
                    self.reject_incoming();
                    return;
                }
                let Some(i) = index.or_else(|| self.links.iter().position(|l| l.token == 0)) else {
                    self.reject_incoming();
                    emit(Event {
                        token: c.token,
                        code: Error::Capacity as u8,
                        ..event(DISCONNECTED)
                    });
                    return;
                };
                self.incoming.handle = NONE;
                self.links[i] = Link {
                    token: c.token,
                    connection: handle,
                    create_interval: self.auto_interval,
                    fast: self.incoming.fast,
                    mtu: 23,
                    ..Default::default()
                };
                self.connected(i);
                return;
            }
            SCAN => {
                self.scan_id = if c.enabled != 0 { c.scan } else { 0 };
                return;
            }
            CONNECT => {
                let pairing = self.links.iter().any(|l| l.token != 0 && l.pairing);
                let slot = index.or_else(|| self.links.iter().position(|l| l.token == 0));
                if slot.is_none() || c.pairing != 0 && pairing {
                    emit(Event {
                        token: c.token,
                        code: Error::Capacity as u8,
                        ..event(DISCONNECTED)
                    });
                    return;
                }
                self.links[slot.unwrap()] = Link {
                    token: c.token,
                    connection: NONE,
                    peer: c.peer,
                    pairing: c.pairing != 0,
                    fast: c.fast != 0,
                    mtu: 23,
                    ..Default::default()
                };
                return;
            }
            PROMOTE => {
                if let Some(i) = index {
                    self.links[i].pairing = false;
                }
                return;
            }
            _ => {}
        }
        let Some(i) = index.filter(|&i| !self.links[i].closing) else {
            if c.request != 0 {
                complete(c.request, sys::BLE_HS_ENOTCONN as i32, false);
            }
            return;
        };
        match u32::from(c.kind) {
            ADOPT => {
                self.links[i].adopted = true;
                return;
            }
            DISCONNECT => {
                self.fail(i, Error::Ok);
                return;
            }
            REPLY => {
                let l = &self.links[i];
                if c.accept == 0 || !l.pairing || l.adopted {
                    self.fail(i, Error::Auth);
                    return;
                }
                let mut io = sys::ble_sm_io {
                    action: l.prompt,
                    ..Default::default()
                };
                match (u32::from(l.prompt), u32::from(c.method)) {
                    (sys::BLE_SM_IOACT_INPUT, ENTER) => io.__bindgen_anon_1.passkey = c.number,
                    (sys::BLE_SM_IOACT_NUMCMP, CONFIRM) => io.__bindgen_anon_1.numcmp_accept = 1,
                    (sys::BLE_SM_IOACT_DISP, DISPLAY) => return,
                    _ => {
                        self.fail(i, Error::Auth);
                        return;
                    }
                }
                self.queue_security(SecurityAction::Reply {
                    token: l.token,
                    handle: l.connection,
                    io,
                    prompt: None,
                });
                return;
            }
            _ => {}
        }
        let l = &mut self.links[i];
        if c.request != 0 && c.revision != fence(c.token, |f| f.observed) {
            complete(c.request, sys::BLE_HS_ENOTCONN as i32, false);
            return;
        }
        let arg = c.request as usize as *mut c_void;
        let status = match u32::from(c.kind) {
            SERVICES => unsafe {
                sys::ble_gattc_disc_all_svcs(l.connection, Some(service_callback), arg)
            },
            INCLUDES => {
                l.read.request = c.request;
                let uuid = sys::ble_uuid16_t {
                    u: sys::ble_uuid_t { type_: 16 },
                    value: 0x2802,
                };
                let status = unsafe {
                    sys::ble_gattc_read_by_uuid(
                        l.connection,
                        c.start,
                        c.end,
                        &uuid.u,
                        Some(include_callback),
                        arg,
                    )
                };
                if status != 0 {
                    l.read.request = 0;
                }
                status
            }
            CHARACTERISTICS => unsafe {
                sys::ble_gattc_disc_all_chrs(
                    l.connection,
                    c.start,
                    c.end,
                    Some(characteristic_callback),
                    arg,
                )
            },
            DESCRIPTORS => unsafe {
                sys::ble_gattc_disc_all_dscs(
                    l.connection,
                    c.start.wrapping_sub(1),
                    c.end,
                    Some(descriptor_callback),
                    arg,
                )
            },
            READ => {
                l.read.start(c.request);
                let status = unsafe {
                    sys::ble_gattc_read_long(l.connection, c.handle, 0, Some(read_callback), arg)
                };
                if status != 0 {
                    l.read.request = 0;
                }
                status
            }
            READ_UUID => {
                let uuid = sys::ble_uuid16_t {
                    u: sys::ble_uuid_t { type_: 16 },
                    value: c.number as u16,
                };
                l.read.start(c.request);
                let status = unsafe {
                    sys::ble_gattc_read_by_uuid(
                        l.connection,
                        1,
                        0xffff,
                        &uuid.u,
                        Some(uuid_callback),
                        arg,
                    )
                };
                if status != 0 {
                    l.read.request = 0;
                    complete(c.request, status, true);
                }
                return;
            }
            SUBSCRIBE => {
                let value = [if c.enabled != 0 { 2u8 } else { 1 }, 0];
                unsafe {
                    sys::ble_gattc_write_flat(
                        l.connection,
                        c.start,
                        value.as_ptr().cast(),
                        2,
                        Some(write_callback),
                        arg,
                    )
                }
            }
            WRITE => {
                if c.response != 0 && c.length > l.mtu - 3 {
                    l.write_long(c, arg)
                } else if c.response != 0 {
                    unsafe {
                        sys::ble_gattc_write_flat(
                            l.connection,
                            c.handle,
                            c.data.as_ptr().cast(),
                            c.length,
                            Some(write_callback),
                            arg,
                        )
                    }
                } else {
                    let status = unsafe {
                        sys::ble_gattc_write_no_rsp_flat(
                            l.connection,
                            c.handle,
                            c.data.as_ptr().cast(),
                            c.length,
                        )
                    };
                    complete(c.request, status, false);
                    return;
                }
            }
            _ => sys::BLE_HS_ENOTSUP as i32,
        };
        if status != 0 {
            complete(c.request, status, false);
        }
    }
}

impl Link {
    fn write_long(&mut self, c: &Command, arg: *mut c_void) -> i32 {
        if self.long_write.is_some() {
            return sys::BLE_HS_EBUSY as i32;
        }
        let buffer = unsafe { sys::ble_hs_mbuf_from_flat(c.data.as_ptr().cast(), c.length) };
        if buffer.is_null() {
            return sys::BLE_HS_ENOMEM as i32;
        }
        let status = unsafe {
            sys::ble_gattc_write_long(
                self.connection,
                c.handle,
                0,
                buffer,
                Some(long_write_callback),
                arg,
            )
        };
        if status == 0 {
            self.long_write = Some(LongWrite {
                request: c.request,
                revision: c.revision,
                phase: LongWritePhase::Preparing,
            });
        }
        status
    }
}
unsafe extern "C" fn process_commands(_: *mut sys::ble_npl_event) {
    COMMAND_BUFFER.with_borrow_mut(process_queued_commands);
}
#[inline(never)]
fn process_queued_commands(c: &mut Command) {
    let reset = native::take_reset_request();
    let mut refused = !native::discarding_commands() && with_host(Host::reconcile);
    let queue = COMMANDS.load(Ordering::Acquire);
    let mut waiting = false;
    while unsafe { idf::xQueuePeek(queue, (c as *mut Command).cast(), 0) } == 1 {
        if native::discards_command(c.kind) {
            unsafe { idf::xQueueReceive(queue, (c as *mut Command).cast(), 0) };
            if matches!(u32::from(c.kind), IMPORT | EXPORT | FORGET) {
                bond_complete(c, sys::BLE_HS_ENOTSYNCED as i32);
            }
            continue;
        }
        let status = with_host(|h| {
            if h.synced && h.changes_privacy(c) {
                if h.auto_active {
                    let status = h.cancel_auto();
                    if status == 0 {
                        waiting = true;
                    }
                    status
                } else if conn_active() {
                    sys::BLE_HS_EBUSY as i32
                } else {
                    0
                }
            } else {
                0
            }
        });
        if waiting {
            break;
        }
        unsafe { idf::xQueueReceive(queue, (c as *mut Command).cast(), 0) };
        if status != 0 {
            bond_complete(c, status);
        } else {
            if matches!(u32::from(c.kind), IMPORT | EXPORT) && with_host(|h| h.synced) {
                Host::bond_command(c);
            } else if u32::from(c.kind) == FORGET {
                let status = cordial_esp_platform::privacy::forget(
                    &mut Privacy,
                    bonds::address(address(c.peer)),
                );
                bond_complete(c, status);
            } else {
                with_host(|h| h.command(c));
            }
        }
    }
    if reset {
        if native::discarding_commands() {
            with_host(Host::reset_radio);
        }
        return;
    }
    if native::discarding_commands() {
        return;
    }
    with_host(|h| {
        if !waiting {
            refused |= h.resume();
        }
        h.update_wake(refused);
        // HCI can install an ACL before GAP finishes feature exchange.
        if h.synced
            && !h.create_timeout.active()
            && conn_active()
            && (h.auto_active || h.started().is_some())
        {
            h.create_timeout.reset(ticks(1000));
        }
    });
}

unsafe extern "C" fn wake(_: *mut sys::ble_npl_event) {
    schedule();
}
unsafe extern "C" fn incoming_expired(_: *mut sys::ble_npl_event) {
    with_host(|h| {
        if h.incoming.attempt != 0 && radio::due(now(), h.incoming.deadline) {
            h.reject_incoming();
        }
    });
}
unsafe extern "C" fn retry_expired(_: *mut sys::ble_npl_event) {
    with_host(|h| {
        // A callback already queued by the timer may belong to an old deadline.
        if h.retry_pending && radio::due(now(), h.retry_deadline) {
            h.wake_retry();
        }
    });
}
unsafe extern "C" fn lengthening_expired(_: *mut sys::ble_npl_event) {
    with_host(|h| {
        if radio::due(now(), h.lengthening_deadline)
            && let Some(i) = h.links.iter().position(|l| l.settling != Settling::Idle)
        {
            h.finish_lengthening(i);
            schedule();
        }
    });
}
unsafe extern "C" fn create_expired(_: *mut sys::ble_npl_event) {
    if conn_active() {
        with_host(|h| {
            h.create_timeout.reset(ticks(1000));
        });
    } else {
        schedule();
    }
}
unsafe extern "C" fn synced() {
    let ready = unsafe { sys::ble_hs_util_ensure_addr(0) } == 0 && inventory(None);
    with_host(|h| h.synced = ready);
    emit(Event {
        code: if ready { 0 } else { Error::Storage as u8 },
        ..event(if ready { READY } else { FAILED })
    });
}
unsafe extern "C" fn reset(_: i32) {
    native::invalidate_sync();
    with_host(|h| {
        h.synced = false;
        h.security.fill_with(|| None);
        h.closes.fill_with(|| None);
        h.scan_id = 0;
        h.running_scan = 0;
        h.scan_unresolved = false;
        h.reconnect_count = 0;
        h.auto_active = false;
        h.auto_cancel = false;
        h.auto_dirty = false;
        h.auto_consumed = false;
        h.incoming.attempt = 0;
        h.incoming.handle = NONE;
        h.incoming_timeout.stop();
        h.lengthening.stop();
        h.create_timeout.stop();
        h.create_waiting = false;
        h.update_wake(false);
        h.clear_retry();
        bonds::with_mut(|b| b.clear());
        let stored = inventory(None);
        let code = if stored { Error::Radio } else { Error::Storage } as u8;
        // NimBLE reports established disconnects before reset_cb. Retire
        // remaining initiations before publishing Restarting.
        for i in 0..CONNECTIONS {
            if h.links[i].token != 0 {
                h.retire(i, code);
            }
        }
        emit(Event {
            code,
            ..event(if stored { RESTARTING } else { FAILED })
        });
        schedule();
    });
}
unsafe extern "C" fn generate_key(kind: u8, key: *mut sys::ble_store_gen_key, _: u16) -> i32 {
    if u32::from(kind) != sys::BLE_STORE_GEN_KEY_IRK {
        return sys::BLE_HS_ENOTSUP as i32;
    }
    unsafe { (*key).__bindgen_anon_1.irk = *IRK.get().unwrap() };
    0
}
unsafe extern "C" fn store_status(_: *mut sys::ble_store_status_event, _: *mut c_void) -> i32 {
    sys::BLE_HS_ENOMEM as i32
}
unsafe extern "C" fn run(_: *mut c_void) {
    // The host state is constructed on the application task and transferred
    // once. Only this task accesses it through HOST afterward.
    let host = STARTING.swap(ptr::null_mut(), Ordering::AcqRel);
    HOST.with_borrow_mut(|h| *h = Some(unsafe { Box::from_raw(host) }));
    unsafe {
        sys::nimble_port_run();
        sys::nimble_port_freertos_deinit();
    }
}
static STARTING: AtomicPtr<Host> = AtomicPtr::new(ptr::null_mut());
pub fn identity(irk: &[u8; 16]) {
    let mut bytes = *irk;
    bytes.reverse();
    assert!(IRK.set(bytes).is_ok());
}
pub fn bond_capacity() -> u32 {
    BOND_CAPACITY as u32
}
pub fn start(callback: Option<unsafe extern "C" fn(*const Event)>) -> i32 {
    let Some(callback) = callback else {
        return Error::Radio as i32;
    };
    if EMIT.set(callback).is_err() {
        return Error::Radio as i32;
    }
    let queue = unsafe { idf::xQueueGenericCreate(8, size_of::<Command>() as u32, 0) };
    if queue.is_null() {
        return Error::Capacity as i32;
    }
    COMMANDS.store(queue, Ordering::Release);
    if unsafe { sys::nimble_port_init() } != 0 {
        return Error::Radio as i32;
    }
    unsafe {
        sys::ble_svc_gap_init();
    }
    if unsafe { sys::ble_svc_gap_device_name_set(c"Cordial".as_ptr()) } != 0 {
        return Error::Radio as i32;
    }
    let event = Box::leak(Box::<sys::ble_npl_event>::default());
    unsafe {
        (*sys::npl_freertos_funcs_get())
            .p_ble_npl_event_init
            .unwrap()(event, Some(process_commands), ptr::null_mut());
    }
    COMMAND_EVENT.store(event, Ordering::Release);
    let host = Host::new();
    let Ok(host) = host else {
        return Error::Radio as i32;
    };
    STARTING.store(Box::into_raw(Box::new(host)), Ordering::Release);
    unsafe {
        let config = ptr::addr_of_mut!(sys::ble_hs_cfg);
        (*config).sync_cb = Some(synced);
        (*config).reset_cb = Some(reset);
        (*config).store_status_cb = Some(store_status);
        (*config).sm_io_cap = sys::BLE_HS_IO_KEYBOARD_DISPLAY as u8;
        (*config).set_sm_bonding(1);
        (*config).set_sm_sc(1);
        (*config).sm_our_key_dist =
            (sys::BLE_SM_PAIR_KEY_DIST_ENC | sys::BLE_SM_PAIR_KEY_DIST_ID) as u8;
        (*config).sm_their_key_dist = (*config).sm_our_key_dist;
        sys::ble_store_config_init();
        (*config).store_gen_key_cb = Some(generate_key);
        (*config).store_read_cb = Some(bonds::cordial_bonds_read);
        (*config).store_write_cb = Some(bonds::cordial_bonds_write);
        (*config).store_delete_cb = Some(bonds::cordial_bonds_delete);
        sys::ble_att_set_preferred_mtu(517);
        sys::nimble_port_freertos_init(Some(run));
    }
    0
}
pub(crate) fn submit(command: &Command) -> i32 {
    if usize::from(command.length) > command.data.len() {
        return Error::ReportSize as i32;
    }
    let queue = COMMANDS.load(Ordering::Acquire);
    if queue.is_null()
        || unsafe { idf::xQueueGenericSend(queue, (command as *const Command).cast(), 0, 0) } != 1
    {
        return Error::Capacity as i32;
    }
    schedule();
    0
}
// The bond commits before promotion. Wait for space so admission cannot
// overtake the handoff. Callback backpressure is bounded by the event owner.
pub fn promote(token: u32) {
    let command = Command {
        kind: PROMOTE as u8,
        token,
        ..Default::default()
    };
    unsafe {
        idf::xQueueGenericSend(
            COMMANDS.load(Ordering::Acquire),
            (&command as *const Command).cast(),
            u32::MAX,
            0,
        );
    }
    schedule();
}

#[cfg(all(test, not(target_os = "espidf")))]
#[path = "../../../adapters/esp-platform/tests/support/nimble_cases.rs"]
pub(crate) mod tests;
