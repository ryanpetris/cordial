#![cfg(feature = "ffi")]
mod native_common;
use native_common::*;
#[test]
fn controller_and_l2cap_requests_keep_the_two_shortest_intervals() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.connect(1, PEER, 0x40);
    f.receive(&[0x3e, 11, 6, 0x40, 0, 6, 0, 12, 0, 0, 0, 0, 1]);
    let response = f.until(0x2020);
    assert_eq!(&response[5..9], &[6, 0, 7, 0]);
    f.status(0x2020, 0);
    f.acl(0x40, 5, &[0x12, 1, 8, 0, 6, 0, 12, 0, 0, 0, 0, 1]);
    let packet = f.take_packet().expect("L2CAP parameter response");
    assert_eq!(packet.kind, 2);
    assert_eq!(&packet.data()[8..], &[0x13, 1, 2, 0, 0, 0]);
    f.io.finish_outbound(true);
    f.poll();
    f.receive(&[0x13, 5, 1, 0x40, 0, 1, 0]);
    let response = f.until(0x2013);
    assert_eq!(&response[5..9], &[6, 0, 7, 0]);
}
