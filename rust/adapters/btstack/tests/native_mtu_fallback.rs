#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::model::errors::ErrorCode;
use native_common::*;

#[test]
fn unsupported_mtu_exchange_keeps_hid_input_at_the_default_mtu() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.host.connect(7, PEER.into(), false).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(PEER, 0x40);
    f.encrypt(0x40);
    f.take_mtu_request(0x40);
    assert!(f.host.next_event().is_none());
    f.att(&[1, 2, 0, 0, 6]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Connected {
            token: 7,
            max_output: 20
        })
    ));
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Security { token: 7, security, .. }) if security.encrypted == Some(true)
    ));
    while let Some(event) = f.host.next_event() {
        assert!(matches!(event, Event::Security { token: 7, .. }));
    }

    f.host.services(7, 11).unwrap();
    assert_eq!(f.take_att(), [0x10, 1, 0, 0xff, 0xff, 0, 0x28]);
    f.att(&[0x11, 6, 1, 0, 11, 0, 0x12, 0x18]);
    assert_eq!(f.take_att(), [0x10, 12, 0, 0xff, 0xff, 0, 0x28]);
    f.att(&[1, 0x10, 12, 0, 0x0a]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Service { request: 11, start: 1, end: 11, uuid }) if uuid.as_u16() == Some(0x1812)
    ));
    f.complete(11, Ok(()), false);

    f.host.characteristics(7, 12, 1, 11).unwrap();
    assert_eq!(f.take_att(), [8, 1, 0, 11, 0, 3, 0x28]);
    f.att(&[
        9, 7, 2, 0, 2, 3, 0, 0x4b, 0x2a, 4, 0, 2, 5, 0, 0x4a, 0x2a, 6, 0, 4, 7, 0, 0x4c, 0x2a,
    ]);
    assert_eq!(f.take_att(), [8, 8, 0, 11, 0, 3, 0x28]);
    f.att(&[9, 7, 8, 0, 0x12, 9, 0, 0x4d, 0x2a]);
    assert_eq!(f.take_att(), [8, 10, 0, 11, 0, 3, 0x28]);
    f.att(&[1, 8, 10, 0, 0x0a]);
    for (handle, kind) in [(3, 0x2a4b), (5, 0x2a4a), (7, 0x2a4c), (9, 0x2a4d)] {
        assert!(matches!(
            f.host.next_event(),
            Some(Event::Characteristic { request: 12, value, uuid, .. }) if value == handle && uuid.as_u16() == Some(kind)
        ));
    }
    f.complete(12, Ok(()), false);

    // A keyboard modifier report map needs a Read Blob at the default MTU.
    f.host.read(7, 13, 3, false).unwrap();
    assert_eq!(f.take_att(), [0x0a, 3, 0]);
    let first = [
        0x0b, 0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x85, 0x09, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7,
        0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08,
    ];
    f.att(&first);
    assert_eq!(f.take_att(), [0x0c, 3, 0, 22, 0]);
    f.att(&[0x0d, 0x81, 0x02, 0xc0]);
    for (offset, bytes) in [(0, &first[1..]), (22, &[0x81, 0x02, 0xc0][..])] {
        assert!(matches!(
            f.host.next_event(),
            Some(Event::Data { request: 13, offset: at, data }) if at == offset && data.bytes() == bytes
        ));
    }
    f.complete(13, Ok(()), false);

    // An inconsistent peer that later rejects Read Blob fails only that read.
    f.host.read(7, 15, 3, false).unwrap();
    assert_eq!(f.take_att(), [0x0a, 3, 0]);
    f.att(&first);
    assert_eq!(f.take_att(), [0x0c, 3, 0, 22, 0]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Data { request: 15, .. })
    ));
    f.att(&[1, 0x0c, 0, 0, 0x06]);
    f.complete(15, Err(ErrorCode::UnsupportedHid), true);

    f.host.subscribe(7, 14, 9, 10, false).unwrap();
    assert_eq!(f.take_att(), [0x12, 10, 0, 1, 0]);
    f.att(&[0x13]);
    f.complete(14, Ok(()), false);
    for modifier in [2, 0] {
        f.att(&[0x1b, 9, 0, modifier]);
        assert!(matches!(
            f.host.next_event(),
            Some(Event::Notification { token: 7, handle: 9, early: false, data }) if data.bytes() == [modifier]
        ));
    }
}
