#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use native_common::*;
#[test]
fn an_established_link_outliving_its_supervision_bound_restarts_the_radio() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.connect(3, PEER, 0x40);
    f.receive(&[0x3e, 10, 3, 0, 0x40, 0, 6, 0, 0, 0, 100, 0]);
    let at = NOW.load(std::sync::atomic::Ordering::Relaxed);
    f.host.disconnect(3).unwrap();
    f.until(0x0406);
    f.status(0x0406, 0);
    f.advance(at + 2999);
    assert!(f.host.next_event().is_none());
    f.host.disconnect(3).unwrap();
    f.advance(at + 3000);
    assert!(matches!(f.host.next_event(), Some(Event::Restarting(_))));
}
