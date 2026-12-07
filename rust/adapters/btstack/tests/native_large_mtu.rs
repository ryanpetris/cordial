#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use native_common::*;
#[test]
fn local_mtu_bounds_response_expansion_and_long_reads_keep_every_byte() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.host.connect(9, PEER.into(), false).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(PEER, 0x40);
    f.encrypted_mtu(0x40, 600);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Connected {
            token: 9,
            max_output: 244
        })
    ));
    while let Some(event) = f.host.next_event() {
        assert!(matches!(event, Event::Security { .. }));
    }
    f.host.read(9, 10, 3, false).unwrap();
    assert_eq!(f.take_att(), [0x0a, 3, 0]);
    let mut bytes = vec![0x0b];
    bytes.extend((0..246).map(|n| n as u8));
    f.att(&bytes);
    assert_eq!(f.take_att(), [0x0c, 3, 0, 246, 0]);
    f.att(&[0x0d, 17]);
    for (offset, expected) in [(0, &bytes[1..]), (246, &[17][..])] {
        assert!(
            matches!(f.host.next_event(), Some(Event::Data { request: 10, offset: o, data }) if o == offset && data.bytes() == expected)
        );
    }
    f.complete(10, Ok(()), false);
}
