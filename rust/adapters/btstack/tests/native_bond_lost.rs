#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::model::errors::ErrorCode as Error;
use native_common::*;
#[test]
fn failed_reencryption_keeps_the_saved_bond_and_allows_retry() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    for (token, code, error) in [
        (1, 6, Error::AuthenticationFailed),
        (2, 8, Error::ConnectionFailed),
    ] {
        f.host.connect(token, PEER.into(), false).unwrap();
        f.until(0x200d);
        f.status(0x200d, 0);
        f.connection(PEER, 0x40);
        f.until(0x2019);
        f.status(0x2019, 0);
        f.receive(&[8, 4, code, 0x40, 0, 0]);
        f.disconnected(0x40);
        assert!(
            matches!(f.host.next_event(), Some(Event::Disconnected { token: t, error: Some(e) }) if t == token && e == error)
        );
        assert_eq!(f.host.bonds().unwrap(), [PEER]);
    }
}
