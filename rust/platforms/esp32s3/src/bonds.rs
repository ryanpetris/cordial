//! Bond callbacks run only on the NimBLE host task. No key bytes cross to a
//! different task except through the application's existing bond event queue.
use cordial_esp_platform::bonds::{Address, Direction, Error, Security, Store};
use esp_idf_sys::platform as sys;
use std::sync::Mutex;

pub const CAPACITY: usize = sys::MYNEWT_VAL_BLE_STORE_MAX_BONDS as usize;
static BONDS: Mutex<Store<CAPACITY>> = Mutex::new(Store::new());
pub fn with<R>(f: impl FnOnce(&Store<CAPACITY>) -> R) -> R {
    f(&BONDS.lock().unwrap())
}
pub fn with_mut<R>(f: impl FnOnce(&mut Store<CAPACITY>) -> R) -> R {
    f(&mut BONDS.lock().unwrap())
}
pub fn address(value: sys::ble_addr_t) -> Address {
    Address {
        kind: value.type_,
        bytes: value.val,
    }
}
pub fn native(value: Address) -> sys::ble_addr_t {
    sys::ble_addr_t {
        type_: value.kind,
        val: value.bytes,
    }
}
fn direction(kind: i32) -> Option<Direction> {
    match kind as u32 {
        sys::BLE_STORE_OBJ_TYPE_OUR_SEC => Some(Direction::Local),
        sys::BLE_STORE_OBJ_TYPE_PEER_SEC => Some(Direction::Peer),
        _ => None,
    }
}
pub fn status(result: Result<(), Error>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(Error::Invalid) => sys::BLE_HS_EINVAL as i32,
        Err(Error::Capacity) => sys::BLE_HS_ENOMEM as i32,
        Err(Error::Missing) => sys::BLE_HS_ENOENT as i32,
    }
}
pub fn security(value: Security) -> sys::ble_store_value_sec {
    let mut out = sys::ble_store_value_sec {
        peer_addr: native(value.address),
        key_size: value.key_size,
        ediv: value.ediv,
        rand_num: value.random,
        ltk: value.ltk,
        irk: value.irk,
        csrk: value.csrk,
        sign_counter: value.counter,
        ..Default::default()
    };
    out.set_ltk_present(value.flags & 1);
    out.set_irk_present((value.flags >> 1) & 1);
    out.set_csrk_present((value.flags >> 2) & 1);
    out.set_authenticated(u32::from((value.flags >> 3) & 1));
    out.set_sc((value.flags >> 5) & 1);
    out
}
pub unsafe extern "C" fn cordial_bonds_read(
    kind: i32,
    key: *const sys::ble_store_key,
    out: *mut sys::ble_store_value,
) -> i32 {
    let Some(direction) = direction(kind) else {
        return unsafe { sys::ble_store_config_read(kind, key, out) };
    };
    let key = unsafe { (*key).sec };
    let peer =
        (key.peer_addr.type_ != 0 || key.peer_addr.val != [0; 6]).then(|| address(key.peer_addr));
    with(|b| match b.read(direction, peer, key.idx.into()) {
        Ok(value) => {
            unsafe {
                *out = sys::ble_store_value {
                    sec: security(value),
                };
            }
            0
        }
        Err(error) => status(Err(error)),
    })
}
pub unsafe extern "C" fn cordial_bonds_write(kind: i32, value: *const sys::ble_store_value) -> i32 {
    let Some(direction) = direction(kind) else {
        return unsafe { sys::ble_store_config_write(kind, value) };
    };
    let value = unsafe { &(*value).sec };
    let flags = value.ltk_present()
        | value.irk_present() << 1
        | value.csrk_present() << 2
        | (value.authenticated() as u8) << 3
        | value.sc() << 5;
    with_mut(|b| {
        status(b.write(
            direction,
            &Security {
                address: address(value.peer_addr),
                flags,
                key_size: value.key_size,
                ediv: value.ediv,
                random: value.rand_num,
                ltk: value.ltk,
                irk: value.irk,
                csrk: value.csrk,
                counter: value.sign_counter,
            },
        ))
    })
}
pub unsafe extern "C" fn cordial_bonds_delete(kind: i32, key: *const sys::ble_store_key) -> i32 {
    let Some(direction) = direction(kind) else {
        return unsafe { sys::ble_store_config_delete(kind, key) };
    };
    let peer = address(unsafe { (*key).sec.peer_addr });
    with_mut(|b| status(b.delete(direction, peer)))
}
