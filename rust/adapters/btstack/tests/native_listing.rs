#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::model::errors::ErrorCode as Error;
use native_common::*;
fn descriptors(first: u16, last: u16) -> Vec<u8> {
    let mut packet = vec![5, 1];
    for handle in first..=last {
        packet.extend(handle.to_le_bytes());
        packet.extend([2, 0x29]);
    }
    packet
}
#[test]
fn a_full_mtu_listing_is_complete_and_excess_never_reports_success() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.host.connect(1, PEER.into(), false).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(PEER, 0x40);
    f.encrypted_mtu(0x40, 1024);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Connected {
            max_output: 244,
            ..
        })
    ));
    while f.host.next_event().is_some() {}
    f.host.descriptors(1, 2, 1, 61).unwrap();
    assert_eq!(f.take_att(), [4, 1, 0, 61, 0]);
    f.att(&descriptors(1, 61));
    for expected in 1..=61 {
        assert!(
            matches!(f.host.next_event(), Some(Event::Descriptor { request: 2, handle, .. }) if handle == expected)
        );
    }
    f.complete(2, Ok(()), false);
    f.host.descriptors(1, 3, 1, 100).unwrap();
    f.take_att();
    f.att(&descriptors(1, 61));
    assert_eq!(f.take_att(), [4, 62, 0, 100, 0]);
    f.att(&descriptors(62, 100));
    for expected in 1..=64 {
        assert!(
            matches!(f.host.next_event(), Some(Event::Descriptor { request: 3, handle, .. }) if handle == expected)
        );
    }
    f.complete(3, Err(Error::InputOverflow), false);
    f.disconnected(0x40);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Disconnected {
            error: Some(Error::InputOverflow),
            ..
        })
    ));
}
