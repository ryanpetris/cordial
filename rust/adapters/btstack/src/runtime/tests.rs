use super::*;

use cordial_btstack::{storage::Tlv, sys::*};
use core::ffi::{c_int, c_void};
use std::{
    ptr,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

static NOW: AtomicU32 = AtomicU32::new(0);

#[derive(Default)]
struct Controller {
    busy: bool,
    commands: Vec<Vec<u8>>,
}
unsafe extern "C" fn time(_: *mut c_void) -> u32 {
    NOW.load(Relaxed)
}
unsafe extern "C" fn wake(_: *mut c_void) {}
unsafe extern "C" fn can_send(ctx: *mut c_void) -> c_int {
    i32::from(!unsafe { &*ctx.cast::<Controller>() }.busy)
}
unsafe extern "C" fn send(ctx: *mut c_void, kind: u8, data: *const u8, n: u16) -> c_int {
    let controller = unsafe { &mut *ctx.cast::<Controller>() };
    assert_eq!(kind, 1);
    assert!(!controller.busy);
    controller.busy = true;
    controller
        .commands
        .push(unsafe { core::slice::from_raw_parts(data, n.into()) }.to_vec());
    0
}
unsafe extern "C" fn fatal(_: *mut c_void) {
    std::process::abort();
}
unsafe extern "C" fn get(_: *mut c_void, _: u32, _: *mut u8, _: u32) -> c_int {
    0
}
unsafe extern "C" fn store(_: *mut c_void, _: u32, _: *const u8, _: u32) -> c_int {
    0
}
unsafe extern "C" fn delete(_: *mut c_void, _: u32) {}

#[test]
fn upstream_stack_initialization_uses_owned_transport_and_public_run_loop() {
    if std::env::var_os("CORDIAL_RUNTIME_TEST").is_none() {
        assert!(std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "runtime::tests::upstream_stack_initialization_uses_owned_transport_and_public_run_loop"])
            .env("CORDIAL_RUNTIME_TEST", "1").status().unwrap().success());
        return;
    }
    let mut controller = Controller::default();
    let cb = Callbacks {
        context: ptr::from_mut(&mut controller).cast(),
        time_ms: Some(time),
        wake: Some(wake),
        can_send: Some(can_send),
        send: Some(send),
        fatal: Some(fatal),
    };
    let tlv = Tlv { get, store, delete };
    unsafe {
        initialize(cb, ptr::from_ref(&tlv).cast(), ptr::null_mut(), ptr::null());
        assert_eq!(super::can_send(1), 1);
        assert_eq!(super::can_send(2), 1);
        assert_eq!(super::can_send(3), 0);
        assert_eq!(super::send(1, ptr::null_mut(), -1), -1);
        assert_eq!(super::send(1, ptr::null_mut(), 1024), -1);
        let mut timer = btstack_timer_source_t {
            item: btstack_linked_item_t {
                next: ptr::null_mut(),
            },
            timeout: 0,
            process: None,
            context: ptr::null_mut(),
        };
        NOW.store(u32::MAX, Relaxed);
        set_timer(&mut timer, 5);
        assert_eq!(timer.timeout, 5);
        NOW.store(0, Relaxed);
        let mut kind = -1;
        let mut address = [0xff; 6];
        let mut irk = [0xff; 16];
        le_device_db_info(0, &mut kind, address.as_mut_ptr(), irk.as_mut_ptr());
        assert_eq!(kind, 0xfe);
        assert_eq!(address, [0; 6]);
        assert_eq!(irk, [0; 16]);
        address = [2; 6];
        let index = le_device_db_add(0, address.as_mut_ptr(), irk.as_mut_ptr());
        assert!(index >= 0);
        let mut record = [0; 145];
        assert_eq!(
            crate::bond_db::export(2, 0, &address, &mut record),
            Some(145)
        );
        assert_eq!(record[81] & 2, 0);
        le_device_db_remove(index);
        assert_eq!(hci_power_control(1), 0);
        assert_eq!(controller.commands, vec![vec![3, 12, 0]]);
        controller.busy = false;
        sent();
        poll();
        assert_eq!(controller.commands.len(), 1);
        let mut reset_complete = [0x0e, 4, 1, 3, 12, 0];
        receive(4, reset_complete.as_mut_ptr(), reset_complete.len() as u16);
        assert_eq!(controller.commands.last().unwrap(), &[1, 16, 0]);
        assert!(timeout() >= -1);
        hci_close();
    }
}
