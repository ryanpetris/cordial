#![allow(dead_code)]
use cordial_ble_hid::native::{Event, Host as _};
use cordial_btstack::{
    native::{Host, State},
    storage::Storage,
    transport::{Io, Packet},
};
use cordial_core::{
    bonds::{Bond, Keys, Security},
    devices::Peer,
    model::identifiers::Transport,
};
use embassy_futures::block_on;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
#[path = "../common/mod.rs"]
mod common;
pub(crate) mod support {
    use std::vec::Vec;
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/cordial-core/tests/support/mod.rs"
    ));
}
pub static NOW: AtomicU64 = AtomicU64::new(0);
pub const PEER: Peer = Peer {
    address: [6, 5, 4, 3, 2, 1],
    random: false,
    transport: Transport::Ble,
};
pub struct Fixture {
    pub host: Host<support::Store>,
    pub state: &'static State<support::Store>,
    pub io: &'static Io,
    storage: &'static Storage<support::Store>,
}
impl Fixture {
    pub fn fail_storage(&self) {
        let api = Storage::<support::Store>::API;
        assert_eq!(
            unsafe { (api.store)(self.storage.context(), 0x1234, std::ptr::null(), 513) },
            -1
        );
    }
    pub fn take_packet(&self) -> Option<Packet> {
        common::take(self.io)
    }
    pub fn start() -> Self {
        let io = Box::leak(Box::new(Io::new()));
        let storage = Box::leak(Box::new(Storage::new(support::Store::default())));
        block_on(cordial_core::identity::Identity::initialize(
            &mut storage.handle(),
            [2; 6],
            || 42,
        ))
        .unwrap();
        let state = Box::leak(Box::new(State::new(
            storage,
            io,
            || NOW.load(Relaxed),
            || std::process::abort(),
        )));
        let host = unsafe { Host::new(state, None) };
        let mut f = Self {
            host,
            state,
            io,
            storage,
        };
        f.host.start().unwrap();
        f
    }
    pub fn new(concurrent: Option<bool>) -> Self {
        let mut f = Self::start();
        let io = f.io;
        let mut ready = false;
        for sequence in 0..200 {
            f.state.poll();
            while let Some(event) = f.host.next_event() {
                match event {
                    Event::Ready => ready = true,
                    _ => panic!("unexpected startup event"),
                }
            }
            let Some(packet) = common::take(io) else {
                break;
            };
            assert_eq!(packet.kind, 1);
            let opcode = u16::from_le_bytes([packet.data()[0], packet.data()[1]]);
            io.finish_outbound(true);
            f.state.poll();
            if opcode == 0x201c {
                assert!(!ready);
                if let Some(concurrent) = concurrent {
                    let mut event = [0x0e, 12, 1, 0x1c, 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                    if concurrent {
                        event[8] = 0x80;
                    }
                    common::receive(io, &event);
                } else {
                    common::receive(io, &[0x0f, 4, 1, 1, 0x1c, 0x20]);
                }
            } else {
                common::reply(io, opcode, sequence);
            }
        }
        assert!(ready, "radio never became ready");
        assert_eq!(f.host.scan_and_connect(), concurrent.unwrap_or(false));
        f
    }
    pub fn poll(&self) {
        self.state.poll();
    }
    pub fn queue_event(&self, bytes: &[u8]) {
        common::receive(self.io, bytes);
    }
    pub fn receive(&self, bytes: &[u8]) {
        self.queue_event(bytes);
        self.poll();
    }
    pub fn status(&self, opcode: u16, status: u8) {
        self.receive(&[0x0f, 4, status, 1, opcode as u8, (opcode >> 8) as u8]);
    }
    pub fn command_complete(&self, opcode: u16, status: u8) {
        self.receive(&[0x0e, 4, 1, opcode as u8, (opcode >> 8) as u8, status]);
    }
    pub fn until(&self, expected: u16) -> Vec<u8> {
        for sequence in 0..150 {
            self.poll();
            let Some(packet) = common::take(self.io) else {
                NOW.fetch_add(1, Relaxed);
                continue;
            };
            let bytes = packet.data().to_vec();
            self.io.finish_outbound(true);
            self.poll();
            assert_eq!(packet.kind, 1, "unexpected ACL packet");
            let opcode = u16::from_le_bytes([bytes[0], bytes[1]]);
            if opcode == expected {
                return bytes;
            }
            common::reply(self.io, opcode, sequence);
            self.poll();
        }
        panic!("missing command {expected:04x}");
    }
    pub fn settle(&self) {
        for sequence in 0..150 {
            self.poll();
            let Some(packet) = common::take(self.io) else {
                return;
            };
            assert_eq!(packet.kind, 1, "unexpected ACL packet");
            let opcode = u16::from_le_bytes([packet.data()[0], packet.data()[1]]);
            self.io.finish_outbound(true);
            self.poll();
            assert_ne!(opcode, 0x2019, "unexpected encryption before its deadline");
            common::reply(self.io, opcode, sequence);
        }
        panic!("controller did not settle");
    }
    pub fn bond(&mut self, peer: Peer) {
        block_on(self.host.import_bond(&Bond {
            owner: 1,
            identity: peer,
            complete: true,
            keys: Keys::Ble {
                local: Security::default(),
                peer: Security {
                    flags: 1,
                    key_size: 16,
                    ltk: [0x35; 16],
                    ediv: 0x1234,
                    rand: [0x23; 8],
                    ..Security::default()
                },
            },
        }))
        .unwrap();
    }
    pub fn connection(&self, peer: Peer, handle: u16) {
        let mut event = [
            0x3e, 19, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0, 0, 0, 1, 0,
        ];
        event[4..6].copy_from_slice(&handle.to_le_bytes());
        event[7] = u8::from(peer.random);
        let mut address = peer.address;
        address.reverse();
        event[8..14].copy_from_slice(&address);
        self.receive(&event);
    }
    pub fn encrypted(&self, handle: u16) {
        self.encrypted_mtu(handle, 64);
    }
    pub fn encrypted_mtu(&self, handle: u16, mtu: u16) {
        self.encrypt(handle);
        self.exchange_mtu(handle, mtu);
    }
    pub fn encrypt(&self, handle: u16) {
        self.until(0x2019);
        self.status(0x2019, 0);
        self.receive(&[8, 4, 0, handle as u8, (handle >> 8) as u8, 1]);
    }
    pub fn exchange_mtu(&self, handle: u16, mtu: u16) {
        self.take_mtu_request(handle);
        self.acl(handle, 4, &[3, mtu as u8, (mtu >> 8) as u8]);
    }
    pub fn take_mtu_request(&self, handle: u16) {
        for sequence in 0..100 {
            self.poll();
            let Some(packet) = common::take(self.io) else {
                NOW.fetch_add(1, Relaxed);
                continue;
            };
            let bytes = packet.data().to_vec();
            self.io.finish_outbound(true);
            self.poll();
            if packet.kind == 1 {
                let opcode = u16::from_le_bytes([bytes[0], bytes[1]]);
                common::reply(self.io, opcode, sequence);
                continue;
            }
            assert_eq!(bytes.len(), 11);
            assert_eq!(u16::from_le_bytes([bytes[0], bytes[1]]) & 0x0fff, handle);
            assert_eq!(&bytes[6..9], &[4, 0, 2]);
            assert!(u16::from_le_bytes([bytes[9], bytes[10]]) >= 23);
            self.receive(&[0x13, 5, 1, handle as u8, (handle >> 8) as u8, 1, 0]);
            return;
        }
        panic!("MTU exchange");
    }
    pub fn connect(&mut self, token: u32, peer: Peer, handle: u16) {
        self.host.connect(token, peer.into(), false).unwrap();
        let create = self.until(0x200d);
        assert_eq!(&create[16..20], &[6, 0, 6, 0]);
        self.status(0x200d, 0);
        self.connection(peer, handle);
        self.encrypted(handle);
        assert!(
            matches!(self.host.next_event(), Some(Event::Connected { token: t, max_output: 61 }) if t == token)
        );
        assert!(
            matches!(self.host.next_event(), Some(Event::Security { token: t, identity, security }) if t == token && identity == peer && security.encrypted == Some(true) && security.bonded == Some(true))
        );
        while let Some(event) = self.host.next_event() {
            assert!(matches!(event, Event::Security { token: t, .. } if t == token));
        }
    }
    pub fn cancel(&self) {
        self.until(0x200e);
        self.cancel_complete();
    }
    pub fn cancel_complete(&self) {
        self.command_complete(0x200e, 0);
        let mut cancelled = [0; 21];
        cancelled[..4].copy_from_slice(&[0x3e, 19, 1, 2]);
        self.receive(&cancelled);
    }
    pub fn disconnected(&self, handle: u16) {
        self.until(0x0406);
        self.status(0x0406, 0);
        self.receive(&[5, 4, 0, handle as u8, (handle >> 8) as u8, 0x16]);
    }
    pub fn acl(&self, handle: u16, cid: u16, bytes: &[u8]) {
        let mut packet = Packet::empty();
        packet.kind = 2;
        packet.len = (8 + bytes.len()) as u16;
        let data = packet.data_mut();
        data[..2].copy_from_slice(&(handle | 0x2000).to_le_bytes());
        data[2..4].copy_from_slice(&((4 + bytes.len()) as u16).to_le_bytes());
        data[4..6].copy_from_slice(&(bytes.len() as u16).to_le_bytes());
        data[6..8].copy_from_slice(&cid.to_le_bytes());
        data[8..].copy_from_slice(bytes);
        block_on(self.io.received(packet));
        self.poll();
    }
    pub fn att(&self, bytes: &[u8]) {
        self.acl(0x40, 4, bytes);
    }
    pub fn take_att(&self) -> Vec<u8> {
        for sequence in 0..100 {
            self.poll();
            let packet = common::take(self.io).expect("ATT request");
            let bytes = packet.data().to_vec();
            self.io.finish_outbound(true);
            self.poll();
            if packet.kind == 1 {
                let opcode = u16::from_le_bytes([bytes[0], bytes[1]]);
                common::reply(self.io, opcode, sequence);
                continue;
            }
            self.receive(&[0x13, 5, 1, 0x40, 0, 1, 0]);
            assert_eq!(&bytes[6..8], &[4, 0], "ATT channel");
            if bytes[8] == 2 {
                self.att(&[3, 64, 0]);
                continue;
            }
            return bytes[8..].to_vec();
        }
        panic!("ATT request");
    }
    pub fn complete(
        &mut self,
        id: u32,
        expected: Result<(), cordial_core::model::errors::ErrorCode>,
        att: bool,
    ) {
        match self.host.next_event() {
            Some(Event::Complete {
                request,
                result,
                att_error,
            }) => {
                assert_eq!(request, id);
                assert_eq!(result, expected);
                assert_eq!(att_error, att);
            }
            _ => panic!("missing completion {id}"),
        }
    }
    pub fn take_smp(&self) -> Vec<u8> {
        for sequence in 0..200 {
            self.poll();
            let Some(packet) = common::take(self.io) else {
                NOW.fetch_add(1, Relaxed);
                continue;
            };
            let bytes = packet.data().to_vec();
            self.io.finish_outbound(true);
            self.poll();
            if packet.kind == 1 {
                let opcode = u16::from_le_bytes([bytes[0], bytes[1]]);
                common::reply(self.io, opcode, sequence);
                continue;
            }
            self.receive(&[0x13, 5, 1, 0x40, 0, 1, 0]);
            assert_eq!(&bytes[6..8], &[6, 0], "SMP channel");
            return bytes[8..].to_vec();
        }
        panic!("SMP request");
    }
    pub fn advance(&self, time: u64) {
        NOW.store(time, Relaxed);
        self.poll();
    }
}

pub fn describe(event: Option<Event>) -> String {
    match event {
        None => "none".into(),
        Some(Event::Service {
            request,
            start,
            end,
            uuid,
        }) => format!("service {request} {start} {end} {uuid:?}"),
        Some(Event::Security {
            token, security, ..
        }) => format!("security {token} {security:?}"),
        Some(Event::Complete {
            request,
            result,
            att_error,
        }) => format!("complete {request} {result:?} {att_error}"),
        Some(Event::Disconnected { token, error }) => format!("disconnected {token} {error:?}"),
        Some(Event::Failed(e)) => format!("failed {e:?}"),
        Some(Event::Restarting(e)) => format!("restarting {e:?}"),
        _ => "other".into(),
    }
}
