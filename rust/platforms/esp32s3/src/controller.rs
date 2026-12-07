//! Public ESP-IDF VHCI boundary. Controller callbacks own their bytes before
//! returning, and all BTstack processing stays on the application owner task.
use cordial_btstack::transport::{Io, PACKET_BYTES, Packet};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex as Raw},
    signal::Signal,
    zerocopy_channel::{Channel, Receiver, Sender},
};
use esp_idf_sys as sys;
use std::{
    cell::RefCell,
    ffi::c_void,
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicPtr, Ordering},
    },
};

static IO: OnceLock<&'static Io> = OnceLock::new();
// Ordinary HID input never allocates. Capacity failure is explicit; it cannot
// silently discard controller lifecycle events.
static mut PACKETS: [Packet; 8] = [const { Packet::empty() }; 8];
static INBOUND: Mutex<Raw, RefCell<Option<Sender<'static, Raw, Packet>>>> =
    Mutex::new(RefCell::new(None));
static RECEIVE: Signal<Raw, Receiver<'static, Raw, Packet>> = Signal::new();

unsafe extern "C" fn sent() {
    IO.get().unwrap().finish_outbound(true);
}
unsafe extern "C" fn received(data: *mut u8, len: u16) -> i32 {
    let io = *IO.get().unwrap();
    if data.is_null() || len < 3 || usize::from(len) > PACKET_BYTES + 1 {
        io.fail();
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, usize::from(len)) };
    let valid = match bytes[0] {
        4 => usize::from(bytes[2]) + 3 == bytes.len(),
        2 if bytes.len() >= 5 => {
            usize::from(u16::from_le_bytes([bytes[3], bytes[4]])) + 5 == bytes.len()
        }
        _ => false,
    };
    if !valid {
        io.fail();
        return -1;
    }
    let advertising =
        bytes[0] == 4 && bytes.get(1) == Some(&0x3e) && matches!(bytes.get(3), Some(0x02 | 0x0d));
    let queued = INBOUND.lock(|sender| {
        let mut sender = sender.borrow_mut();
        let sender = sender.as_mut().unwrap();
        let Some(packet) = sender.try_send() else {
            return false;
        };
        packet.kind = bytes[0];
        packet.len = (bytes.len() - 1) as u16;
        packet.data_mut().copy_from_slice(&bytes[1..]);
        sender.send_done();
        true
    });
    if !queued {
        // Discovery updates are optional; do not sacrifice active input links
        // for an advertising burst. Mandatory packet loss remains terminal.
        if advertising {
            return 0;
        }
        io.fail();
        return -1;
    }
    0
}

pub fn initialize(io: &'static Io) -> Result<(), sys::esp_err_t> {
    IO.set(io).map_err(|_| sys::ESP_ERR_INVALID_STATE)?;
    // IO's one-time initialization guards the sole mutable borrow of these
    // static slots. The callback fills a slot in place on its small native stack.
    let packets = unsafe { &mut *std::ptr::addr_of_mut!(PACKETS) };
    let channel = Box::leak(Box::new(Channel::<Raw, Packet>::new(packets)));
    let (sender, receiver) = channel.split();
    INBOUND.lock(|slot| *slot.borrow_mut() = Some(sender));
    RECEIVE.signal(receiver);
    let error = start();
    if error == sys::ESP_OK {
        Ok(())
    } else {
        Err(error)
    }
}

pub async fn run(io: &'static Io) -> ! {
    let incoming = async {
        let mut receiver = RECEIVE.wait().await;
        loop {
            let value = receiver.receive().await;
            let mut packet = Packet::empty();
            packet.kind = value.kind;
            packet.len = value.len;
            packet.data_mut().copy_from_slice(value.data());
            io.received(packet).await;
            receiver.receive_done();
        }
    };
    let outgoing = async {
        loop {
            let packet = io.next_outbound().await;
            let mut bytes = [0; PACKET_BYTES + 1];
            bytes[0] = packet.kind;
            let length = usize::from(packet.len) + 1;
            bytes[1..length].copy_from_slice(packet.data());
            // Native submission copies the bytes. The worker reports buffer
            // release after the public controller call returns.
            if send(&bytes[..length]) != sys::ESP_OK {
                io.finish_outbound(false);
            }
        }
    };
    embassy_futures::join::join(incoming, outgoing).await;
    unreachable!()
}

#[repr(C)]
struct Outgoing {
    length: u16,
    bytes: [u8; 1024],
}
static OUTGOING: AtomicPtr<sys::QueueDefinition> = AtomicPtr::new(ptr::null_mut());
static SENDER: AtomicPtr<sys::tskTaskControlBlock> = AtomicPtr::new(ptr::null_mut());
unsafe extern "C" fn available() {
    unsafe {
        sys::xTaskGenericNotify(
            SENDER.load(Ordering::Acquire),
            0,
            0,
            sys::eNotifyAction_eIncrement,
            ptr::null_mut(),
        );
    }
}
unsafe extern "C" fn send_task(_: *mut c_void) {
    let mut packet = Outgoing {
        length: 0,
        bytes: [0; 1024],
    };
    loop {
        unsafe {
            sys::xQueueReceive(
                OUTGOING.load(Ordering::Acquire),
                ptr::addr_of_mut!(packet).cast(),
                u32::MAX,
            );
            while !sys::esp_vhci_host_check_send_available() {
                sys::ulTaskGenericNotifyTake(0, 1, u32::MAX);
            }
            // This public API can wait on a controller semaphore. Its native
            // task lets Embassy continue servicing USB and the BTstack owner.
            sys::esp_vhci_host_send_packet(packet.bytes.as_mut_ptr(), packet.length);
            sent();
        }
    }
}
fn send(bytes: &[u8]) -> i32 {
    let queue = OUTGOING.load(Ordering::Acquire);
    if queue.is_null() || bytes.len() > 1024 {
        return sys::ESP_ERR_INVALID_ARG;
    }
    let mut packet = Outgoing {
        length: bytes.len() as u16,
        bytes: [0; 1024],
    };
    packet.bytes[..bytes.len()].copy_from_slice(bytes);
    if unsafe { sys::xQueueGenericSend(queue, ptr::addr_of!(packet).cast(), 0, 0) } == 1 {
        sys::ESP_OK
    } else {
        sys::ESP_ERR_NO_MEM
    }
}
fn start() -> i32 {
    let queue = unsafe { sys::xQueueGenericCreate(1, std::mem::size_of::<Outgoing>() as u32, 0) };
    if queue.is_null() {
        return sys::ESP_ERR_NO_MEM;
    }
    OUTGOING.store(queue, Ordering::Release);
    let mut sender = ptr::null_mut();
    // xTaskCreate uses tskNO_AFFINITY, the SDK's signed maximum.
    if unsafe {
        sys::xTaskCreatePinnedToCore(
            Some(send_task),
            c"cordial_vhci".as_ptr(),
            4096,
            ptr::null_mut(),
            5,
            &mut sender,
            i32::MAX,
        )
    } != 1
    {
        OUTGOING.store(ptr::null_mut(), Ordering::Release);
        unsafe { sys::vQueueDelete(queue) };
        return sys::ESP_ERR_NO_MEM;
    }
    SENDER.store(sender, Ordering::Release);
    static CALLBACKS: sys::esp_vhci_host_callback_t = sys::esp_vhci_host_callback_t {
        notify_host_send_available: Some(available),
        notify_host_recv: Some(received),
    };
    let mut status = unsafe { sys::platform::cordial_esp_controller_init() };
    if status == 0 {
        status = unsafe { sys::esp_bt_controller_enable(sys::esp_bt_mode_t_ESP_BT_MODE_BLE) };
    }
    if status == 0 {
        status = unsafe { sys::esp_vhci_host_register_callback(&CALLBACKS) };
    }
    if status != 0 {
        unsafe {
            sys::vTaskDelete(sender);
            sys::vQueueDelete(queue);
        }
        SENDER.store(ptr::null_mut(), Ordering::Release);
        OUTGOING.store(ptr::null_mut(), Ordering::Release);
    }
    status
}
