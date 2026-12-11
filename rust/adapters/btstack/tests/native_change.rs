#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::model::errors::ErrorCode as Error;
use native_common::*;

#[test]
fn a_confirmed_change_fences_new_requests_until_acknowledged() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.connect(51, PEER, 0x40);
    while f.host.next_event().is_some() {}
    f.host.watch_change(51, Some(3));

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
    assert_eq!(f.take_att(), [0x1e]);

    f.host.subscribe(51, 71, 11, 12, false).unwrap();
    f.poll();
    f.complete(71, Err(Error::ConnectionFailed), false);
    assert!(f.take_packet().is_none());

    f.host.acknowledge_change(51, 1);
    f.host.subscribe(51, 72, 11, 12, false).unwrap();
    assert_eq!(f.take_att(), [0x12, 12, 0, 1, 0]);
    f.att(&[0x13]);
    f.complete(72, Ok(()), false);
}
