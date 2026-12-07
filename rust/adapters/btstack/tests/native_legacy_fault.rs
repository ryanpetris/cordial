#![cfg(feature = "ffi")]
use cordial_btstack::{
    combined::{Backend, State},
    storage::Storage,
    sys,
    transport::Io,
};
use cordial_core::{bluetooth::Event, model::errors::ErrorCode as Error};
#[allow(dead_code)]
mod support {
    use std::vec::Vec;
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/cordial-core/tests/support/mod.rs"
    ));
}
mod common;
thread_local! {
    static STORAGE: std::cell::Cell<Option<&'static Storage<support::Store>>> = const { std::cell::Cell::new(None) };
}

fn fail_storage(storage: &Storage<support::Store>) {
    let api = Storage::<support::Store>::API;
    assert_eq!(
        unsafe { (api.store)(storage.context(), 0x1234, std::ptr::null(), 513) },
        -1
    );
}
unsafe extern "C" fn storage_fault(kind: u8, _: u16, packet: *mut u8, _: u16) {
    if u32::from(kind) == sys::HCI_EVENT_PACKET && unsafe { *packet } == 0xff {
        STORAGE.with(|storage| fail_storage(storage.get().unwrap()));
    }
}

#[test]
fn storage_failure_takes_precedence_over_transport_failure() {
    let Ok(case) = std::env::var("CORDIAL_LEGACY_FAULT") else {
        for case in ["latched", "dispatch_failure", "dispatch_completion"] {
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "storage_failure_takes_precedence_over_transport_failure"
                    ])
                    .env("CORDIAL_LEGACY_FAULT", case)
                    .status()
                    .unwrap()
                    .success(),
                "{case}"
            );
        }
        return;
    };
    let io = Box::leak(Box::new(Io::new()));
    let storage = Box::leak(Box::new(Storage::new(support::Store::default())));
    let state = Box::leak(Box::new(State::new(
        storage,
        io,
        || 0,
        || std::process::abort(),
    )));
    let mut host = unsafe { Backend::new(state, None) };
    let expected = if case == "latched" {
        fail_storage(storage);
        Error::StorageFailed
    } else {
        STORAGE.with(|slot| slot.set(Some(storage)));
        let registration = Box::leak(Box::new(sys::btstack_packet_callback_registration_t {
            callback: Some(storage_fault),
            ..unsafe { std::mem::zeroed() }
        }));
        unsafe {
            sys::hci_add_event_handler(registration);
        }
        common::receive(io, &[0xff, 0]);
        Error::StorageFailed
    };
    if case == "dispatch_completion" {
        io.finish_outbound(false);
    } else {
        io.fail();
    }
    embassy_futures::block_on(host.poll());
    assert!(matches!(
        host.next_event(),
        Some(Event::Failed(error)) if error == expected
    ));
    assert!(storage.error().is_some());
}
