#![allow(unused_variables, non_snake_case, clippy::all)]
use crate::{
    ble::{Command, Event},
    sdk::*,
};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    ffi::c_void,
};
#[derive(Clone, Copy, Default)]
pub struct Target {
    pub callback: ble_gap_event_fn,
    pub arg: *mut c_void,
}
#[derive(Clone, Copy, Default)]
pub struct Connection {
    pub desc: ble_gap_conn_desc,
    pub target: Target,
}
struct LongWrite {
    handle: u16,
    data: Vec<u8>,
    offset: usize,
    cb: ble_gatt_attr_fn,
    arg: *mut c_void,
}
#[derive(Default)]
pub struct State {
    pub now: u32,
    pub tick_divisor: u32,
    pub lock_held: bool,
    pub scan_target: Target,
    pub privacy_removes: Vec<(u8, [u8; 6])>,
    pub privacy_installs: Vec<ble_store_value_sec>,
    pub deletes: usize,
    pub remove_status: i32,
    pub install_status: i32,
    pub cleanup_status: i32,
    pub scan_starts: usize,
    pub scan_stops: usize,
    pub preempt_install: bool,
    pub on_install: Option<fn()>,
    pub mbuf_copies: usize,
    pub gatt_writes: Vec<(u16, u16, Vec<u8>)>,
    pub hash_read: Option<(u16, ble_gatt_attr_fn, *mut c_void)>,
    pub acl_packets: Vec<[u8; 11]>,
    acl_queue: VecDeque<[u8; 11]>,
    long_writes: HashMap<u16, LongWrite>,

    pub scheduled: bool,
    pub scanning: bool,
    pub resolving: bool,
    pub master: Option<Target>,
    pub cancelling: bool,
    pub connect_status: i32,
    pub cancel_status: i32,
    pub on_cancel: Option<fn()>,
    pub scan_status: i32,
    pub stop_status: i32,
    pub resolve_status: i32,
    pub whitelist_status: i32,
    pub terminate_status: i32,
    pub update_status: i32,
    pub timer_status: i32,
    pub security_status: i32,
    pub on_security: Option<fn(u16)>,
    pub on_reply: Option<fn(u16)>,
    pub in_security: bool,
    pub replies: usize,
    pub mtu_status: i32,
    pub connects: usize,
    pub cancels: usize,
    pub terminates: Vec<u16>,
    pub resets: Vec<i32>,
    pub intervals: Vec<u16>,
    pub updates: Vec<(u16, u16)>,
    pub whitelist: Vec<ble_addr_t>,
    pub connections: Vec<Connection>,
    pub queue: VecDeque<Box<Command>>,
    pub native_events: bool,
    pub timers: HashMap<usize, (bool, u32)>,
    timer_callbacks: HashMap<usize, ble_npl_event_fn>,
    pub events: Vec<(Event, Vec<u8>)>,
}
thread_local! { pub static STATE: RefCell<State> = RefCell::new(State::default()); }
pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with_borrow_mut(f)
}
pub unsafe extern "C" fn emit(e: *const Event) {
    if with(|s| s.native_events) {
        unsafe { crate::native::tests::receive_event(e) };
        return;
    }
    let event = unsafe { *e };
    let bytes = if event.length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(event.data, event.length.into()) }.to_vec()
    };
    with(|s| s.events.push((event, bytes)));
}
pub unsafe fn ble_att_set_preferred_mtu(mtu: u16) -> ::core::ffi::c_int {
    panic!("unexpected SDK call: ble_att_set_preferred_mtu")
}
pub unsafe fn ble_gap_conn_active() -> ::core::ffi::c_int {
    with(|s| i32::from(s.master.is_some()))
}
pub unsafe fn ble_gap_conn_cancel() -> ::core::ffi::c_int {
    if let Some(callback) = with(|s| s.on_cancel.take()) {
        callback();
    }
    with(|s| {
        s.cancels += 1;
        if s.master.is_none() {
            return 2;
        }
        if s.cancelling {
            return 0x20c;
        }
        if s.cancel_status == 0 {
            s.cancelling = true;
        }
        s.cancel_status
    })
}
pub unsafe fn ble_gap_conn_find(
    handle: u16,
    out_desc: *mut ble_gap_conn_desc,
) -> ::core::ffi::c_int {
    with(|s| {
        assert!(!s.lock_held);
        match s.connections.iter().find(|c| c.desc.conn_handle == handle) {
            Some(c) => {
                unsafe { *out_desc = c.desc };
                0
            }
            None => 5,
        }
    })
}
pub unsafe fn ble_gap_conn_find_by_addr(
    addr: *const ble_addr_t,
    out_desc: *mut ble_gap_conn_desc,
) -> ::core::ffi::c_int {
    let addr = unsafe { *addr };
    with(|s| {
        match s.connections.iter().find(|c| {
            c.desc.peer_id_addr.type_ == addr.type_ && c.desc.peer_id_addr.val == addr.val
        }) {
            Some(c) => {
                unsafe { *out_desc = c.desc };
                0
            }
            None => 5,
        }
    })
}
pub unsafe fn ble_gap_conn_foreach_handle(
    arg1: ble_gap_conn_foreach_handle_fn,
    arg2: *mut ::core::ffi::c_void,
) {
    let handles = with(|s| {
        assert!(s.lock_held);
        s.connections
            .iter()
            .map(|c| c.desc.conn_handle)
            .collect::<Vec<_>>()
    });
    for handle in handles {
        if unsafe { arg1.unwrap()(handle, arg2) } != 0 {
            break;
        }
    }
}
pub unsafe fn ble_gap_connect(
    own_addr_type: u8,
    peer_addr: *const ble_addr_t,
    duration_ms: i32,
    params: *const ble_gap_conn_params,
    cb: ble_gap_event_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    with(|s| {
        assert_eq!(own_addr_type, BLE_OWN_ADDR_PUBLIC as u8);
        assert!(!s.scanning);
        assert!(!cb_arg.is_null());
        let expected = if peer_addr.is_null() {
            assert_eq!(duration_ms, i32::MAX);
            crate::nimble::auto_gap
        } else {
            assert_eq!(duration_ms, 30_000);
            crate::nimble::gap
        };
        assert!(std::ptr::fn_addr_eq(
            cb.unwrap(),
            expected as unsafe extern "C" fn(_, _) -> _
        ));
        s.connects += 1;
        s.intervals.push(unsafe { (*params).itvl_min });
        if s.connect_status == 0 {
            assert!(s.master.is_none());
            s.master = Some(Target {
                callback: cb,
                arg: cb_arg,
            });
        }
        s.connect_status
    })
}
pub unsafe fn ble_gap_disc(
    own_addr_type: u8,
    duration_ms: i32,
    disc_params: *const ble_gap_disc_params,
    cb: ble_gap_event_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    with(|s| {
        s.scan_starts += 1;
        assert!(!s.resolving);
        assert_eq!(own_addr_type, BLE_OWN_ADDR_PUBLIC as u8);
        assert_eq!(duration_ms, i32::MAX);
        assert!(cb_arg.is_null());
        assert!(std::ptr::fn_addr_eq(
            cb.unwrap(),
            crate::nimble::gap as unsafe extern "C" fn(_, _) -> _
        ));
        let p = unsafe { &*disc_params };
        assert_eq!((p.itvl, p.window), (0x60, 0x30));
        assert_eq!(p._bitfield_1.get(0, 2), 0);
        assert_eq!(p._bitfield_1.get(2, 1), 1);
        if s.scan_status == 0 {
            s.scan_target = Target {
                callback: cb,
                arg: cb_arg,
            };
            s.scanning = true;
        }
        s.scan_status
    })
}
pub unsafe fn ble_gap_disc_active() -> ::core::ffi::c_int {
    with(|s| i32::from(s.scanning))
}
pub unsafe fn ble_gap_disc_cancel() -> ::core::ffi::c_int {
    with(|s| {
        s.scan_stops += 1;
        if s.stop_status == 0 {
            s.scanning = false;
        }
        s.stop_status
    })
}
pub unsafe fn ble_gap_security_initiate(conn_handle: u16) -> ::core::ffi::c_int {
    let (callback, status) = with(|s| {
        assert!(!s.in_security);
        s.in_security = true;
        (s.on_security, s.security_status)
    });
    if let Some(callback) = callback {
        callback(conn_handle);
    }
    with(|s| s.in_security = false);
    status
}
pub unsafe fn ble_gap_terminate(conn_handle: u16, hci_reason: u8) -> ::core::ffi::c_int {
    with(|s| {
        s.terminates.push(conn_handle);
        if s.connections
            .iter()
            .any(|c| c.desc.conn_handle == conn_handle)
        {
            s.terminate_status
        } else {
            BLE_HS_ENOTCONN as i32
        }
    })
}
pub unsafe fn ble_gap_update_params(
    conn_handle: u16,
    params: *const ble_gap_upd_params,
) -> ::core::ffi::c_int {
    with(|s| {
        s.updates.push((conn_handle, unsafe { (*params).itvl_min }));
        s.update_status
    })
}
pub unsafe fn ble_gap_wl_set(addrs: *const ble_addr_t, white_list_count: u8) -> ::core::ffi::c_int {
    with(|s| {
        s.whitelist =
            unsafe { std::slice::from_raw_parts(addrs, white_list_count.into()) }.to_vec();
        s.whitelist_status
    })
}
pub unsafe fn ble_gattc_disc_all_chrs(
    conn_handle: u16,
    start_handle: u16,
    end_handle: u16,
    cb: ble_gatt_chr_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    panic!("unexpected SDK call: ble_gattc_disc_all_chrs")
}
pub unsafe fn ble_gattc_disc_all_dscs(
    conn_handle: u16,
    start_handle: u16,
    end_handle: u16,
    cb: ble_gatt_dsc_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    panic!("unexpected SDK call: ble_gattc_disc_all_dscs")
}
pub unsafe fn ble_gattc_disc_all_svcs(
    conn_handle: u16,
    cb: ble_gatt_disc_svc_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    panic!("unexpected SDK call: ble_gattc_disc_all_svcs")
}
pub unsafe fn ble_gattc_exchange_mtu(
    conn_handle: u16,
    cb: ble_gatt_mtu_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    with(|s| s.mtu_status)
}
pub unsafe fn ble_gattc_read_by_uuid(
    conn_handle: u16,
    start_handle: u16,
    end_handle: u16,
    uuid: *const ble_uuid_t,
    cb: ble_gatt_attr_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    assert_eq!(unsafe { (*uuid.cast::<ble_uuid16_t>()).value }, 0x2b2a);
    with(|s| assert!(s.hash_read.replace((conn_handle, cb, cb_arg)).is_none()));
    0
}
pub unsafe fn ble_gattc_read_long(
    conn_handle: u16,
    handle: u16,
    offset: u16,
    cb: ble_gatt_attr_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    panic!("unexpected SDK call: ble_gattc_read_long")
}
pub unsafe fn ble_gattc_write_flat(
    conn_handle: u16,
    attr_handle: u16,
    data: *const ::core::ffi::c_void,
    data_len: u16,
    cb: ble_gatt_attr_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    let data = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), usize::from(data_len)) };
    with(|s| {
        s.gatt_writes
            .push((conn_handle, attr_handle, data.to_vec()))
    });
    0
}
pub unsafe fn ble_gattc_write_long(
    conn_handle: u16,
    attr_handle: u16,
    offset: u16,
    om: *mut os_mbuf,
    cb: ble_gatt_attr_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    assert_eq!(offset, 0);
    // The fixture carries the bytes in an opaque pointer rather than an SDK mbuf.
    let data = *unsafe { Box::from_raw(om.cast::<Vec<u8>>()) };
    with(|s| {
        let write = LongWrite {
            handle: attr_handle,
            data,
            offset: 0,
            cb,
            arg: cb_arg,
        };
        assert!(s.long_writes.insert(conn_handle, write).is_none());
    });
    0
}
pub fn prepare_response(conn: u16) {
    let finished = with(|s| {
        let w = s.long_writes.get_mut(&conn).unwrap();
        assert!(w.offset < w.data.len());
        w.offset += (w.data.len() - w.offset).min(23 - 5);
        w.offset == w.data.len()
    });
    if finished {
        let [lo, hi] = conn.to_le_bytes();
        with(|s| {
            s.acl_queue
                .push_back([2, lo, hi, 6, 0, 2, 0, 4, 0, 0x18, 1])
        });
    }
}
pub fn acl_credit() {
    let packet = with(|s| s.acl_queue.pop_front().unwrap());
    send_acl(packet);
}
pub fn send_acl(mut packet: [u8; 11]) {
    unsafe { crate::nimble::__wrap_esp_vhci_host_send_packet(packet.as_mut_ptr(), 11) };
}
pub unsafe fn vhci_send(data: *mut u8, len: u16) {
    assert_eq!(len, 11);
    let packet = unsafe { *data.cast::<[u8; 11]>() };
    with(|s| s.acl_packets.push(packet));
}
pub fn retire_acl(conn: u16) {
    with(|s| {
        s.acl_queue
            .retain(|p| u16::from_le_bytes([p[1], p[2]]) & 0x0fff != conn);
    });
}
pub fn fail_long_write(conn: u16, status: u16) {
    finish_write(conn, status, false);
}
pub fn execute_response(conn: u16, status: u16) {
    let [lo, hi] = conn.to_le_bytes();
    let commit = with(|s| {
        s.acl_packets
            .iter()
            .rev()
            .find(|packet| packet[1..3] == [lo, hi] && packet[7..10] == [4, 0, 0x18])
            .unwrap()[10]
            == 1
    });
    finish_write(conn, status, commit);
}
fn finish_write(conn: u16, status: u16, commit: bool) {
    let (cb, arg) = with(|s| {
        let w = s.long_writes.remove(&conn).unwrap();
        if commit && status == 0 {
            s.gatt_writes.push((conn, w.handle, w.data));
        }
        (w.cb.unwrap(), w.arg)
    });
    let error = ble_gatt_error {
        status,
        ..Default::default()
    };
    unsafe { cb(conn, &error, std::ptr::null_mut(), arg) };
}
pub unsafe fn ble_gattc_write_no_rsp_flat(
    conn_handle: u16,
    attr_handle: u16,
    data: *const ::core::ffi::c_void,
    data_len: u16,
) -> ::core::ffi::c_int {
    panic!("unexpected SDK call: ble_gattc_write_no_rsp_flat")
}
pub unsafe fn ble_hs_adv_parse_fields(
    adv_fields: *mut ble_hs_adv_fields,
    src: *const u8,
    src_len: u8,
) -> ::core::ffi::c_int {
    let f = unsafe { &mut *adv_fields };
    *f = ble_hs_adv_fields::default();
    let bytes = unsafe { std::slice::from_raw_parts(src, src_len.into()) };
    let mut offset = 0;
    while offset < bytes.len() {
        let len = usize::from(bytes[offset]);
        if len == 0 {
            break;
        }
        if offset + 1 + len > bytes.len() {
            return BLE_HS_EBADDATA as i32;
        }
        match bytes[offset + 1] {
            8 | 9 => {
                f.name = unsafe { src.add(offset + 2) };
                f.name_len = (len - 1) as u8;
            }
            0x19 if len == 3 => {
                f.appearance = u16::from_le_bytes([bytes[offset + 2], bytes[offset + 3]]);
                f._bitfield_8.set(0, 1, 1);
            }
            _ => {}
        }
        offset += len + 1;
    }
    0
}
pub unsafe fn ble_hs_lock() {
    with(|s| {
        assert!(!s.lock_held);
        s.lock_held = true;
    });
}
pub unsafe fn ble_hs_mbuf_from_flat(buf: *const ::core::ffi::c_void, len: u16) -> *mut os_mbuf {
    let data = unsafe { std::slice::from_raw_parts(buf.cast::<u8>(), usize::from(len)) };
    Box::into_raw(Box::new(data.to_vec())).cast()
}
pub unsafe fn ble_hs_pvcy_remove_entry(addr_type: u8, addr: *const u8) -> ::core::ffi::c_int {
    with(|s| {
        s.privacy_removes
            .push((addr_type, unsafe { *addr.cast::<[u8; 6]>() }));
        s.remove_status
    })
}
pub unsafe fn ble_hs_pvcy_set_resolve_enabled(enable: ::core::ffi::c_int) -> ::core::ffi::c_int {
    with(|s| {
        if s.resolve_status == 0 {
            s.resolving = enable != 0;
        }
        s.resolve_status
    })
}
pub unsafe fn ble_hs_unlock() {
    with(|s| {
        assert!(s.lock_held);
        s.lock_held = false;
    });
}
pub unsafe fn ble_hs_util_ensure_addr(prefer_random: ::core::ffi::c_int) -> ::core::ffi::c_int {
    0
}
pub unsafe fn ble_sm_inject_io(conn_handle: u16, pkey: *mut ble_sm_io) -> ::core::ffi::c_int {
    let callback = with(|s| {
        assert!(!s.in_security);
        s.replies += 1;
        s.on_reply
    });
    if let Some(callback) = callback {
        callback(conn_handle);
    }
    0
}
pub unsafe fn ble_store_config_delete(
    obj_type: ::core::ffi::c_int,
    key: *const ble_store_key,
) -> ::core::ffi::c_int {
    5
}
pub unsafe fn ble_store_config_init() {
    panic!("unexpected SDK call: ble_store_config_init")
}
pub unsafe fn ble_store_config_read(
    obj_type: ::core::ffi::c_int,
    key: *const ble_store_key,
    value: *mut ble_store_value,
) -> ::core::ffi::c_int {
    5
}
pub unsafe fn ble_store_config_write(
    obj_type: ::core::ffi::c_int,
    val: *const ble_store_value,
) -> ::core::ffi::c_int {
    0
}
pub unsafe fn ble_store_util_delete_peer(peer_id_addr: *const ble_addr_t) -> ::core::ffi::c_int {
    with(|s| s.deletes += 1);
    let key = ble_store_key {
        sec: ble_store_key_sec {
            peer_addr: unsafe { *peer_id_addr },
            idx: 0,
        },
    };
    for kind in [BLE_STORE_OBJ_TYPE_OUR_SEC, BLE_STORE_OBJ_TYPE_PEER_SEC] {
        while unsafe { crate::bonds::cordial_bonds_delete(kind as i32, &key) } == 0 {}
    }
    0
}
pub unsafe fn ble_store_write_peer_sec(
    value_sec: *const ble_store_value_sec,
) -> ::core::ffi::c_int {
    if let Some(callback) = with(|s| s.on_install) {
        callback();
    }
    let (preempt, status) = with(|s| {
        s.privacy_installs.push(unsafe { *value_sec });
        if s.install_status != 0 {
            s.remove_status = s.cleanup_status;
        }
        (s.preempt_install, s.install_status)
    });
    if preempt {
        let mut event = ble_gap_event {
            type_: BLE_GAP_EVENT_DISC_COMPLETE as u8,
            ..Default::default()
        };
        unsafe { crate::nimble::gap(&mut event, std::ptr::null_mut()) };
    }
    if status != 0 {
        return status;
    }
    let value = ble_store_value {
        sec: unsafe { *value_sec },
    };
    unsafe { crate::bonds::cordial_bonds_write(BLE_STORE_OBJ_TYPE_PEER_SEC as i32, &value) }
}
pub unsafe fn ble_svc_gap_device_name_set(name: *const ::core::ffi::c_char) -> ::core::ffi::c_int {
    panic!("unexpected SDK call: ble_svc_gap_device_name_set")
}
pub unsafe fn ble_svc_gap_init() {
    panic!("unexpected SDK call: ble_svc_gap_init")
}
pub unsafe fn ble_uuid_flat(
    arg1: *const ble_uuid_t,
    arg2: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    panic!("unexpected SDK call: ble_uuid_flat")
}
pub unsafe fn ble_uuid_length(arg1: *const ble_uuid_t) -> ::core::ffi::c_int {
    panic!("unexpected SDK call: ble_uuid_length")
}
pub unsafe fn esp_random() -> u32 {
    123456
}
pub unsafe fn nimble_port_freertos_deinit() {
    panic!("unexpected SDK call: nimble_port_freertos_deinit")
}
pub unsafe fn nimble_port_freertos_init(host_task_fn: TaskFunction_t) {
    panic!("unexpected SDK call: nimble_port_freertos_init")
}
pub unsafe fn nimble_port_get_dflt_eventq() -> *mut ble_npl_eventq {
    std::ptr::dangling_mut()
}
pub unsafe fn nimble_port_init() -> esp_err_t {
    panic!("unexpected SDK call: nimble_port_init")
}
pub unsafe fn nimble_port_run() {
    panic!("unexpected SDK call: nimble_port_run")
}
pub unsafe fn npl_freertos_callout_init(
    co: *mut ble_npl_callout,
    evq: *mut ble_npl_eventq,
    ev_cb: ble_npl_event_fn,
    ev_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    with(|s| {
        s.timers.insert(co as usize, (false, 0));
        s.timer_callbacks.insert(co as usize, ev_cb);
    });
    0
}
pub fn fire_timer(key: usize) {
    let callback = with(|s| {
        let (active, deadline) = s.timers.get_mut(&key).unwrap();
        assert!(*active);
        *active = false;
        s.now = *deadline;
        s.timer_callbacks[&key].unwrap()
    });
    unsafe { callback(std::ptr::null_mut()) };
}
pub unsafe fn npl_freertos_callout_is_active(co: *mut ble_npl_callout) -> bool {
    with(|s| s.timers.get(&(co as usize)).is_some_and(|t| t.0))
}
pub unsafe fn npl_freertos_callout_reset(
    co: *mut ble_npl_callout,
    ticks: ble_npl_time_t,
) -> ble_npl_error_t {
    with(|s| {
        if s.timer_status == 0 {
            s.timers
                .insert(co as usize, (true, s.now.wrapping_add(ticks)));
        }
        s.timer_status
    })
}
pub unsafe fn npl_freertos_callout_stop(co: *mut ble_npl_callout) {
    with(|s| {
        if let Some(t) = s.timers.get_mut(&(co as usize)) {
            t.0 = false;
        }
    });
}
pub unsafe fn npl_freertos_eventq_put(evq: *mut ble_npl_eventq, ev: *mut ble_npl_event) {
    with(|s| s.scheduled = true);
}
pub unsafe fn npl_freertos_funcs_get() -> *mut npl_funcs_t {
    panic!("unexpected SDK call: npl_freertos_funcs_get")
}
pub unsafe fn npl_freertos_time_ms_to_ticks(
    ms: u32,
    out_ticks: *mut ble_npl_time_t,
) -> ble_npl_error_t {
    unsafe { *out_ticks = with(|s| ms / s.tick_divisor.max(1)) };
    0
}
pub unsafe fn os_mbuf_copydata(
    m: *const os_mbuf,
    off: ::core::ffi::c_int,
    len: ::core::ffi::c_int,
    dst: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    with(|s| s.mbuf_copies += 1);
    let mut m = m;
    let mut remaining = len as usize;
    let mut offset = off as usize;
    let mut dst = dst.cast::<u8>();
    while !m.is_null() && remaining != 0 {
        let segment = unsafe { &*m };
        let count = remaining.min(usize::from(segment.om_len).saturating_sub(offset));
        unsafe {
            std::ptr::copy_nonoverlapping(segment.om_data.add(offset), dst, count);
            dst = dst.add(count);
        }
        remaining -= count;
        offset = 0;
        m = segment.om_next.sle_next;
    }
    if remaining == 0 {
        0
    } else {
        BLE_HS_EBADDATA as i32
    }
}
pub unsafe fn xQueueGenericCreate(
    uxQueueLength: UBaseType_t,
    uxItemSize: UBaseType_t,
    ucQueueType: u8,
) -> QueueHandle_t {
    std::ptr::dangling_mut()
}
pub unsafe fn xQueueGenericSend(
    xQueue: QueueHandle_t,
    pvItemToQueue: *const ::core::ffi::c_void,
    xTicksToWait: TickType_t,
    xCopyPosition: BaseType_t,
) -> BaseType_t {
    with(|s| {
        if s.queue.len() == 8 {
            return 0;
        }
        let mut c = Box::<Command>::default();
        unsafe { std::ptr::copy_nonoverlapping(pvItemToQueue.cast::<Command>(), &mut *c, 1) };
        s.queue.push_back(c);
        1
    })
}
pub unsafe fn xQueuePeek(
    xQueue: QueueHandle_t,
    pvBuffer: *mut ::core::ffi::c_void,
    xTicksToWait: TickType_t,
) -> BaseType_t {
    with(|s| {
        let Some(c) = s.queue.front() else {
            return 0;
        };
        unsafe { std::ptr::copy_nonoverlapping(&**c, pvBuffer.cast::<Command>(), 1) };
        1
    })
}
pub unsafe fn xQueueReceive(
    xQueue: QueueHandle_t,
    pvBuffer: *mut ::core::ffi::c_void,
    xTicksToWait: TickType_t,
) -> BaseType_t {
    with(|s| {
        let Some(c) = s.queue.pop_front() else {
            return 0;
        };
        unsafe { std::ptr::copy_nonoverlapping(&*c, pvBuffer.cast::<Command>(), 1) };
        1
    })
}
pub unsafe fn xTaskGetTickCount() -> TickType_t {
    with(|s| s.now)
}
