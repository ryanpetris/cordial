use super::*;

#[test]
fn inventory_updates_without_queuing_payload_events_and_rejects_invalid_records() {
    let mut native = Native { sequence: 0 };
    // The wire buffer can be unaligned and belongs to the callback's caller.
    let mut wire = [0u8; 15];
    wire[1..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 1]);
    wire[8..15].copy_from_slice(&[6, 5, 4, 3, 2, 1, 0]);
    let mut event = ffi::Event {
        kind: ffi::BONDS as u8,
        data: unsafe { wire.as_ptr().add(1) },
        length: 14,
        ..Default::default()
    };
    unsafe { receive(&event) };
    wire.fill(0);
    let peers = native.bonds().unwrap();
    assert_eq!(peers.len(), 2);
    assert_eq!(
        (peers[0].address, peers[0].random),
        ([1, 2, 3, 4, 5, 6], true)
    );
    assert_eq!(
        (peers[1].address, peers[1].random),
        ([6, 5, 4, 3, 2, 1], false)
    );
    assert!(native.next_event().is_none());
    let oversized =
        ((cordial_core::devices::BLE_DEVICES + 2) * std::mem::size_of::<ffi::Peer>()) as u16;
    for (length, data) in [
        (1, event.data),
        (oversized, event.data),
        (7, std::ptr::null()),
    ] {
        event.length = length;
        event.data = data;
        assert_eq!(copy_bonds(&event), Err(Error::StorageFailed));
        assert_eq!(native.bonds().unwrap(), peers);
    }
    event.length = 0;
    event.data = std::ptr::null();
    unsafe { receive(&event) };
    assert!(native.bonds().unwrap().is_empty());
    assert!(native.next_event().is_none());

    let bytes = [3, 4, 5];
    event.kind = ffi::NOTIFICATION as u8;
    event.length = bytes.len() as u16;
    event.data = bytes.as_ptr();
    event.token = 23;
    event.handle = 9;
    unsafe { receive(&event) };
    assert!(
        matches!(native.next_event(), Some(Event::Notification { token: 23, handle: 9, data, .. })
        if data.length == 3 && data.bytes[..3] == bytes)
    );

    let identity = ffi::Peer {
        address: [1; 6],
        random: 1,
    };
    let change = ffi::Event {
        kind: ffi::CACHE_CANDIDATE as u8,
        peer: identity,
        handle: 9,
        ..Default::default()
    };
    unsafe { receive(&change) };
    let broken_inventory = ffi::Event {
        kind: ffi::BONDS as u8,
        length: 1,
        ..Default::default()
    };
    unsafe { receive(&broken_inventory) };
    assert!(matches!(
        native.next_event(),
        Some(Event::CacheCandidate { peer: who, handle: Some(9) }) if who == peer(identity)
    ));
    assert!(matches!(
        native.next_event(),
        Some(Event::Failed(Error::Capacity))
    ));
    unsafe { receive(&change) };
    assert!(matches!(
        native.next_event(),
        Some(Event::CacheCandidate { peer: who, handle: Some(9) }) if who == peer(identity)
    ));
    assert!(native.next_event().is_none());
}
