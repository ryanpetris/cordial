#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::Host as _;
use cordial_btstack::sys;
use native_common::*;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static RESOLVED_STATE: AtomicUsize = AtomicUsize::new(usize::MAX);
unsafe extern "C" fn resolution(kind: u8, _: u16, packet: *mut u8, _: u16) {
    if u32::from(kind) != sys::HCI_EVENT_PACKET {
        return;
    }
    let event = u32::from(unsafe { *packet });
    if matches!(
        event,
        sys::SM_EVENT_IDENTITY_RESOLVING_SUCCEEDED | sys::SM_EVENT_IDENTITY_RESOLVING_FAILED
    ) {
        let connection = unsafe { sys::hci_connection_for_handle(0x40) };
        assert!(!connection.is_null());
        let sm = unsafe { &(*connection).sm_connection };
        assert!(!sm.sm_security_request_received);
        RESOLVED_STATE.store(sm.sm_engine_state as usize, Relaxed);
    }
}

#[test]
fn saved_security_decisions() {
    let Ok(case) = std::env::var("CORDIAL_SAVED_SECURITY") else {
        for case in ["just_works", "passkey", "missing", "explicit_pairing"] {
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "saved_security_decisions", "--nocapture"])
                    .env("CORDIAL_SAVED_SECURITY", case)
                    .status()
                    .unwrap()
                    .success(),
                "{case}"
            );
        }
        return;
    };
    let success = case != "missing";
    let requested = case == "explicit_pairing";
    let authenticated = case == "passkey";
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    let mut address = PEER.address;
    unsafe {
        let index = sys::le_device_db_add(0, address.as_mut_ptr(), [1; 16].as_mut_ptr());
        assert!(index >= 0);
        sys::le_device_db_encryption_set(
            index,
            0,
            [0; 8].as_mut_ptr(),
            [2; 16].as_mut_ptr(),
            16,
            i32::from(authenticated),
            0,
            0,
        );
        sys::sm_set_authentication_requirements(
            (sys::SM_AUTHREQ_BONDING
                | sys::SM_AUTHREQ_SECURE_CONNECTION
                | sys::SM_AUTHREQ_MITM_PROTECTION) as u8,
        );
    }
    f.host.connect(1, PEER.into(), false).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    if !success {
        unsafe {
            sys::le_device_db_remove(0);
        }
    }
    let mut registration = sys::btstack_packet_callback_registration_t {
        item: sys::btstack_linked_item_t {
            next: std::ptr::null_mut(),
        },
        callback: Some(resolution),
    };
    unsafe {
        sys::sm_add_event_handler(&mut registration);
    }
    // Hold the transport while the peer sends a security request before key lookup.
    assert!(f.io.send(1, &[0; 3]));
    f.connection(PEER, 0x40);
    let connection = unsafe { sys::hci_connection_for_handle(0x40) };
    assert!(!connection.is_null());
    assert_eq!(
        unsafe { (*connection).sm_connection.sm_irk_lookup_state },
        sys::IRK_LOOKUP_W4_READY
    );
    if requested {
        unsafe {
            sys::sm_request_pairing(0x40);
        }
    }
    f.acl(0x40, 6, &[0x0b, sys::SM_AUTHREQ_BONDING as u8]);
    assert!(!unsafe { (*connection).sm_connection.sm_security_request_received });
    assert_eq!(RESOLVED_STATE.load(Relaxed), usize::MAX);
    f.take_packet().unwrap();
    f.io.finish_outbound(true);
    for _ in 0..100 {
        f.poll();
        if RESOLVED_STATE.load(Relaxed) != usize::MAX {
            break;
        }
        if let Some(packet) = f.take_packet() {
            assert_eq!(packet.kind, 1);
            f.io.finish_outbound(true);
            f.poll();
            let data = packet.data();
            f.receive(&[0x0e, 4, 1, data[0], data[1], 0]);
        }
        NOW.fetch_add(1, Relaxed);
    }
    let expected = if success && (!requested || authenticated) {
        sys::SM_INITIATOR_PH4_HAS_LTK
    } else if requested {
        sys::SM_INITIATOR_PH1_W2_SEND_PAIRING_REQUEST
    } else {
        sys::SM_INITIATOR_CONNECTED
    };
    assert_eq!(RESOLVED_STATE.load(Relaxed), expected as usize);
}
