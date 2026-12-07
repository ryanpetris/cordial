#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use native_common::*;
#[test]
fn unanswered_incoming_offer_expires_without_an_accepted_token() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.host.reconnect(&[PEER.into()]).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(PEER, 0x40);
    let at = NOW.load(std::sync::atomic::Ordering::Relaxed);
    let attempt = match f.host.next_event() {
        Some(Event::Incoming { attempt, .. }) => attempt,
        _ => panic!("offer"),
    };
    f.until(0x2019);
    f.status(0x2019, 0);
    f.settle();
    f.host.reconnect(&[]).unwrap();
    f.advance(at + 4999);
    assert!(f.take_packet().is_none());
    f.advance(at + 5000);
    assert!(f.host.incoming(attempt, Some(1)).is_err());
    f.host.incoming(attempt, None).unwrap();
    f.disconnected(0x40);
    assert!(f.host.next_event().is_none());
    f.host.incoming(attempt, None).unwrap();
    f.host.incoming(u32::MAX, None).unwrap();
}
