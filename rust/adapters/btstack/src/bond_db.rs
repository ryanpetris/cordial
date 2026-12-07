//! In-memory application bond records used by BTstack.
use crate::sys;
use core::{cell::Cell, ffi::c_int};
use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};

const RECORD_SIZE: usize = 145;
type Record = [u8; RECORD_SIZE];
type Table<const N: usize> = Mutex<CriticalSectionRawMutex, [Cell<Record>; N]>;
// Each transport reserves one bond for pairing. Persistence belongs to Storage.
static LE: Table<{ sys::NVM_NUM_DEVICE_DB_ENTRIES as usize }> =
    Mutex::new([const { Cell::new([0; RECORD_SIZE]) }; sys::NVM_NUM_DEVICE_DB_ENTRIES as usize]);
#[cfg(feature = "classic")]
static CLASSIC: Table<{ sys::NVM_NUM_LINK_KEYS as usize }> =
    Mutex::new([const { Cell::new([0; RECORD_SIZE]) }; sys::NVM_NUM_LINK_KEYS as usize]);
const _: () =
    assert!(core::mem::size_of_val(&LE) == sys::NVM_NUM_DEVICE_DB_ENTRIES as usize * RECORD_SIZE);
#[cfg(feature = "classic")]
const _: () =
    assert!(core::mem::size_of_val(&CLASSIC) == sys::NVM_NUM_LINK_KEYS as usize * RECORD_SIZE);

fn find(records: &[Cell<Record>], random: u32, address: &[u8]) -> Option<usize> {
    records.iter().position(|record| {
        let record = record.get();
        record[8] != 0 && u32::from(record[9]) == random && record[10..16] == *address
    })
}
fn empty(records: &[Cell<Record>]) -> Option<usize> {
    records.iter().position(|record| record.get()[8] == 0)
}
fn table<T>(transport: u32, f: impl FnOnce(&[Cell<Record>], usize) -> T) -> Option<T> {
    match transport {
        2 => Some(LE.lock(|records| f(records, RECORD_SIZE))),
        #[cfg(feature = "classic")]
        1 => Some(CLASSIC.lock(|records| f(records, 34))),
        _ => None,
    }
}
pub(crate) fn clear() {
    for transport in [1, 2] {
        table(transport, |records, _| {
            for record in records {
                record.set([0; RECORD_SIZE]);
            }
        });
    }
}
pub(crate) fn capacity(transport: u32) -> usize {
    match transport {
        2 => sys::NVM_NUM_DEVICE_DB_ENTRIES as usize,
        #[cfg(feature = "classic")]
        1 => sys::NVM_NUM_LINK_KEYS as usize,
        _ => 0,
    }
}
pub(crate) fn import(bytes: &[u8]) -> Option<usize> {
    let transport = u32::from(*bytes.get(8)?);
    let (index, privacy_changed) = table(transport, |records, size| {
        if bytes.len() != size {
            return None;
        }
        let index =
            find(records, u32::from(bytes[9]), &bytes[10..16]).or_else(|| empty(records))?;
        let old = records[index].get();
        let privacy_changed = transport == 2
            && (old[8] != 2
                || old[9..16] != bytes[9..16]
                || old[81] & 2 != bytes[81] & 2
                || (bytes[81] & 2 != 0 && old[109..125] != bytes[109..125]));
        let mut record = [0; RECORD_SIZE];
        record[..size].copy_from_slice(bytes);
        records[index].set(record);
        Some((index, privacy_changed))
    })??;
    if privacy_changed {
        unsafe { sys::gap_load_resolving_list_from_le_device_db() };
    }
    Some(index)
}
pub(crate) fn export(
    transport: u32,
    random: u32,
    address: &[u8; 6],
    bytes: &mut Record,
) -> Option<usize> {
    table(transport, |records, size| {
        let record = records[find(records, random, address)?].get();
        bytes[..size].copy_from_slice(&record[..size]);
        bytes[16] = 1;
        Some(size)
    })?
}

// Each exported signature is checked against the configured BTstack headers.
macro_rules! export {
    (fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty $body:block) => {
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $name($($arg: $ty),*) -> $ret $body
        const _: unsafe extern "C" fn($($ty),*) -> $ret = sys::$name;
    };
}
export! {
    fn le_device_db_init() -> () {}
}
export! {
    fn le_device_db_set_local_bd_addr(_address: *mut u8) -> () {}
}
export! {
    fn le_device_db_dump() -> () {}
}
export! {
    fn le_device_db_count() -> c_int {
        LE.lock(|records| records.iter().filter(|r| r.get()[8] != 0).count() as c_int)
    }
}
export! {
    fn le_device_db_max_count() -> c_int {
        capacity(2) as c_int
    }
}
export! {
    fn le_device_db_add(kind: c_int, address: *mut u8, irk: *mut u8) -> c_int {
        let address = unsafe { core::slice::from_raw_parts(address, 6) };
        LE.lock(|records| {
            let Some(index) = find(records, kind as u32, address).or_else(|| empty(records)) else {
                return -1;
            };
            let mut record = [0; RECORD_SIZE];
            record[8] = 2;
            record[9] = kind as u8;
            record[10..16].copy_from_slice(address);
            if !irk.is_null() {
                let irk = unsafe { core::slice::from_raw_parts(irk, 16) };
                if irk.iter().any(|byte| *byte != 0) {
                    record[81] = 2;
                    record[109..125].copy_from_slice(irk);
                }
            }
            records[index].set(record);
            index as c_int
        })
    }
}
export! {
    fn le_device_db_info(index: c_int, kind: *mut c_int, address: *mut u8, irk: *mut u8) -> () {
        let record = LE
            .lock(|records| records.get(index as usize).map(Cell::get))
            .unwrap_or([0; RECORD_SIZE]);
        let valid = record[8] != 0;
        unsafe {
            if !kind.is_null() {
                *kind = if valid {
                    record[9].into()
                } else {
                    sys::BD_ADDR_TYPE_UNKNOWN as c_int
                };
            }
            if !address.is_null() {
                core::ptr::copy_nonoverlapping(
                    if valid {
                        record[10..16].as_ptr()
                    } else {
                        [0; 6].as_ptr()
                    },
                    address,
                    6,
                );
            }
            if !irk.is_null() {
                core::ptr::copy_nonoverlapping(
                    if valid {
                        record[109..125].as_ptr()
                    } else {
                        [0; 16].as_ptr()
                    },
                    irk,
                    16,
                );
            }
        }
    }
}
export! {
    fn le_device_db_encryption_set(
        index: c_int,
        ediv: u16,
        rand: *mut u8,
        ltk: *mut u8,
        size: c_int,
        auth: c_int,
        authorized: c_int,
        sc: c_int,
    ) -> () {
        LE.lock(|records| {
            let Some(slot) = records.get(index as usize) else {
                return;
            };
            let mut record = slot.get();
            let p = &mut record[81..];
            p[0] = (p[0] & 6)
                | 1
                | (u8::from(auth != 0) << 3)
                | (u8::from(authorized != 0) << 4)
                | (u8::from(sc != 0) << 5);
            p[1] = size as u8;
            p[2..4].copy_from_slice(&ediv.to_le_bytes());
            unsafe {
                p[4..12].copy_from_slice(core::slice::from_raw_parts(rand, 8));
                p[12..28].copy_from_slice(core::slice::from_raw_parts(ltk, 16));
            }
            slot.set(record);
        });
    }
}
export! {
    fn le_device_db_encryption_get(
        index: c_int,
        ediv: *mut u16,
        rand: *mut u8,
        ltk: *mut u8,
        size: *mut c_int,
        auth: *mut c_int,
        authorized: *mut c_int,
        sc: *mut c_int,
    ) -> () {
        let Some(record) = LE.lock(|records| records.get(index as usize).map(Cell::get)) else {
            return;
        };
        let p = &record[81..];
        unsafe {
            if !ediv.is_null() {
                *ediv = u16::from_le_bytes([p[2], p[3]]);
            }
            if !rand.is_null() {
                core::ptr::copy_nonoverlapping(p[4..12].as_ptr(), rand, 8);
            }
            if !ltk.is_null() {
                core::ptr::copy_nonoverlapping(p[12..28].as_ptr(), ltk, 16);
            }
            if !size.is_null() {
                *size = p[1].into();
            }
            if !auth.is_null() {
                *auth = c_int::from(p[0] & 8 != 0);
            }
            if !authorized.is_null() {
                *authorized = c_int::from(p[0] & 16 != 0);
            }
            if !sc.is_null() {
                *sc = c_int::from(p[0] & 32 != 0);
            }
        }
    }
}
export! {
    fn le_device_db_remove(index: c_int) -> () {
        LE.lock(|records| {
            if let Some(record) = records.get(index as usize) {
                record.set([0; RECORD_SIZE]);
            }
        });
    }
}

#[cfg(feature = "classic")]
mod classic {
    use super::*;
    unsafe extern "C" fn noop() {}
    unsafe extern "C" fn local(_: *mut u8) {}
    unsafe extern "C" fn get(
        address: *mut u8,
        key: *mut u8,
        kind: *mut sys::link_key_type_t,
    ) -> c_int {
        let address = unsafe { core::slice::from_raw_parts(address, 6) };
        let Some(record) =
            CLASSIC.lock(|records| find(records, 0, address).map(|i| records[i].get()))
        else {
            return 0;
        };
        unsafe {
            core::ptr::copy_nonoverlapping(record[17..33].as_ptr(), key, 16);
            *kind = record[33].into();
        }
        1
    }
    unsafe extern "C" fn put(address: *mut u8, key: *mut u8, kind: sys::link_key_type_t) {
        let address = unsafe { core::slice::from_raw_parts(address, 6) };
        CLASSIC.lock(|records| {
            let Some(i) = find(records, 0, address).or_else(|| empty(records)) else {
                return;
            };
            let mut record = records[i].get();
            record[8] = 1;
            record[10..16].copy_from_slice(address);
            record[17..33].copy_from_slice(unsafe { core::slice::from_raw_parts(key, 16) });
            record[33] = kind as u8;
            records[i].set(record);
        });
    }
    unsafe extern "C" fn delete(address: *mut u8) {
        let address = unsafe { core::slice::from_raw_parts(address, 6) };
        CLASSIC.lock(|records| {
            if let Some(i) = find(records, 0, address) {
                records[i].set([0; RECORD_SIZE]);
            }
        });
    }
    unsafe extern "C" fn init(it: *mut sys::btstack_link_key_iterator_t) -> c_int {
        unsafe {
            (*it).context = core::ptr::null_mut();
        }
        1
    }
    unsafe extern "C" fn next(
        it: *mut sys::btstack_link_key_iterator_t,
        address: *mut u8,
        key: *mut u8,
        kind: *mut sys::link_key_type_t,
    ) -> c_int {
        CLASSIC.lock(|records| {
            let mut index = unsafe { (*it).context as usize };
            while let Some(slot) = records.get(index) {
                index += 1;
                unsafe {
                    (*it).context = index as *mut core::ffi::c_void;
                }
                let record = slot.get();
                if record[8] == 0 {
                    continue;
                }
                unsafe {
                    core::ptr::copy_nonoverlapping(record[10..16].as_ptr(), address, 6);
                    core::ptr::copy_nonoverlapping(record[17..33].as_ptr(), key, 16);
                    *kind = record[33].into();
                }
                return 1;
            }
            0
        })
    }
    unsafe extern "C" fn done(_: *mut sys::btstack_link_key_iterator_t) {}
    pub(crate) static API: sys::btstack_link_key_db_t = sys::btstack_link_key_db_t {
        open: Some(noop),
        set_local_bd_addr: Some(local),
        close: Some(noop),
        get_link_key: Some(get),
        put_link_key: Some(put),
        delete_link_key: Some(delete),
        iterator_init: Some(init),
        iterator_get_next: Some(next),
        iterator_done: Some(done),
    };
}
#[cfg(feature = "classic")]
pub(crate) use classic::API as LINK_KEY_DB;

#[cfg(test)]
mod tests;
