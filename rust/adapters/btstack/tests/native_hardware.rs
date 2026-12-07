#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use native_common::*;
#[test]
fn hardware_error_retires_open_links_and_restarts() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.connect(11, PEER, 0x40);
    f.receive(&[0x10, 1, 3]);
    assert!(matches!(f.host.next_event(), Some(Event::Restarting(_))));
    f.until(0x0406);
    f.status(0x0406, 0);
    f.advance(1001);
    f.settle();
    let mut ended = 0;
    let mut ready = 0;
    while let Some(event) = f.host.next_event() {
        match event {
            Event::Disconnected { token: 11, .. } => ended += 1,
            Event::Ready => ready += 1,
            _ => panic!("unexpected restart event"),
        }
    }
    assert_eq!((ended, ready), (1, 1));
    assert_eq!(f.host.bonds().unwrap(), [PEER]);
}
