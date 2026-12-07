#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use native_common::*;
#[test]
fn a_second_le_link_defers_and_resumes_saved_key_encryption() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.connect(1, PEER, 0x40);
    let other = cordial_core::devices::Peer {
        address: [7, 5, 4, 3, 2, 1],
        ..PEER
    };
    f.bond(other);
    f.host.connect(2, other.into(), false).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(other, 0x41);
    f.settle();
    f.advance(299);
    f.settle();
    assert!(f.host.next_event().is_none());
    f.advance(300);
    f.advance(301);
    f.encrypted(0x41);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Connected {
            token: 2,
            max_output: 61
        })
    ));
    assert!(
        matches!(f.host.next_event(), Some(Event::Security { token: 2, security, .. }) if security.encrypted == Some(true))
    );
}
