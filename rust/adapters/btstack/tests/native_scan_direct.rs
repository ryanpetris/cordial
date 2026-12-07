#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::Host as _;
use native_common::*;
#[test]
fn scanning_can_start_after_direct_initiation() {
    let mut f = Fixture::new(Some(true));
    f.host.connect(1, PEER.into(), true).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.host.scan(1, true).unwrap();
    assert_eq!(f.until(0x200c)[3], 1);
}
