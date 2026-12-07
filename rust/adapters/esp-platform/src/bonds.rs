//! NimBLE's in-memory view of the application's portable bond records.
pub const RECORD_BYTES: usize = 145;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Address {
    pub kind: u8,
    /// Bluetooth byte order, least significant byte first.
    pub bytes: [u8; 6],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Capacity,
    Missing,
}

#[derive(Clone, Copy)]
pub enum Direction {
    Local,
    Peer,
}
impl Direction {
    fn offset(self) -> usize {
        match self {
            Self::Local => 17,
            Self::Peer => 81,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Security {
    pub address: Address,
    pub flags: u8,
    pub key_size: u8,
    pub ediv: u16,
    pub random: u64,
    /// NimBLE key byte order, least significant byte first.
    pub ltk: [u8; 16],
    pub irk: [u8; 16],
    pub csrk: [u8; 16],
    pub counter: u32,
}

pub struct Store<const N: usize> {
    records: [[u8; RECORD_BYTES]; N],
    // A repeat-pair callback can remove host keys while the controller retains
    // the IRK. Keep its identity until the live link is gone.
    dirty: [Option<Address>; N],
}
impl<const N: usize> Default for Store<N> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const N: usize> Store<N> {
    pub const fn new() -> Self {
        Self {
            records: [[0; RECORD_BYTES]; N],
            dirty: [None; N],
        }
    }
    pub fn clear(&mut self) {
        self.records.fill([0; RECORD_BYTES]);
        self.dirty.fill(None);
    }
    pub fn dirty(&self, address: Address) -> bool {
        self.dirty.contains(&Some(address))
    }
    pub fn mark_dirty(&mut self, address: Address) -> Result<(), Error> {
        if !self.dirty(address) {
            *self
                .dirty
                .iter_mut()
                .find(|p| p.is_none())
                .ok_or(Error::Capacity)? = Some(address);
        }
        Ok(())
    }
    pub fn clean(&mut self, address: Address) {
        if let Some(p) = self.dirty.iter_mut().find(|p| **p == Some(address)) {
            *p = None;
        }
    }
    fn find(&self, address: Address) -> Option<usize> {
        self.records
            .iter()
            .position(|r| r[8] != 0 && record_address(r) == address)
    }
    fn slot(&self, address: Address) -> Result<usize, Error> {
        self.find(address)
            .or_else(|| self.records.iter().position(|r| r[8] == 0))
            .ok_or(Error::Capacity)
    }
    pub fn import(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let record: &[u8; RECORD_BYTES] = bytes.try_into().map_err(|_| Error::Invalid)?;
        if record[8] != 2 || record[9] > 1 {
            return Err(Error::Invalid);
        }
        let slot = self.slot(record_address(record))?;
        self.records[slot] = *record;
        Ok(())
    }
    pub fn export(&self, address: Address, out: &mut [u8; RECORD_BYTES]) -> Result<(), Error> {
        *out = self.records[self.find(address).ok_or(Error::Missing)?];
        out[16] = 1;
        Ok(())
    }
    pub fn peers(&self) -> impl Iterator<Item = Address> + '_ {
        self.records
            .iter()
            .filter(|r| r[8] != 0)
            .map(record_address)
    }
    pub fn same_privacy(&self, bytes: &[u8]) -> bool {
        let Ok(record) = <&[u8; RECORD_BYTES]>::try_from(bytes) else {
            return false;
        };
        if record[8] != 2 {
            return false;
        }
        let Some(slot) = self.find(record_address(record)) else {
            return false;
        };
        let saved = &self.records[slot];
        saved[81] & 2 == record[81] & 2
            && (record[81] & 2 == 0 || saved[109..125] == record[109..125])
    }
    pub fn resolve(
        &self,
        raw: [u8; 6],
        mut matches: impl FnMut(&[u8; 16], &[u8; 6]) -> bool,
    ) -> Option<Address> {
        if raw[5] & 0xc0 != 0x40 {
            return None;
        }
        self.records
            .iter()
            .find(|r| r[8] != 0 && r[81] & 2 != 0 && matches(r[109..125].try_into().unwrap(), &raw))
            .map(record_address)
    }
    pub fn read(
        &self,
        direction: Direction,
        address: Option<Address>,
        skip: usize,
    ) -> Result<Security, Error> {
        let offset = direction.offset();
        let r = self
            .records
            .iter()
            .filter(|r| {
                r[8] != 0 && r[offset] & 7 != 0 && address.is_none_or(|a| record_address(r) == a)
            })
            .nth(skip)
            .ok_or(Error::Missing)?;
        let p = &r[offset..offset + 64];
        Ok(Security {
            address: record_address(r),
            flags: p[0],
            key_size: p[1],
            ediv: u16::from_le_bytes(p[2..4].try_into().unwrap()),
            random: u64::from_be_bytes(p[4..12].try_into().unwrap()),
            ltk: reversed(p[12..28].try_into().unwrap()),
            irk: reversed(p[28..44].try_into().unwrap()),
            csrk: reversed(p[44..60].try_into().unwrap()),
            counter: u32::from_le_bytes(p[60..64].try_into().unwrap()),
        })
    }
    pub fn write(&mut self, direction: Direction, value: &Security) -> Result<(), Error> {
        let slot = self.slot(value.address)?;
        let offset = direction.offset();
        let irk = reversed(value.irk);
        if matches!(direction, Direction::Peer)
            && self.records[slot][81] & 2 != 0
            && (value.flags & 2 == 0 || self.records[slot][109..125] != irk)
        {
            self.mark_dirty(value.address)?;
        }
        let r = &mut self.records[slot];
        r[8] = 2;
        r[9] = value.address.kind;
        r[10..16].copy_from_slice(&reversed(value.address.bytes));
        let p = &mut r[offset..offset + 64];
        p[0] = value.flags & 47;
        p[1] = value.key_size;
        p[2..4].copy_from_slice(&value.ediv.to_le_bytes());
        p[4..12].copy_from_slice(&value.random.to_be_bytes());
        p[12..28].copy_from_slice(&reversed(value.ltk));
        p[28..44].copy_from_slice(&irk);
        p[44..60].copy_from_slice(&reversed(value.csrk));
        p[60..64].copy_from_slice(&value.counter.to_le_bytes());
        Ok(())
    }
    pub fn delete(&mut self, direction: Direction, address: Address) -> Result<(), Error> {
        let slot = self.find(address).ok_or(Error::Missing)?;
        let r = &mut self.records[slot];
        let offset = direction.offset();
        if r[offset] & 7 == 0 {
            return Err(Error::Missing);
        }
        r[offset..offset + 64].fill(0);
        if (r[17] | r[81]) & 7 == 0 {
            r.fill(0);
        }
        Ok(())
    }
}
pub fn record_address(record: &[u8; RECORD_BYTES]) -> Address {
    Address {
        kind: record[9],
        bytes: reversed(record[10..16].try_into().unwrap()),
    }
}
fn reversed<const N: usize>(mut bytes: [u8; N]) -> [u8; N] {
    bytes.reverse();
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record() -> [u8; RECORD_BYTES] {
        let mut r = [0; RECORD_BYTES];
        r[0] = 77;
        r[8] = 2;
        r[9] = 1;
        r[16] = 1;
        r[10..16].copy_from_slice(&[0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5]);
        let p = &mut r[81..];
        p[0] = 47;
        p[1] = 16;
        p[2] = 0x34;
        p[3] = 0x12;
        for (i, byte) in p.iter_mut().enumerate().skip(4) {
            *byte = i as u8;
        }
        r
    }
    #[test]
    fn portable_peer_only_bonds_inventory_conversion_and_deletion() {
        let mut store = Store::<9>::new();
        let mut r = record();
        let address = record_address(&r);
        assert!(!store.same_privacy(&r));
        assert_eq!(store.import(&r), Ok(()));
        assert!(store.same_privacy(&r));
        r[0] += 1;
        assert!(store.same_privacy(&r));
        r[0] -= 1;
        r[109] += 1;
        assert!(!store.same_privacy(&r));
        r[109] -= 1;
        assert_eq!(store.peers().count(), 1);
        assert_eq!(store.peers().next(), Some(address));
        assert_eq!(
            store.read(Direction::Local, Some(address), 0).err(),
            Some(Error::Missing)
        );
        let value = store.read(Direction::Peer, Some(address), 0).unwrap();
        assert_eq!((value.ediv, value.random), (0x1234, 0x0405060708090a0b));
        assert_eq!((value.ltk[0], value.irk[0], value.csrk[0]), (27, 43, 59));
        assert_eq!(value.counter, 0x3f3e3d3c);
        assert_eq!(store.write(Direction::Peer, &value), Ok(()));
        let mut out = [0; RECORD_BYTES];
        assert_eq!(store.export(address, &mut out), Ok(()));
        assert_eq!(out, r);
        assert_eq!(store.delete(Direction::Local, address), Err(Error::Missing));
        assert_eq!(store.mark_dirty(address), Ok(()));
        assert_eq!(store.delete(Direction::Peer, address), Ok(()));
        assert!(store.dirty(address));
        assert_eq!(store.delete(Direction::Peer, address), Err(Error::Missing));
        assert_eq!(store.peers().count(), 0);
        store.clean(address);
        assert!(!store.dirty(address));
        r.copy_within(81..145, 17);
        store.import(&r).unwrap();
        store.delete(Direction::Local, address).unwrap();
        assert_eq!(store.delete(Direction::Local, address), Err(Error::Missing));
        store.delete(Direction::Peer, address).unwrap();
        for i in 0..9 {
            r[15] = i;
            store.import(&r).unwrap();
        }
        r[15] = 9;
        assert_eq!(store.import(&r), Err(Error::Capacity));
        assert_eq!(store.peers().count(), 9);
        assert!(store.read(Direction::Peer, None, 8).is_ok());
        assert_eq!(
            store.read(Direction::Peer, None, 9).err(),
            Some(Error::Missing)
        );
        store.clear();
        assert_eq!(store.peers().count(), 0);
        assert!(!store.same_privacy(&r));
    }
    #[test]
    fn dirty_privacy_survives_host_key_deletion_without_consuming_slots() {
        let mut store = Store::<2>::new();
        let mut r = record();
        let address = record_address(&r);
        store.import(&r).unwrap();
        let mut value = store.read(Direction::Peer, Some(address), 0).unwrap();
        value.irk[0] ^= 1;
        store.write(Direction::Peer, &value).unwrap();
        assert!(store.dirty(address));
        store.delete(Direction::Peer, address).unwrap();
        assert!(store.dirty(address));
        assert_eq!(
            store.export(address, &mut [0; RECORD_BYTES]),
            Err(Error::Missing)
        );
        for i in 0..2 {
            r[15] = i;
            store.import(&r).unwrap();
        }
        store.clean(address);
        assert!(!store.dirty(address));
        assert_eq!(store.peers().count(), 2);
        store.clear();
        store.import(&record()).unwrap();
        let mut value = store.read(Direction::Peer, Some(address), 0).unwrap();
        value.flags &= !2;
        store.write(Direction::Peer, &value).unwrap();
        assert!(store.dirty(address));
        assert_eq!(
            store.read(Direction::Peer, Some(address), 0).unwrap().flags & 2,
            0
        );
        store.mark_dirty(address).unwrap();
        let second = Address {
            kind: 0,
            bytes: [1; 6],
        };
        store.mark_dirty(second).unwrap();
        assert_eq!(
            store.mark_dirty(Address {
                kind: 0,
                bytes: [2; 6]
            }),
            Err(Error::Capacity)
        );
        store.clean(second);
        store
            .mark_dirty(Address {
                kind: 0,
                bytes: [2; 6],
            })
            .unwrap();
    }
    #[test]
    fn private_scan_resolution_preserves_record_and_on_air_address() {
        let mut store = Store::<2>::new();
        let r = record();
        store.import(&r).unwrap();
        let raw = [0, 0, 0, 0, 0, 0x40];
        assert_eq!(
            store.resolve(raw, |irk, p| irk[0] == 28 && p == &raw),
            Some(record_address(&r))
        );
        assert_eq!(store.resolve(raw, |_, _| false), None);
        assert_eq!(
            store.resolve([0; 6], |_, _| panic!("not a private address")),
            None
        );
        let mut out = [0; RECORD_BYTES];
        store.export(record_address(&r), &mut out).unwrap();
        assert_eq!(r, out);
        let mut no_irk = r;
        no_irk[81] &= !2;
        store.import(&no_irk).unwrap();
        assert_eq!(store.resolve(raw, |_, _| panic!("no identity key")), None);
    }
    #[test]
    fn invalid_import_leaves_existing_record_unchanged() {
        let mut store = Store::<1>::new();
        let r = record();
        store.import(&r).unwrap();
        for bytes in [&r[..144], &r[..0]] {
            assert_eq!(store.import(bytes), Err(Error::Invalid));
        }
        for (offset, value) in [(8, 1), (9, 2)] {
            let mut invalid = r;
            invalid[offset] = value;
            assert_eq!(store.import(&invalid), Err(Error::Invalid));
        }
        let mut out = [0; RECORD_BYTES];
        store.export(record_address(&r), &mut out).unwrap();
        assert_eq!(out, r);
    }
}
