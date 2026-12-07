//! Controller privacy changes preserve host keys until controller removal succeeds.
use crate::bonds::{Address, RECORD_BYTES, Security, record_address};
use crate::radio::codes::*;

pub trait Backend {
    fn live(&mut self, peer: Address) -> bool;
    fn dirty(&mut self, peer: Address) -> bool;
    fn read(&mut self, peer: Address) -> Result<Security, i32>;
    fn remove_controller(&mut self, peer: Address) -> i32;
    fn delete_host(&mut self, peer: Address) -> i32;
    fn clean(&mut self, peer: Address);
    fn mark_dirty(&mut self, peer: Address) -> i32;
    fn same_privacy(&mut self, bytes: &[u8]) -> bool;
    fn import(&mut self, bytes: &[u8]) -> i32;
    fn install_controller(&mut self, value: &Security) -> i32;
    fn stop_scan(&mut self) -> i32;
    fn inventory(&mut self, absent: Option<Address>) -> bool;
}

pub fn unpair(backend: &mut impl Backend, peer: Address) -> i32 {
    if backend.live(peer) {
        return BLE_HS_EBUSY as i32;
    }
    let has_irk = match backend.read(peer) {
        Ok(value) => value.flags & 2 != 0,
        Err(status) if status == BLE_HS_ENOENT as i32 => false,
        Err(status) => return status,
    };
    if backend.dirty(peer) || has_irk {
        let status = backend.remove_controller(peer);
        if status != 0 && status != (BLE_HS_ERR_HCI_BASE + BLE_ERR_UNK_CONN_ID) as i32 {
            return status;
        }
    }
    let status = backend.delete_host(peer);
    if status == 0 {
        backend.clean(peer);
    }
    status
}
pub fn changes(backend: &mut impl Backend, peer: Address, bytes: Option<&[u8]>) -> bool {
    if let Some(bytes) = bytes {
        let Ok(record) = <&[u8; RECORD_BYTES]>::try_from(bytes) else {
            return false;
        };
        if record[8] != 2 || record[9] > 1 {
            return false;
        }
        let peer = record_address(record);
        (!backend.same_privacy(bytes) || backend.dirty(peer)) && !backend.live(peer)
    } else {
        let has_irk = match backend.read(peer) {
            Ok(value) => value.flags & 2 != 0,
            Err(status) if status == BLE_HS_ENOENT as i32 => false,
            Err(_) => return false,
        };
        backend.dirty(peer) || has_irk
    }
}
pub fn import(backend: &mut impl Backend, bytes: &[u8]) -> i32 {
    let Ok(record) = <&[u8; RECORD_BYTES]>::try_from(bytes) else {
        return BLE_HS_EBADDATA as i32;
    };
    if record[8] != 2 || record[9] > 1 {
        return BLE_HS_EBADDATA as i32;
    }
    let peer = record_address(record);
    let mut change = !backend.same_privacy(bytes) || backend.dirty(peer);
    let mut status = 0;
    if change && backend.live(peer) {
        // Keep negotiated session keys while updating the authoritative host
        // view. Controller privacy changes after this link disconnects.
        status = backend.mark_dirty(peer);
        change = false;
    }
    if change {
        status = backend.stop_scan();
        if status == 0 {
            status = unpair(backend, peer);
        }
    }
    let mut imported = false;
    if status == 0 {
        status = backend.import(bytes);
        imported = status == 0;
    }
    if status == 0 && change {
        match backend.read(peer) {
            Ok(value) => {
                if value.flags & 2 != 0 {
                    status = backend.mark_dirty(peer);
                }
                if status == 0 {
                    status = backend.install_controller(&value);
                }
                if status == 0 {
                    backend.clean(peer);
                }
            }
            Err(status) if status == BLE_HS_ENOENT as i32 => {}
            Err(error) => status = error,
        }
    }
    // Failed controller installation cannot appear complete on the next import.
    if status != 0 && change && imported {
        unpair(backend, peer);
    }
    if status == 0 && !backend.inventory(None) {
        status = BLE_HS_ESTORE_FAIL as i32;
    }
    status
}
pub fn forget(backend: &mut impl Backend, peer: Address) -> i32 {
    let mut status = backend.stop_scan();
    if status == 0 {
        status = unpair(backend, peer);
    }
    if status == 0 && !backend.inventory(Some(peer)) {
        status = BLE_HS_ESTORE_FAIL as i32;
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bonds::{Direction, Error, Store};
    struct Fake {
        store: Store<2>,
        live: bool,
        controller: bool,
        read_error: i32,
        remove_error: i32,
        delete_error: i32,
        install_error: i32,
        stop_error: i32,
        removes: usize,
        deletes: usize,
        installs: usize,
        stops: usize,
        inventories: usize,
    }
    fn status(result: Result<(), Error>) -> i32 {
        match result {
            Ok(()) => 0,
            Err(Error::Missing) => 5,
            Err(Error::Capacity) => 6,
            Err(Error::Invalid) => 3,
        }
    }
    impl Backend for Fake {
        fn live(&mut self, _: Address) -> bool {
            self.live
        }
        fn dirty(&mut self, p: Address) -> bool {
            self.store.dirty(p)
        }
        fn read(&mut self, p: Address) -> Result<Security, i32> {
            if self.read_error != 0 {
                return Err(self.read_error);
            }
            self.store
                .read(Direction::Peer, Some(p), 0)
                .map_err(|e| status(Err(e)))
        }
        fn remove_controller(&mut self, _: Address) -> i32 {
            self.removes += 1;
            if self.remove_error != 0 {
                return self.remove_error;
            }
            if !self.controller {
                return 0x202;
            }
            self.controller = false;
            0
        }
        fn delete_host(&mut self, p: Address) -> i32 {
            self.deletes += 1;
            if self.delete_error != 0 {
                return self.delete_error;
            }
            for d in [Direction::Local, Direction::Peer] {
                while self.store.delete(d, p).is_ok() {}
            }
            0
        }
        fn clean(&mut self, p: Address) {
            self.store.clean(p);
        }
        fn mark_dirty(&mut self, p: Address) -> i32 {
            status(self.store.mark_dirty(p))
        }
        fn same_privacy(&mut self, b: &[u8]) -> bool {
            self.store.same_privacy(b)
        }
        fn import(&mut self, b: &[u8]) -> i32 {
            status(self.store.import(b))
        }
        fn install_controller(&mut self, _: &Security) -> i32 {
            self.installs += 1;
            if self.install_error == 0 {
                self.controller = true;
            }
            self.install_error
        }
        fn stop_scan(&mut self) -> i32 {
            self.stops += 1;
            self.stop_error
        }
        fn inventory(&mut self, absent: Option<Address>) -> bool {
            self.inventories += 1;
            !self.store.peers().any(|p| Some(p) == absent)
        }
    }
    fn fixture() -> (Fake, [u8; RECORD_BYTES], Address) {
        let mut bytes = [0; RECORD_BYTES];
        bytes[8] = 2;
        bytes[9] = 1;
        bytes[10] = 42;
        bytes[81] = 3;
        bytes[82] = 16;
        bytes[109] = 7;
        let peer = record_address(&bytes);
        (
            Fake {
                store: Store::new(),
                live: false,
                controller: false,
                read_error: 0,
                remove_error: 0,
                delete_error: 0,
                install_error: 0,
                stop_error: 0,
                removes: 0,
                deletes: 0,
                installs: 0,
                stops: 0,
                inventories: 0,
            },
            bytes,
            peer,
        )
    }
    #[test]
    fn controller_removal_precedes_host_deletion_and_failure_is_retryable() {
        let (mut b, bytes, peer) = fixture();
        b.store.import(&bytes).unwrap();
        b.controller = true;
        b.live = true;
        assert_eq!(unpair(&mut b, peer), 15);
        assert_eq!((b.removes, b.deletes), (0, 0));
        b.live = false;
        b.remove_error = 0x20c;
        assert_eq!(unpair(&mut b, peer), 0x20c);
        assert!(b.controller && b.read(peer).is_ok());
        assert_eq!(b.deletes, 0);
        b.remove_error = 0;
        assert_eq!(unpair(&mut b, peer), 0);
        assert!(!b.controller);
        assert!(b.read(peer).is_err());
        b.mark_dirty(peer);
        b.controller = true;
        b.remove_error = 0x212;
        assert_eq!(unpair(&mut b, peer), 0x212);
        assert!(b.dirty(peer));
        b.remove_error = 0;
        b.delete_error = 28;
        assert_eq!(unpair(&mut b, peer), 28);
        assert!(!b.controller && b.dirty(peer));
        b.delete_error = 0;
        assert_eq!(unpair(&mut b, peer), 0);
        assert!(!b.dirty(peer));
        b.store.import(&bytes).unwrap();
        b.mark_dirty(peer);
        b.controller = true;
        b.read_error = 28;
        let before = (b.removes, b.deletes);
        assert_eq!(unpair(&mut b, peer), 28);
        assert_eq!((b.removes, b.deletes), before);
        assert!(b.dirty(peer) && b.controller);
    }
    #[test]
    fn imports_keep_live_keys_and_retry_failed_privacy_updates() {
        let (mut b, mut bytes, peer) = fixture();
        assert_eq!(import(&mut b, &bytes), 0);
        assert_eq!((b.deletes, b.installs, b.stops), (1, 1, 1));
        assert_eq!(import(&mut b, &bytes), 0);
        assert_eq!((b.deletes, b.installs, b.stops), (1, 1, 1));
        b.live = true;
        bytes[109] += 1;
        assert_eq!(import(&mut b, &bytes), 0);
        assert!(b.dirty(peer));
        assert_eq!((b.deletes, b.installs), (1, 1));
        b.live = false;
        assert_eq!(import(&mut b, &bytes), 0);
        assert!(!b.dirty(peer));
        assert_eq!((b.deletes, b.installs), (2, 2));
        bytes[109] += 1;
        b.install_error = 0x212;
        assert_eq!(import(&mut b, &bytes), 0x212);
        assert!(b.read(peer).is_err());
        assert!(!b.dirty(peer));
        b.install_error = 0;
        assert_eq!(import(&mut b, &bytes), 0);
        assert!(b.read(peer).is_ok());
        bytes[109] += 1;
        b.stop_error = 15;
        let before = (b.deletes, b.installs);
        assert_eq!(import(&mut b, &bytes), 15);
        assert_eq!((b.deletes, b.installs), before);
        assert!(!b.same_privacy(&bytes));
        b.stop_error = 0;
        assert_eq!(import(&mut b, &bytes), 0);
        let before = (b.deletes, b.installs);
        assert_eq!(import(&mut b, &bytes[..144]), 10);
        assert_eq!((b.deletes, b.installs), before);
        assert_eq!(forget(&mut b, peer), 0);
        assert!(b.read(peer).is_err());
    }
    #[test]
    fn privacy_changes_wait_only_when_controller_state_changes() {
        let (mut b, mut bytes, peer) = fixture();
        assert!(changes(&mut b, peer, Some(&bytes)));
        import(&mut b, &bytes);
        assert!(!changes(&mut b, peer, Some(&bytes)));
        b.mark_dirty(peer);
        assert!(changes(&mut b, peer, Some(&bytes)));
        b.live = true;
        assert!(!changes(&mut b, peer, Some(&bytes)));
        b.live = false;
        assert!(!changes(&mut b, peer, Some(&bytes[..144])));
        assert!(changes(&mut b, peer, None));
        b.store.clear();
        assert!(!changes(&mut b, peer, None));
        b.mark_dirty(peer);
        assert!(changes(&mut b, peer, None));
        b.read_error = 28;
        assert!(!changes(&mut b, peer, None));
        b.read_error = 0;
        b.store.clear();
        bytes[81] &= !2;
        import(&mut b, &bytes);
        assert!(!changes(&mut b, peer, None));
    }
}
