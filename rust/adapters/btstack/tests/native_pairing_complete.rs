#![cfg(feature = "ffi")]
mod native_common;
use aes::cipher::{BlockCipherEncrypt, KeyInit};
use cordial_ble_hid::native::{Event, Host as _};
use native_common::*;

fn confirm(request: &[u8], response: &[u8]) -> [u8; 16] {
    let cipher = aes::Aes128::new_from_slice(&[0; 16]).unwrap();
    let mut block = aes::cipher::Block::<aes::Aes128>::default();
    for (out, value) in block[..7].iter_mut().zip(response.iter().rev()) {
        *out = *value;
    }
    for (out, value) in block[7..14].iter_mut().zip(request.iter().rev()) {
        *out = *value;
    }
    for byte in &mut block {
        *byte ^= 0x55;
    }
    cipher.encrypt_block(&mut block);
    for (out, value) in block[4..10].iter_mut().zip([2, 3, 4, 5, 6, 7]) {
        *out ^= value;
    }
    for (out, value) in block[10..].iter_mut().zip(PEER.address) {
        *out ^= value;
    }
    cipher.encrypt_block(&mut block);
    let mut result: [u8; 16] = block.into();
    result.reverse();
    result
}
#[test]
fn just_works_persists_keys_then_adopts_and_promotes_the_link() {
    let mut f = Fixture::new(Some(false));
    f.host.connect(91, PEER.into(), true).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(PEER, 0x40);
    let request = f.take_smp();
    assert_eq!(request[0], 1);
    let response = [2, 3, 0, 1, 16, 0, 1];
    f.acl(0x40, 6, &response);
    assert_eq!(f.take_smp()[0], 3);
    let mut remote_confirm = vec![3];
    remote_confirm.extend(confirm(&request, &response));
    f.acl(0x40, 6, &remote_confirm);
    assert_eq!(f.take_smp()[0], 4);
    let mut random = vec![4];
    random.extend([0x55; 16]);
    f.acl(0x40, 6, &random);
    f.until(0x2019);
    f.status(0x2019, 0);
    f.receive(&[8, 4, 0, 0x40, 0, 1]);
    let mut encryption = vec![6];
    encryption.extend([0x35; 16]);
    f.acl(0x40, 6, &encryption);
    let mut identification = vec![7, 0x34, 0x12];
    identification.extend([0x23; 8]);
    f.acl(0x40, 6, &identification);
    f.exchange_mtu(0x40, 64);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Connected {
            token: 91,
            max_output: 61
        })
    ));
    assert!(
        matches!(f.host.next_event(), Some(Event::Security { token: 91, identity, security }) if identity == PEER && security.bonded == Some(true) && security.encrypted == Some(true) && security.authenticated == Some(false))
    );
    assert_eq!(f.host.bonds().unwrap(), [PEER]);
    f.host.adopt(91).unwrap();
    f.host.promote(91);
    f.host.disconnect(91).unwrap();
    f.disconnected(0x40);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Disconnected {
            token: 91,
            error: None
        })
    ));
    assert_eq!(f.host.bonds().unwrap(), [PEER]);
    assert!(embassy_futures::block_on(f.host.export_bond(PEER)).is_ok());
    f.connect(92, PEER, 0x40);
}
