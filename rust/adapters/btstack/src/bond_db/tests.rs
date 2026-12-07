use super::*;
use crate::native::fixture::{Fixture, PEER};
use cordial_core::bonds::{Bond, Keys, Security};

#[test]
fn bond_records_and_callbacks() {
    if std::env::var_os("CORDIAL_BOND_DB_TEST").is_none() {
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "bond_db::tests::bond_records_and_callbacks"])
                .env("CORDIAL_BOND_DB_TEST", "1")
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    let _fixture = Fixture::new(Some(false));
    let security = Security {
        flags: 63,
        key_size: 16,
        ediv: 0x1234,
        rand: [3; 8],
        ltk: [4; 16],
        irk: [5; 16],
        ..Security::default()
    };
    let mut bond = Bond {
        owner: 9,
        identity: PEER,
        complete: true,
        keys: Keys::Ble {
            local: security.clone(),
            peer: security,
        },
    };
    let bytes = bond.encode().unwrap();
    assert_eq!(import(&bytes), Some(0));
    let mut output = [0; RECORD_SIZE];
    assert_eq!(export(2, 0, &PEER.address, &mut output), Some(RECORD_SIZE));
    assert!(output.as_slice() == bytes);
    assert!(import(&[]).is_none());
    assert!(import(&bytes[..144]).is_none());
    let mut invalid = bytes.clone();
    invalid[8] = 3;
    assert!(import(&invalid).is_none());
    assert!(export(3, 0, &PEER.address, &mut output).is_none());
    assert!(export(2, 1, &PEER.address, &mut output).is_none());
    for index in 1..capacity(2) {
        bond.identity.address[0] = index as u8 + 10;
        assert_eq!(import(&bond.encode().unwrap()), Some(index));
    }
    bond.identity.address[0] = 250;
    assert!(import(&bond.encode().unwrap()).is_none());
    assert_eq!(import(&bytes), Some(0));
    unsafe {
        assert_eq!(sys::le_device_db_count(), capacity(2) as c_int);
        let mut ediv = 0;
        let mut rand = [0; 8];
        let mut key = [0; 16];
        let (mut size, mut auth, mut authorized, mut sc) = (0, 0, 0, 0);
        sys::le_device_db_encryption_get(
            0,
            &mut ediv,
            rand.as_mut_ptr(),
            key.as_mut_ptr(),
            &mut size,
            &mut auth,
            &mut authorized,
            &mut sc,
        );
        assert_eq!((ediv, size, auth, authorized, sc), (0x1234, 16, 1, 1, 1));
        assert!(rand == [3; 8] && key == [4; 16]);
        sys::le_device_db_encryption_set(
            0,
            0x4321,
            [6; 8].as_mut_ptr(),
            [7; 16].as_mut_ptr(),
            12,
            0,
            1,
            0,
        );
        export(2, 0, &PEER.address, &mut output).unwrap();
        assert_eq!(&output[81..85], &[23, 12, 0x21, 0x43]);
        assert!(output[85..93] == [6; 8] && output[93..109] == [7; 16]);
        assert!(output[..81] == bytes[..81] && output[109..] == bytes[109..]);
        sys::le_device_db_encryption_get(
            -1,
            &mut ediv,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            &mut size,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
        );
        assert_eq!((ediv, size), (0x1234, 16));
        sys::le_device_db_remove(-1);
        sys::le_device_db_remove(0);
        let mut kind = 0;
        let mut address = [1; 6];
        sys::le_device_db_info(0, &mut kind, address.as_mut_ptr(), key.as_mut_ptr());
        assert_eq!(kind, sys::BD_ADDR_TYPE_UNKNOWN as c_int);
        assert!(address == [0; 6] && key == [0; 16]);
        assert!(export(2, 0, &PEER.address, &mut output).is_none());
        assert_eq!(
            sys::le_device_db_add(0, address.as_mut_ptr(), core::ptr::null_mut()),
            0
        );
        assert_eq!(
            sys::le_device_db_add(0, address.as_mut_ptr(), [0; 16].as_mut_ptr()),
            0
        );
        export(2, 0, &address, &mut output).unwrap();
        assert_eq!(output[81], 0);
    }
    #[cfg(feature = "classic")]
    unsafe {
        let db = &LINK_KEY_DB;
        let mut address = PEER.address;
        let mut key = [8; 16];
        let kind = sys::AUTHENTICATED_COMBINATION_KEY_GENERATED_FROM_P256;
        db.put_link_key.unwrap()(address.as_mut_ptr(), key.as_mut_ptr(), kind);
        assert_eq!(export(1, 0, &address, &mut output), Some(34));
        assert!(output[17..33] == key);
        assert_eq!(output[33], kind as u8);
        clear();
        assert_eq!(import(&output[..34]), Some(0));
        let mut read_kind = 0;
        let mut read_key = [0; 16];
        assert_eq!(
            db.get_link_key.unwrap()(address.as_mut_ptr(), read_key.as_mut_ptr(), &mut read_kind),
            1
        );
        assert!(read_key == key && read_kind == kind);
        let mut it = sys::btstack_link_key_iterator_t {
            context: core::ptr::null_mut(),
        };
        assert_eq!(db.iterator_init.unwrap()(&mut it), 1);
        let mut read_address = [0; 6];
        assert_eq!(
            db.iterator_get_next.unwrap()(
                &mut it,
                read_address.as_mut_ptr(),
                read_key.as_mut_ptr(),
                &mut read_kind
            ),
            1
        );
        assert!(read_address == address && read_key == key && read_kind == kind);
        assert_eq!(
            db.iterator_get_next.unwrap()(
                &mut it,
                read_address.as_mut_ptr(),
                read_key.as_mut_ptr(),
                &mut read_kind
            ),
            0
        );
        db.iterator_done.unwrap()(&mut it);
        db.delete_link_key.unwrap()(address.as_mut_ptr());
        assert_eq!(
            db.get_link_key.unwrap()(address.as_mut_ptr(), read_key.as_mut_ptr(), &mut read_kind),
            0
        );
    }
    clear();
    assert_eq!(unsafe { sys::le_device_db_count() }, 0);
}
