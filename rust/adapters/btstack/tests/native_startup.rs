#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use native_common::*;
#[test]
fn supported_states_scanning_and_bonds() {
    let mut f = Fixture::new(Some(true));
    assert!(f.host.bonds().unwrap().is_empty());
    f.bond(PEER);
    assert_eq!(f.host.bonds().unwrap(), [PEER]);
    let exported = embassy_futures::block_on(f.host.export_bond(PEER)).unwrap();
    assert_eq!(exported.identity, PEER);
    f.host.scan(71, true).unwrap();
    f.settle();
    let mut ad = vec![
        0x3e, 0, 2, 1, 0, 0, 1, 2, 3, 4, 5, 6, 8, 3, 0x19, 0xc1, 3, 3, 9, b'K', b'B', 0xc0,
    ];
    ad[1] = (ad.len() - 2) as u8;
    f.receive(&ad);
    assert!(
        matches!(f.host.next_event(), Some(Event::Found { scan: 71, peer, address, connectable: true, name, .. }) if peer == PEER && address == Some(PEER) && name.as_ref() == "KB")
    );
    ad[5] = 2;
    f.receive(&ad);
    assert!(
        matches!(f.host.next_event(), Some(Event::Found { peer, address: None, connectable: true, .. }) if peer == PEER)
    );
    f.until(0x202b);
    for event in [3, 4] {
        f.receive(&[0x3e, 12, 2, 1, event, 2, 1, 2, 3, 4, 5, 6, 0, 0xc0]);
        assert!(matches!(
            f.host.next_event(),
            Some(Event::Found {
                address: None,
                connectable: false,
                ..
            })
        ));
    }
    f.receive(&[0x0e, 10, 1, 0x2b, 0x20, 0, 1, 2, 3, 4, 5, 0x41]);
    assert!(
        matches!(f.host.next_event(), Some(Event::Found { peer, address, connectable: false, name, .. }) if peer == PEER && address.unwrap().address == [0x41, 5, 4, 3, 2, 1] && address.unwrap().random && name.as_ref() == "KB")
    );
    f.host.scan(72, true).unwrap();
    let params = f.until(0x200b);
    assert_eq!(params[3], 1);
    embassy_futures::block_on(f.host.forget(PEER)).unwrap();
    assert!(f.host.bonds().unwrap().is_empty());
}
