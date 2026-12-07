#![cfg(feature = "ffi")]
mod native_common;
use aes::cipher::{BlockCipherEncrypt, KeyInit};
use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::bonds::{Bond, Keys, Security};
use native_common::*;

#[test]
fn incoming_private_addresses_require_a_resolved_bonded_identity() {
    let mut f = Fixture::new(Some(false));
    embassy_futures::block_on(f.host.import_bond(&Bond {
        owner: 1,
        identity: PEER,
        complete: true,
        keys: Keys::Ble {
            local: Security::default(),
            peer: Security {
                flags: 3,
                key_size: 16,
                ltk: [0x35; 16],
                irk: [0x25; 16],
                ediv: 0x1234,
                rand: [0x23; 8],
                ..Security::default()
            },
        },
    }))
    .unwrap();
    let mut block = aes::Block::default();
    block[13..].copy_from_slice(&[0x41, 2, 3]);
    aes::Aes128::new_from_slice(&[0x25; 16])
        .unwrap()
        .encrypt_block(&mut block);
    let mut private = PEER;
    private.random = true;
    private.address[..3].copy_from_slice(&[0x41, 2, 3]);
    private.address[3..].copy_from_slice(&block[13..]);
    f.host.reconnect(&[PEER.into()]).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(private, 0x40);
    f.until(0x2019);
    let attempt = match f.host.next_event() {
        Some(Event::Incoming { attempt, peer }) => {
            assert_eq!(peer, PEER);
            attempt
        }
        _ => panic!("resolved incoming offer"),
    };
    f.host.incoming(attempt, Some(101)).unwrap();
    f.host.reconnect(&[]).unwrap();
    f.status(0x2019, 0);
    f.receive(&[8, 4, 0, 0x40, 0, 1]);
    f.exchange_mtu(0x40, 64);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Connected { token: 101, .. })
    ));
    assert!(
        matches!(f.host.next_event(), Some(Event::Security { identity, .. }) if identity == PEER)
    );
    while f.host.next_event().is_some() {}
    f.host.disconnect(101).unwrap();
    f.disconnected(0x40);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Disconnected {
            token: 101,
            error: None
        })
    ));

    private.address[5] ^= 1;
    f.host.reconnect(&[PEER.into()]).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(private, 0x40);
    f.disconnected(0x40);
    assert!(f.host.next_event().is_none());
    assert_eq!(f.host.bonds().unwrap(), [PEER]);
}
