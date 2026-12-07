use alloc::alloc::{alloc, dealloc};
use cordial_btstack::transport::{Io, PACKET_BYTES, Packet};
use core::{
    alloc::Layout,
    ffi::{c_int, c_void},
};
use embassy_rp::{
    Peri,
    gpio::Pin,
    pac,
    peripherals::{DMA_CH0, DMA_CH2, PIO0},
    pio::PioPin,
};

#[repr(C)]
struct Cyw43 {
    _private: [u8; 0],
}

// Match cyw43.h, cyw43_ll.h, cyw43_configport.h, and the SDK hardware headers.
unsafe extern "C" {
    static mut cyw43_state: Cyw43;
    static mut cyw43_poll: Option<unsafe extern "C" fn()>;
    static mut cyw43_sleep: u32;
    fn cyw43_init(state: *mut Cyw43);
    fn cyw43_gpio_set(state: *mut Cyw43, pin: c_int, value: bool) -> c_int;
    fn cyw43_bluetooth_hci_init() -> c_int;
    fn cyw43_bluetooth_hci_read(data: *mut u8, size: u32, len: *mut u32) -> c_int;
    fn cyw43_bluetooth_hci_write(data: *mut u8, size: usize) -> c_int;
    fn busy_wait_us_32(us: u32);
    fn busy_wait_us(us: u64);
    fn cordial_radio_cached_mac() -> *const [u8; 6];
    fn cordial_radio_reserve_resources(sys_hz: u32);
}

static mut FALLBACK_MAC: [u8; 6] = [0; 6];

// Driver calls are synchronous on one cooperative executor. No driver
// operation runs from an interrupt or the second core.
#[unsafe(no_mangle)]
extern "C" fn cyw43_thread_enter() {}
#[unsafe(no_mangle)]
extern "C" fn cyw43_thread_exit() {}
#[unsafe(no_mangle)]
extern "C" fn cyw43_thread_lock_check() {}
#[unsafe(no_mangle)]
extern "C" fn cyw43_post_poll_hook() {}
#[unsafe(no_mangle)]
extern "C" fn cyw43_schedule_internal_poll_dispatch(_poll: Option<unsafe extern "C" fn()>) {}
#[unsafe(no_mangle)]
extern "C" fn cyw43_bluetooth_hci_process() {}
#[unsafe(no_mangle)]
extern "C" fn cyw43_delay_us(us: u32) {
    unsafe { busy_wait_us_32(us) };
}
#[unsafe(no_mangle)]
extern "C" fn cyw43_delay_ms(ms: u32) {
    unsafe { busy_wait_us(u64::from(ms) * 1000) };
}
#[unsafe(no_mangle)]
extern "C" fn cyw43_await_background_or_timeout_us(us: u32) {
    unsafe { busy_wait_us_32(us) };
}
#[unsafe(no_mangle)]
unsafe extern "C" fn cyw43_hal_get_mac(_index: c_int, mac: *mut u8) {
    // The driver already caches the OTP address. Reading it requires no bus command.
    unsafe {
        mac.cast::<[u8; 6]>()
            .write(cordial_radio_cached_mac().read())
    };
}
#[unsafe(no_mangle)]
unsafe extern "C" fn cyw43_hal_generate_laa_mac(_index: c_int, mac: *mut u8) {
    unsafe { mac.cast::<[u8; 6]>().write(FALLBACK_MAC) };
}

// The radio firmware requires the WLAN transport, but the adapter has no IP
// interface. These callbacks provide the driver's no-IP port.
#[unsafe(no_mangle)]
extern "C" fn cyw43_cb_tcpip_init(_state: *mut Cyw43, _interface: c_int) {}
#[unsafe(no_mangle)]
extern "C" fn cyw43_cb_tcpip_deinit(_state: *mut Cyw43, _interface: c_int) {}
#[unsafe(no_mangle)]
extern "C" fn cyw43_cb_tcpip_set_link_up(_state: *mut Cyw43, _interface: c_int) {}
#[unsafe(no_mangle)]
extern "C" fn cyw43_cb_tcpip_set_link_down(_state: *mut Cyw43, _interface: c_int) {}
#[unsafe(no_mangle)]
extern "C" fn cyw43_cb_process_ethernet(
    _state: *mut c_void,
    _interface: c_int,
    _len: usize,
    _data: *const u8,
) {
}

// The SDK shared-bus downloader has temporary allocations. Keep them in the
// same Talc heap as Rust, storing the layout for its C free callback.
#[unsafe(no_mangle)]
unsafe extern "C" fn cordial_radio_alloc(size: usize) -> *mut u8 {
    let Some(total) = size.checked_add(4) else {
        return core::ptr::null_mut();
    };
    let Ok(layout) = Layout::from_size_align(total, 4) else {
        return core::ptr::null_mut();
    };
    let ptr = unsafe { alloc(layout) };
    if ptr.is_null() {
        return ptr;
    }
    unsafe {
        ptr.cast::<usize>().write(total);
        ptr.add(4)
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn cordial_radio_free(ptr: *mut u8) {
    if !ptr.is_null() {
        let base = unsafe { ptr.sub(4) };
        let size = unsafe { base.cast::<usize>().read() };
        unsafe {
            dealloc(base, Layout::from_size_align_unchecked(size, 4));
        }
    }
}

pub struct Control;
impl Control {
    pub async fn led(&mut self, pin: u8, value: bool) {
        // Synchronous calls cannot overlap on the single-core executor.
        unsafe {
            cyw43_gpio_set(&raw mut cyw43_state, pin.into(), value);
        }
    }
}

pub async fn init(
    spawner: embassy_executor::Spawner,
    _pio: Peri<'static, PIO0>,
    _dma: Peri<'static, DMA_CH0>,
    _spare_dma: Peri<'static, DMA_CH2>,
    _pins: (
        Peri<'static, impl Pin>,
        Peri<'static, impl PioPin>,
        Peri<'static, impl PioPin>,
        Peri<'static, impl Pin>,
    ),
    io: &'static Io,
    unique: [u8; 8],
) -> Option<(Control, [u8; 6])> {
    // The consumed tokens reserve these resources for the driver's lifetime.
    let mac = init_driver(crate::services::fallback_wifi_address(unique))?;
    spawner.spawn(transport_task(io).unwrap());
    Some((Control, mac))
}

fn init_driver(fallback: [u8; 6]) -> Option<[u8; 6]> {
    unsafe {
        FALLBACK_MAC = fallback;
        cordial_radio_reserve_resources(embassy_rp::clocks::clk_sys_freq());
        cyw43_init(&raw mut cyw43_state);
        if cyw43_bluetooth_hci_init() != 0 {
            return None;
        }
        Some(cordial_radio_cached_mac().read())
    }
}

fn poll_driver(last_sleep: &mut u32) {
    // Read the low word of the SDK's default microsecond timer.
    #[cfg(feature = "rp2040")]
    let now = pac::TIMER.timerawl().read();
    #[cfg(not(feature = "rp2040"))]
    let now = pac::TIMER0.timerawl().read();
    unsafe {
        if let Some(poll) = cyw43_poll {
            // Match the upstream port's 50 ms sleep countdown while servicing
            // the bus on every iteration of the radio task.
            if now.wrapping_sub(*last_sleep) >= 50_000 {
                cyw43_sleep = cyw43_sleep.saturating_sub(1);
                *last_sleep = now;
            }
            poll();
        }
    }
}

// CYW43 requires a four-byte header and word-aligned, padded transfers.
#[repr(align(4))]
struct Buffer([u8; (PACKET_BYTES + 4).next_multiple_of(4)]);

#[embassy_executor::task]
async fn transport_task(io: &'static Io) {
    use embassy_futures::select::{Either, select};
    use embassy_time::Timer;
    let mut buffer = Buffer([0; (PACKET_BYTES + 4).next_multiple_of(4)]);
    let mut last_sleep = 0;
    loop {
        if let Either::First(packet) = select(io.next_outbound(), Timer::after_millis(1)).await {
            buffer.0.fill(0);
            buffer.0[3] = packet.kind;
            let len = packet.data().len();
            buffer.0[4..4 + len].copy_from_slice(packet.data());
            let ok = unsafe { cyw43_bluetooth_hci_write(buffer.0.as_mut_ptr(), len + 4) } == 0;
            io.finish_outbound(ok);
            if !ok {
                io.fail();
                return;
            }
        }
        poll_driver(&mut last_sleep);
        // Drain the controller before waiting again. A timer between queued
        // packets would cap receive throughput at 1,000 packets per second.
        loop {
            let mut len = 0;
            let result = unsafe {
                cyw43_bluetooth_hci_read(buffer.0.as_mut_ptr(), buffer.0.len() as u32, &mut len)
            };
            if result != 0 || len != 0 && !(4..=PACKET_BYTES + 4).contains(&(len as usize)) {
                io.fail();
                return;
            }
            if len == 0 {
                break;
            }
            let mut packet = Packet::empty();
            packet.kind = buffer.0[3];
            packet.len = (len - 4) as u16;
            packet
                .data_mut()
                .copy_from_slice(&buffer.0[4..len as usize]);
            io.received(packet).await;
        }
    }
}
