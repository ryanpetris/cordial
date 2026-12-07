#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use native_common::*;
#[test]
fn admission_keeps_recent_encrypted_input_in_arrival_order() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.host.reconnect(&[PEER.into()]).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(PEER, 0x40);
    let attempt = match f.host.next_event() {
        Some(Event::Incoming { attempt, .. }) => attempt,
        _ => panic!("incoming offer"),
    };
    f.att(&[0x1b, 3, 0, 99]);
    f.until(0x2019);
    f.status(0x2019, 0);
    f.receive(&[8, 4, 0, 0x40, 0, 1]);
    f.att(&[0x1d, 11, 0, 1, 0, 0xff, 0xff]);
    assert_eq!(f.take_att(), [0x1e]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::CacheCandidate {
            peer: PEER,
            handle: Some(11)
        })
    ));
    for byte in 0..5 {
        let mut packet = vec![0x1b, byte + 3, 0];
        packet.extend([byte; 64]);
        f.att(&packet);
    }
    let mut large = vec![0x1b, 9, 0];
    large.extend([9; 65]);
    f.att(&large);
    assert!(f.host.next_event().is_none());
    f.host.incoming(attempt, Some(1)).unwrap();
    f.host.reconnect(&[]).unwrap();
    f.exchange_mtu(0x40, 64);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Connected { token: 1, .. })
    ));
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Security { token: 1, .. })
    ));
    for byte in 2..5 {
        assert!(
            matches!(f.host.next_event(), Some(Event::Notification { token: 1, handle, early: true, data }) if handle == u16::from(byte + 3) && data.bytes() == [byte; 64])
        );
    }
    assert!(f.host.next_event().is_none());
    f.att(&[0x1b, 3, 0, 10]);
    assert!(
        matches!(f.host.next_event(), Some(Event::Notification { token: 1, data, .. }) if data.bytes() == [10])
    );
}
