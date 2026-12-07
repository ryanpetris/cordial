//! Transport, storage, and run-loop services shared by the radio owners.
use crate::{storage::Storage, sys, transport::Io};
use cordial_core::{model::errors::ErrorCode as Error, storage::RecordStore};
use core::ffi::{c_int, c_void};
use embassy_sync::{blocking_mutex::raw::NoopRawMutex, signal::Signal};

pub struct Runtime<S: 'static> {
    pub(crate) storage: &'static Storage<S>,
    io: &'static Io,
    pub(crate) now: fn() -> u64,
    fatal: fn() -> !,
    pub(crate) wake: Signal<NoopRawMutex, ()>,
}
impl<S: RecordStore> Runtime<S> {
    pub fn new(
        storage: &'static Storage<S>,
        io: &'static Io,
        now: fn() -> u64,
        fatal: fn() -> !,
    ) -> Self {
        Self {
            storage,
            io,
            now,
            fatal,
            wake: Signal::new(),
        }
    }
    /// # Safety
    /// Call once on BTstack's sole task. The runtime and chipset live for the boot.
    pub(crate) unsafe fn initialize(
        &'static self,
        chipset: Option<&'static sys::btstack_chipset_t>,
    ) {
        let callbacks = Callbacks {
            context: core::ptr::from_ref(self).cast_mut().cast(),
            time_ms: Some(Self::time),
            wake: Some(Self::wake),
            can_send: Some(Self::can_send),
            send: Some(Self::send),
            fatal: Some(Self::fatal),
        };
        // The runtime copies callbacks and retains the storage and chipset pointers.
        unsafe {
            initialize(
                callbacks,
                core::ptr::from_ref(&Storage::<S>::API).cast(),
                self.storage.context(),
                chipset.map_or(core::ptr::null(), |c| core::ptr::from_ref(c).cast()),
            );
        }
    }
    pub async fn changed(&self) {
        embassy_futures::select::select(self.wake.wait(), self.io.wait()).await;
    }
    pub(crate) fn poll(
        &self,
        mut receiving: impl FnMut(&crate::transport::Packet),
        mut transferred: impl FnMut(),
        mut dispatched: impl FnMut(),
        mut failed: impl FnMut(Error),
    ) {
        if self.io.take_failure() {
            failed(Error::RadioUnavailable);
        }
        if let Some(ok) = self.io.take_completion() {
            if ok {
                // BTstack can submit another packet from the sent callback.
                transferred();
                unsafe {
                    sent();
                }
                dispatched();
            } else {
                failed(Error::RadioUnavailable);
            }
        }
        while let Some(mut packet) = self.io.receive() {
            receiving(&packet);
            // Packet reserves BTstack's writable event prefix before its payload.
            unsafe {
                receive(packet.kind, packet.incoming_ptr(), packet.len);
            }
            dispatched();
        }
        unsafe {
            poll();
        }
        dispatched();
    }
    pub fn timeout_ms(&self) -> u32 {
        match unsafe { timeout() } {
            n if n < 0 => 1000,
            n => (n as u32).min(1000),
        }
    }
    unsafe extern "C" fn time(context: *mut c_void) -> u32 {
        (unsafe { &*context.cast::<Self>() }.now)() as u32
    }
    unsafe extern "C" fn wake(context: *mut c_void) {
        unsafe { &*context.cast::<Self>() }.wake.signal(());
    }
    unsafe extern "C" fn can_send(context: *mut c_void) -> c_int {
        i32::from(unsafe { &*context.cast::<Self>() }.io.can_send())
    }
    unsafe extern "C" fn send(
        context: *mut c_void,
        kind: u8,
        data: *const u8,
        length: u16,
    ) -> c_int {
        let state = unsafe { &*context.cast::<Self>() };
        let bytes = unsafe { core::slice::from_raw_parts(data, length.into()) };
        if state.io.send(kind, bytes) {
            crate::native::command_queued(kind, bytes);
            0
        } else {
            -1
        }
    }
    unsafe extern "C" fn fatal(context: *mut c_void) {
        (unsafe { &*context.cast::<Self>() }.fatal)()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Callbacks {
    pub context: *mut c_void,
    pub time_ms: Option<unsafe extern "C" fn(*mut c_void) -> u32>,
    pub wake: Option<unsafe extern "C" fn(*mut c_void)>,
    pub can_send: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    pub send: Option<unsafe extern "C" fn(*mut c_void, u8, *const u8, u16) -> c_int>,
    pub fatal: Option<unsafe extern "C" fn(*mut c_void)>,
}
const _: () =
    assert!(core::mem::size_of::<Callbacks>() == 6 * core::mem::size_of::<*const c_void>());
// The sole BTstack task owns the callbacks and transport handler for the boot.
static mut CALLBACKS: Callbacks = Callbacks {
    context: core::ptr::null_mut(),
    time_ms: None,
    wake: None,
    can_send: None,
    send: None,
    fatal: None,
};
static mut PACKET_HANDLER: Option<unsafe extern "C" fn(u8, *mut u8, u16)> = None;

unsafe extern "C" fn now() -> u32 {
    let callbacks = unsafe { CALLBACKS };
    unsafe { callbacks.time_ms.unwrap()(callbacks.context) }
}
unsafe extern "C" fn wake() {
    let callbacks = unsafe { CALLBACKS };
    unsafe {
        callbacks.wake.unwrap()(callbacks.context);
    }
}
unsafe extern "C" fn set_timer(timer: *mut sys::btstack_timer_source_t, timeout: u32) {
    unsafe {
        (*timer).timeout = now().wrapping_add(timeout).wrapping_add(1);
    }
}
unsafe extern "C" fn enqueue(registration: *mut sys::btstack_context_callback_registration_t) {
    unsafe {
        sys::btstack_run_loop_base_add_callback(registration);
        wake();
    }
}
static RUN_LOOP: sys::btstack_run_loop_t = sys::btstack_run_loop_t {
    init: Some(sys::btstack_run_loop_base_init),
    add_data_source: Some(sys::btstack_run_loop_base_add_data_source),
    remove_data_source: Some(sys::btstack_run_loop_base_remove_data_source),
    enable_data_source_callbacks: Some(sys::btstack_run_loop_base_enable_data_source_callbacks),
    disable_data_source_callbacks: Some(sys::btstack_run_loop_base_disable_data_source_callbacks),
    set_timer: Some(set_timer),
    add_timer: Some(sys::btstack_run_loop_base_add_timer),
    remove_timer: Some(sys::btstack_run_loop_base_remove_timer),
    execute: None,
    dump_timer: Some(sys::btstack_run_loop_base_dump_timer),
    get_time_ms: Some(now),
    poll_data_sources_from_irq: Some(wake),
    execute_on_main_thread: Some(enqueue),
    trigger_exit: Some(wake),
};
unsafe extern "C" fn transport_init(_: *const c_void) {}
unsafe extern "C" fn transport_open() -> c_int {
    0
}
unsafe extern "C" fn transport_handler(handler: Option<unsafe extern "C" fn(u8, *mut u8, u16)>) {
    unsafe {
        PACKET_HANDLER = handler;
    }
}
unsafe extern "C" fn can_send(kind: u8) -> c_int {
    let callbacks = unsafe { CALLBACKS };
    c_int::from(
        matches!(
            u32::from(kind),
            sys::HCI_COMMAND_DATA_PACKET | sys::HCI_ACL_DATA_PACKET
        ) && unsafe { callbacks.can_send.unwrap()(callbacks.context) } != 0,
    )
}
unsafe extern "C" fn send(kind: u8, data: *mut u8, size: c_int) -> c_int {
    if !(0..=crate::transport::PACKET_BYTES as c_int).contains(&size) {
        return -1;
    }
    let callbacks = unsafe { CALLBACKS };
    unsafe { callbacks.send.unwrap()(callbacks.context, kind, data, size as u16) }
}
// The promoted table and its name occupy immutable static storage.
const TRANSPORT: &sys::hci_transport_t = &sys::hci_transport_t {
    name: c"Cordial".as_ptr(),
    init: Some(transport_init),
    open: Some(transport_open),
    close: Some(transport_open),
    register_packet_handler: Some(transport_handler),
    can_send_packet_now: Some(can_send),
    send_packet: Some(send),
    set_baudrate: None,
    reset_link: None,
    set_sco_config: None,
};

/// # Safety
/// Call on the sole BTstack task. Callback contexts, storage, and chipset outlive BTstack.
pub(crate) unsafe fn initialize(
    callbacks: Callbacks,
    tlv: *const sys::btstack_tlv_t,
    storage: *mut c_void,
    chipset: *const sys::btstack_chipset_t,
) {
    unsafe {
        CALLBACKS = callbacks;
        sys::btstack_memory_init();
        sys::btstack_run_loop_init(&RUN_LOOP);
        sys::hci_init(TRANSPORT, core::ptr::null());
        if !chipset.is_null() {
            sys::hci_set_chipset(chipset);
        }
        sys::btstack_tlv_set_instance(tlv, storage);
        #[cfg(feature = "classic")]
        sys::hci_set_link_key_db(&crate::bond_db::LINK_KEY_DB);
    }
    crate::bond_db::clear();
}
/// # Safety
/// Call on the initialized BTstack task.
pub(crate) unsafe fn poll() {
    unsafe {
        sys::btstack_run_loop_base_poll_data_sources();
        sys::btstack_run_loop_base_execute_callbacks();
        sys::btstack_run_loop_base_process_timers(now());
    }
}
/// # Safety
/// Call on the initialized BTstack task.
pub(crate) unsafe fn timeout() -> i32 {
    unsafe { sys::btstack_run_loop_base_get_time_until_timeout(now()) }
}
/// # Safety
/// Call on the initialized BTstack task with a writable packet and its incoming headroom.
pub(crate) unsafe fn receive(kind: u8, data: *mut u8, size: u16) {
    unsafe {
        PACKET_HANDLER.unwrap()(kind, data, size);
    }
}
/// # Safety
/// Call on the initialized BTstack task after the transport completes a packet.
pub(crate) unsafe fn sent() {
    let mut event = [sys::HCI_EVENT_TRANSPORT_PACKET_SENT as u8, 0];
    unsafe {
        receive(
            sys::HCI_EVENT_PACKET as u8,
            event.as_mut_ptr(),
            event.len() as u16,
        );
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn btstack_assert_failed(_file: *const core::ffi::c_char, _line: u16) -> ! {
    let callbacks = unsafe { CALLBACKS };
    unsafe {
        callbacks.fatal.unwrap()(callbacks.context);
    }
    loop {
        core::hint::spin_loop();
    }
}
const _: unsafe extern "C" fn(*const core::ffi::c_char, u16) -> ! = sys::btstack_assert_failed;

#[cfg(test)]
mod tests;
