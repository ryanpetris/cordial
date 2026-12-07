#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use native_common::*;
use std::sync::atomic::Ordering::Relaxed;

#[test]
fn a_confirmed_change_cancels_a_cccd_waiting_on_native_send_credit() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.connect(51, PEER, 0x40);
    let mut other = PEER;
    other.address[5] ^= 1;
    f.bond(other);
    f.host.connect(52, other.into(), false).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(other, 0x41);
    f.advance(NOW.load(Relaxed) + 301);
    f.encrypted(0x41);
    while f.host.next_event().is_some() {}
    f.host.watch_change(51, Some(3));
    f.host.watch_change(52, Some(3));

    // Keep the transport busy after a write command has left the GATT client.
    f.host.write(51, 70, 9, &[1], false).unwrap();
    f.poll();
    let blocker = f.take_packet().unwrap();
    assert_eq!(&blocker.data()[8..], &[0x52, 9, 0, 1]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Complete { request: 70, .. })
    ));

    f.host.subscribe(51, 71, 11, 12, false).unwrap();
    f.host.write(52, 72, 13, &[2], true).unwrap();
    f.poll();
    assert!(f.take_packet().is_none());
    f.att(&[0x1d, 3, 0, 1, 0, 0xff, 0xff]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::CacheChanged {
            token: 51,
            revision: 1,
            peer: PEER,
            handle: 3
        })
    ));
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Complete {
            request: 71,
            result: Err(_),
            ..
        })
    ));
    f.host.acknowledge_change(51, 1);

    f.io.finish_outbound(true);
    f.receive(&[0x13, 5, 1, 0x40, 0, 1, 0]);
    let mut sent = Vec::new();
    while let Some(packet) = f.take_packet() {
        let data = packet.data();
        let handle = data[0];
        sent.push((handle, data[8..].to_vec()));
        f.io.finish_outbound(true);
        f.receive(&[0x13, 5, 1, handle, 0, 1, 0]);
    }
    sent.sort();
    assert_eq!(sent, [(0x40, vec![0x1e]), (0x41, vec![0x12, 13, 0, 2])]);
    f.acl(0x41, 4, &[0x13]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Complete {
            request: 72,
            result: Ok(()),
            ..
        })
    ));
}
