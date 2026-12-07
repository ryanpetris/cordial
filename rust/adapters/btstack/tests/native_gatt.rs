#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::model::errors::ErrorCode as Error;
use native_common::*;
#[test]
fn encrypted_gatt_requests_and_notifications() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.connect(7, PEER, 0x40);
    f.receive(&[0x30, 3, 0, 0x40, 0]);
    assert!(
        matches!(f.host.next_event(), Some(Event::Security { token: 7, security, .. }) if security.encrypted == Some(true))
    );
    f.host.services(7, 11).unwrap();
    assert_eq!(f.take_att(), [0x10, 1, 0, 0xff, 0xff, 0, 0x28]);
    f.att(&[0x11, 6, 1, 0, 0xff, 0xff, 0x12, 0x18]);
    match f.host.next_event() {
        Some(Event::Service {
            request: 11,
            start: 1,
            end: 0xffff,
            uuid,
        }) => assert_eq!(uuid.as_u16(), Some(0x1812)),
        e => panic!("{}", describe(e)),
    };
    f.complete(11, Ok(()), false);
    f.host.includes(7, 12, 1, 5).unwrap();
    assert_eq!(f.take_att(), [8, 1, 0, 5, 0, 2, 0x28]);
    f.att(&[1, 8, 1, 0, 0x0a]);
    f.complete(12, Ok(()), false);
    f.host.characteristics(7, 13, 1, 8).unwrap();
    assert_eq!(f.take_att(), [8, 1, 0, 8, 0, 3, 0x28]);
    f.att(&[9, 7, 2, 0, 0x12, 3, 0, 0x4d, 0x2a]);
    assert_eq!(f.take_att(), [8, 4, 0, 8, 0, 3, 0x28]);
    f.att(&[1, 8, 4, 0, 0x0a]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Characteristic {
            request: 13,
            declaration: 2,
            value: 3,
            properties: 0x12,
            ..
        })
    ));
    f.complete(13, Ok(()), false);
    f.host.descriptors(7, 14, 4, 5).unwrap();
    assert_eq!(f.take_att(), [4, 4, 0, 5, 0]);
    f.att(&[5, 1, 4, 0, 2, 0x29, 5, 0, 8, 0x29]);
    for handle in [4, 5] {
        assert!(
            matches!(f.host.next_event(), Some(Event::Descriptor { request: 14, handle: h, .. }) if h == handle)
        );
    }
    f.complete(14, Ok(()), false);
    f.host.read(7, 15, 3, false).unwrap();
    let read = f.take_att();
    assert!(matches!(read.as_slice(), [0x0c, 3, 0, 0, 0] | [0x0a, 3, 0]));
    let mut value = vec![0x0b];
    value.extend(0..63);
    f.att(&value);
    assert_eq!(f.take_att(), [0x0c, 3, 0, 63, 0]);
    f.att(&[0x0d, 0xa1, 0xa2]);
    assert!(
        matches!(f.host.next_event(), Some(Event::Data { request: 15, offset: 0, data }) if data.bytes() == (0..63).collect::<Vec<_>>())
    );
    assert!(
        matches!(f.host.next_event(), Some(Event::Data { request: 15, offset: 63, data }) if data.bytes() == [0xa1, 0xa2])
    );
    f.complete(15, Ok(()), false);
    f.host.read_by_uuid(7, 16, 0x2a19).unwrap();
    assert_eq!(f.take_att(), [8, 1, 0, 0xff, 0xff, 0x19, 0x2a]);
    f.att(&[9, 3, 7, 0, 41, 8, 0, 51]);
    assert_eq!(f.take_att(), [8, 9, 0, 0xff, 0xff, 0x19, 0x2a]);
    f.att(&[1, 8, 9, 0, 0x0a]);
    assert_eq!(f.take_att(), [0x0a, 7, 0]);
    f.att(&[0x0b, 41]);
    assert!(
        matches!(f.host.next_event(), Some(Event::Data { request: 16, offset: 0, data }) if data.bytes() == [41])
    );
    f.complete(16, Ok(()), false);
    f.host.read_by_uuid(7, 29, 0x2b2a).unwrap();
    assert_eq!(f.take_att(), [8, 1, 0, 0xff, 0xff, 0x2a, 0x2b]);
    let mut hash = vec![9, 18, 9, 0];
    hash.extend([0x7a; 16]);
    f.att(&hash);
    assert_eq!(f.take_att(), [8, 10, 0, 0xff, 0xff, 0x2a, 0x2b]);
    f.att(&[1, 8, 10, 0, 0x0a]);
    assert!(
        matches!(f.host.next_event(), Some(Event::Data { request: 29, offset: 0, data }) if data.bytes() == [0x7a; 16])
    );
    f.complete(29, Ok(()), false);
    f.host.write(7, 30, 3, &[9], true).unwrap();
    assert_eq!(f.take_att(), [0x12, 3, 0, 9]);
    f.att(&[1, 0x12, 3, 0, 0x12]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::DatabaseOutOfSync { request: 30 })
    ));
    f.host.subscribe(7, 17, 3, 4, false).unwrap();
    assert_eq!(f.take_att(), [0x12, 4, 0, 1, 0]);
    f.att(&[0x13]);
    f.complete(17, Ok(()), false);
    f.att(&[0x1b, 3, 0, 1, 2]);
    assert!(
        matches!(f.host.next_event(), Some(Event::Notification { token: 7, handle: 3, data, .. }) if data.bytes() == [1, 2])
    );
    f.host.write(7, 18, 3, &[9, 8], false).unwrap();
    assert_eq!(f.take_att(), [0x52, 3, 0, 9, 8]);
    f.complete(18, Ok(()), false);
    f.host.read(7, 19, 9, true).unwrap();
    f.take_att();
    f.att(&[1, 0x0a, 9, 0, 2]);
    f.complete(19, Err(Error::UnsupportedHid), true);
    f.host.includes(7, 20, 1, 5).unwrap();
    assert_eq!(f.take_att(), [8, 1, 0, 5, 0, 2, 0x28]);
    f.att(&[9, 8, 2, 0, 10, 0, 14, 0, 0x0f, 0x18]);
    assert_eq!(f.take_att(), [8, 3, 0, 5, 0, 2, 0x28]);
    f.att(&[1, 8, 3, 0, 0x0a]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Include {
            request: 20,
            handle: 2,
            start: 10,
            end: 14,
            uuid: Some(0x180f)
        })
    ));
    f.complete(20, Ok(()), false);
    f.host.subscribe(7, 21, 3, 4, true).unwrap();
    assert_eq!(f.take_att(), [0x12, 4, 0, 2, 0]);
    f.att(&[0x13]);
    f.complete(21, Ok(()), false);
    f.att(&[0x1d, 3, 0, 7]);
    assert_eq!(f.take_att(), [0x1e]);
    assert!(
        matches!(f.host.next_event(), Some(Event::Notification { token: 7, data, .. }) if data.bytes() == [7])
    );
    let bytes: Vec<u8> = (0..70).collect();
    f.host.write(7, 22, 3, &bytes, true).unwrap();
    for (offset, part) in [(0u16, &bytes[..59]), (59, &bytes[59..])] {
        let mut expected = vec![0x16, 3, 0];
        expected.extend(offset.to_le_bytes());
        expected.extend(part);
        assert_eq!(f.take_att(), expected);
        expected[0] = 0x17;
        f.att(&expected);
    }
    assert_eq!(f.take_att(), [0x18, 1]);
    f.att(&[0x19]);
    f.complete(22, Ok(()), false);
    f.host.characteristics(7, 23, 1, 5).unwrap();
    f.take_att();
    f.att(&[9, 0]);
    f.complete(23, Err(Error::UnsupportedHid), true);
    for (request, status) in [(25, 0x7f), (26, 0x1f), (27, 0x1e)] {
        f.host.read(7, request, 3, false).unwrap();
        f.take_att();
        f.att(&[1, 0x0a, 3, 0, status]);
        f.complete(request, Err(Error::UnsupportedHid), true);
    }
    f.host.read(7, 28, 3, false).unwrap();
    f.take_att();
    for data in [
        &[0x40, 0x20, 6, 0, 5, 0, 4, 0, 1, 0x0a][..],
        &[0x40, 0x10, 3, 0, 3, 0, 0x7f][..],
    ] {
        let mut packet = cordial_btstack::transport::Packet::empty();
        packet.kind = 2;
        packet.len = data.len() as u16;
        packet.data_mut().copy_from_slice(data);
        embassy_futures::block_on(f.io.received(packet));
        f.poll();
    }
    f.complete(28, Err(Error::UnsupportedHid), true);
    f.host.read(7, 24, 3, false).unwrap();
    f.take_att();
    f.advance(30_001);
    f.complete(24, Err(Error::Timeout), false);
    f.host.watch_change(7, Some(3));
    f.host.disconnect(7).unwrap();
    f.att(&[0x1d, 3, 0, 1, 0, 0xff, 0xff]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::CacheChanged {
            token: 7,
            revision: 1,
            peer: PEER,
            handle: 3
        })
    ));
    f.receive(&[8, 4, 0, 0x40, 0, 0]);
    while f.host.next_event().is_some() {}
    f.att(&[0x1b, 3, 0, 6]);
    assert!(f.host.next_event().is_none());
}
