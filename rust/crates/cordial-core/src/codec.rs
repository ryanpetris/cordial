//! Byte helpers of the binary bond form native adapters exchange.
use crate::devices::Peer;
use crate::model::identifiers::Transport;
use alloc::vec::Vec;

pub struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }
    pub fn take<const N: usize>(&mut self) -> [u8; N] {
        let (head, tail) = self.0.split_first_chunk().unwrap();
        self.0 = tail;
        *head
    }
    pub fn u8(&mut self) -> u8 {
        self.take::<1>()[0]
    }
    pub fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take())
    }
    pub fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take())
    }
    pub fn peer(&mut self) -> Peer {
        let transport = if self.u8() == 1 {
            Transport::Classic
        } else {
            Transport::Ble
        };
        Peer {
            transport,
            random: self.u8() != 0,
            address: self.take(),
        }
    }
}
pub fn peer(bytes: &mut Vec<u8>, peer: Peer) {
    bytes.push(match peer.transport {
        Transport::Classic => 1,
        Transport::Ble => 2,
    });
    bytes.push(u8::from(peer.random));
    bytes.extend_from_slice(&peer.address);
}
