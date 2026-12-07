#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use native_common::*;
#[test]
fn accept_list_retries_capacity_and_other_refusals_and_bounds_cancellation() {
    let mut f = Fixture::new(Some(false));
    f.host.reconnect(&[PEER.into()]).unwrap();
    f.until(0x200d);
    f.status(0x200d, 9);
    f.settle();
    f.advance(2999);
    f.settle();
    f.advance(3000);
    f.until(0x200d);
    f.status(0x200d, 0x0c);
    f.advance(3249);
    f.settle();
    f.advance(3250);
    f.until(0x200d);
    f.status(0x200d, 0x0c);
    f.advance(3749);
    f.settle();
    f.advance(3750);
    f.until(0x200d);
    f.status(0x200d, 0);
    f.host.reconnect(&[]).unwrap();
    f.until(0x200e);
    f.advance(13749);
    assert!(f.host.next_event().is_none());
    f.advance(13750);
    assert!(matches!(f.host.next_event(), Some(Event::Restarting(_))));
}
