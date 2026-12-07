use cordial_ble_hid::{
    Backend,
    native::{Data, Event as Raw, Host},
};
use cordial_core::model::{errors::ErrorCode as Error, identifiers::Transport, link::PromptMethod};
use cordial_core::{
    application::{Application, Build},
    bluetooth::{
        Bluetooth, CacheChange, ConnectionPeer, ConnectionSecurity, DatabaseHash, Event, Layout,
        ReportMap, ReportType,
    },
    bonds::{self, Bond, Keys, Security},
    devices::{Peer, Policy},
    gatt::{Attribute, MAX_ATTRIBUTES, Table, Uuid},
    link::{LinkId, ServiceId, WriteId},
    storage::{self, RecordKey, RecordStore},
};
use embassy_futures::block_on;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    rc::Rc,
};

const SECURITY: ConnectionSecurity = ConnectionSecurity {
    encrypted: Some(true),
    authenticated: Some(false),
    secure_connections: Some(true),
    key_size: Some(16),
    bonded: Some(true),
};
const PEER: Peer = Peer {
    address: [1, 2, 3, 4, 5, 6],
    random: false,
    transport: Transport::Ble,
};
const LINK: LinkId = LinkId {
    slot: 0,
    generation: 1,
};
const MAP: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x85, 0x09, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00,
    0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0xc0,
];
const HASH: [u8; 16] = [0x5a; 16];
const HASH_HANDLE: u16 = 4;
const CHANGE: u16 = 5;
const CHANGE_CCCD: u16 = 7;
const FEATURES: u16 = 9;
const INCLUDED: [(u16, u16, u16, Option<u16>); 3] = [
    (241, 100, 119, Some(0x180f)),
    (242, 200, 219, Some(0x180a)),
    (243, 300, 319, None),
];

thread_local! { static NOW: Cell<u64> = const { Cell::new(0) }; }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Request {
    Hash,
    Services,
    Includes(u16, u16),
    Characteristics(u16, u16),
    Descriptors(u16, u16),
    Read(u16, bool),
    Subscribe(u16, u16, bool),
    Write(u16, bool),
}

use Request::*;

#[derive(Default)]
struct State {
    events: VecDeque<Raw>,
    token: u32,
    bonds: Vec<Peer>,
    forgotten: Vec<Peer>,
    writes: Vec<(u16, Vec<u8>)>,
    change_acks: Vec<(u32, u32)>,
    responses: Vec<bool>,
    output_properties: Option<u8>,
    connects: usize,
    connect_fast: bool,
    reconnect: Vec<Vec<Peer>>,
    reconnect_fast: Vec<bool>,
    incoming: Vec<(u32, Option<u32>)>,
    reject_services: bool,
    information: bool,
    fail_info_reads: bool,
    map_size: usize,
    gatt: Vec<Request>,
    log: Vec<(&'static str, u16)>,
    /// Hold CCCD write completions until the test releases them.
    hold: bool,
    held: VecDeque<Raw>,
    hold_disconnect: bool,
    fail_subscribe: Option<bool>,
    reject_subscribe: bool,
    services_error: Option<(Error, bool)>,
    malformed: Option<u16>,
    characteristics_error: Option<(u16, bool)>,
    bad_include: bool,
    no_hid: bool,
    bad_map: bool,
    changed_map: bool,
    changed_reference: bool,
    empty_map: bool,
    read_error: Option<(u16, bool)>,
    reject_read: Option<u16>,
    hash: Option<[u8; 16]>,
    hash_characteristic: bool,
    hash_error: Option<(Error, bool)>,
    reject_hash: bool,
    short_hash: bool,
    moved_service: bool,
    moved_report: bool,
    change_properties: Option<u8>,
    missing_change_cccd: bool,
    change_subscription_error: Option<bool>,
    features: Option<Vec<u8>>,
    reject_features_write: bool,
    hold_output: bool,
    out_of_sync: bool,
    /// Single-handle vendor services listed after the others.
    vendor_services: u16,
    /// Number of upcoming accept-list, scan, offer, and disconnect submissions
    /// the host cannot queue.
    full: usize,
}
#[derive(Clone)]
struct Mock(Rc<RefCell<State>>);
impl Mock {
    fn hash(&self, request: u32, probe: Request) -> Result<(), Error> {
        let mut s = self.0.borrow_mut();
        s.gatt.push(probe);
        if s.reject_hash {
            return Err(Error::Busy);
        }
        if std::mem::take(&mut s.out_of_sync) {
            s.events.push_back(Raw::DatabaseOutOfSync { request });
            return Ok(());
        }
        let (result, att_error) = match (s.hash_error, s.hash) {
            (Some((error, att_error)), _) => (Err(error), att_error),
            (None, Some(hash)) => {
                let length = if s.short_hash { 8 } else { 16 };
                s.events.push_back(Raw::Data {
                    request,
                    offset: 0,
                    data: Data::new(&hash[..length])?,
                });
                (Ok(()), false)
            }
            _ => (Err(Error::UnsupportedHid), true),
        };
        s.events.push_back(Raw::Complete {
            request,
            result,
            att_error,
        });
        Ok(())
    }

    fn queue_full(&self) -> bool {
        let mut s = self.0.borrow_mut();
        let full = s.full > 0;
        s.full = s.full.saturating_sub(1);
        full
    }
    fn complete(&self, request: u32) {
        self.0.borrow_mut().events.push_back(Raw::Complete {
            request,
            result: Ok(()),
            att_error: false,
        });
    }
}
impl Host for Mock {
    fn scan_and_connect(&self) -> bool {
        false
    }
    fn bond_capacity(&self) -> usize {
        2
    }
    fn adopt(&mut self, _: u32) -> Result<(), Error> {
        self.0.borrow_mut().log.push(("adopt", 0));
        Ok(())
    }
    fn promote(&mut self, _: u32) {
        self.0.borrow_mut().log.push(("promote", 0));
    }
    fn acknowledge_change(&mut self, token: u32, revision: u32) {
        self.0.borrow_mut().change_acks.push((token, revision));
    }
    async fn changed(&self) {}
    fn start(&mut self) -> Result<(), Error> {
        self.0.borrow_mut().events.push_back(Raw::Ready);
        Ok(())
    }
    fn next_event(&mut self) -> Option<Raw> {
        self.0.borrow_mut().events.pop_front()
    }
    fn scan(&mut self, _: u64, enabled: bool) -> Result<(), Error> {
        if self.queue_full() {
            return Err(Error::Capacity);
        }
        self.0.borrow_mut().log.push(("scan", u16::from(enabled)));
        Ok(())
    }
    fn reconnect(&mut self, peers: &[ConnectionPeer]) -> Result<(), Error> {
        if self.queue_full() {
            return Err(Error::Busy);
        }
        let mut state = self.0.borrow_mut();
        state.reconnect.push(peers.iter().map(|p| p.peer).collect());
        state.reconnect_fast = peers.iter().map(|p| p.fast).collect();
        Ok(())
    }
    fn incoming(&mut self, attempt: u32, token: Option<u32>) -> Result<(), Error> {
        if self.queue_full() {
            return Err(Error::Capacity);
        }
        self.0.borrow_mut().incoming.push((attempt, token));
        if let Some(token) = token {
            self.connect(token, PEER.into(), false)?;
        }
        Ok(())
    }
    fn connect(&mut self, token: u32, target: ConnectionPeer, pairing: bool) -> Result<(), Error> {
        let peer = target.peer;
        let mut s = self.0.borrow_mut();
        s.token = token;
        s.connects += 1;
        s.connect_fast = target.fast;
        if pairing {
            s.bonds.push(peer);
        }
        s.events.push_back(Raw::Connected {
            token,
            max_output: 244,
        });
        s.events.push_back(Raw::Security {
            token,
            identity: peer,
            security: SECURITY,
        });
        Ok(())
    }
    fn disconnect(&mut self, token: u32) -> Result<(), Error> {
        if self.queue_full() {
            return Err(Error::Capacity);
        }
        let mut s = self.0.borrow_mut();
        let queue = if s.hold_disconnect {
            &mut s.held
        } else {
            &mut s.events
        };
        queue.push_back(Raw::Disconnected { token, error: None });
        Ok(())
    }
    fn pair_reply(
        &mut self,
        _: u32,
        _: PromptMethod,
        _: bool,
        _: Option<&str>,
    ) -> Result<(), Error> {
        Ok(())
    }
    fn services(&mut self, _: u32, request: u32) -> Result<(), Error> {
        let mut s = self.0.borrow_mut();
        s.gatt.push(Services);
        if s.reject_services {
            return Err(Error::Busy);
        }
        if let Some((error, att_error)) = s.services_error.take() {
            s.events.push_back(Raw::Complete {
                request,
                result: Err(error),
                att_error,
            });
            return Ok(());
        }
        let services = primary_services(&s);
        for (start, end, uuid) in services {
            s.events.push_back(Raw::Service {
                request,
                start,
                end,
                uuid,
            });
        }
        drop(s);
        self.complete(request);
        Ok(())
    }
    fn includes(&mut self, _: u32, request: u32, start: u16, end: u16) -> Result<(), Error> {
        let mut s = self.0.borrow_mut();
        s.gatt.push(Includes(start, end));
        let page = match start {
            240 => &INCLUDED[..2],
            243 if s.bad_include => &INCLUDED[..1],
            243 => &INCLUDED[2..],
            _ => &[],
        };
        for &(handle, start, end, uuid) in page {
            s.events.push_back(Raw::Include {
                request,
                handle,
                start,
                end,
                uuid,
            });
        }
        drop(s);
        self.complete(request);
        Ok(())
    }
    fn characteristics(&mut self, _: u32, request: u32, start: u16, end: u16) -> Result<(), Error> {
        let mut s = self.0.borrow_mut();
        s.gatt.push(Characteristics(start, end));
        if s.malformed == Some(start) {
            s.events.push_back(Raw::Characteristic {
                request,
                declaration: start + 1,
                value: start + 1,
                properties: 2,
                uuid: 0x2a4b.into(),
            });
        }
        if let Some((at, att_error)) = s.characteristics_error
            && at == start
        {
            s.events.push_back(Raw::Complete {
                request,
                result: Err(Error::Timeout),
                att_error,
            });
            return Ok(());
        }
        let service = primary_services(&s)
            .into_iter()
            .find(|(first, last, _)| (*first..=*last).contains(&start));
        let rows = service
            .into_iter()
            .flat_map(|(first, _, _)| chars(&s, first))
            .filter(|(declaration, _, _, _)| (start..=end).contains(declaration));
        let rows: Vec<_> = rows.collect();
        for (declaration, value, properties, uuid) in rows {
            s.events.push_back(Raw::Characteristic {
                request,
                declaration,
                value,
                properties,
                uuid,
            });
        }
        drop(s);
        self.complete(request);
        Ok(())
    }
    fn descriptors(&mut self, _: u32, request: u32, start: u16, end: u16) -> Result<(), Error> {
        let mut s = self.0.borrow_mut();
        s.gatt.push(Descriptors(start, end));
        for (handle, uuid) in descriptors(&s)
            .into_iter()
            .filter(|(h, _)| (start..=end).contains(h))
        {
            s.events.push_back(Raw::Descriptor {
                request,
                handle,
                uuid,
            });
        }
        drop(s);
        self.complete(request);
        Ok(())
    }
    fn read(&mut self, _: u32, request: u32, handle: u16, descriptor: bool) -> Result<(), Error> {
        if handle == HASH_HANDLE && !descriptor {
            return self.hash(request, Read(handle, descriptor));
        }
        let mut s = self.0.borrow_mut();
        s.gatt.push(Read(handle, descriptor));
        if s.reject_read == Some(handle) || (handle >= 100 && s.fail_info_reads) {
            return Err(Error::Timeout);
        }
        if let Some((_, att_error)) = s.read_error.filter(|(at, _)| *at == handle) {
            s.events.push_back(Raw::Complete {
                request,
                result: Err(Error::Timeout),
                att_error,
            });
            return Ok(());
        }
        let mut map = if s.bad_map && handle == 52 {
            vec![0xa1, 0x01]
        } else if s.empty_map && handle == 52 {
            Vec::new()
        } else if s.changed_map && handle == 52 {
            changed_map()
        } else {
            MAP.to_vec()
        };
        // Zero-length Usage Page globals are legal and add no report fields.
        map.resize(s.map_size.max(map.len()), 0x04);
        let features = s.features.clone();
        let bytes: &[u8] = match handle {
            102 => &[51],
            104 => &[4, 0, 0, 0, 0, 0, 0],
            142 => &[80],
            202 => b"1.2.3",
            302 => b"Full device name",
            12 | 52 => &map,
            16 if s.changed_reference => &[8, 1],
            16 if !s.moved_report => &[9, 1],
            17 if s.moved_report => &[9, 1],
            22 if !s.moved_report => &[9, 2],
            24 if s.moved_report => &[9, 2],
            56 => &[9, 1],
            62 => &[9, 2],
            FEATURES => features.as_deref().unwrap_or_default(),
            248 => &[1, 3],
            _ => &[1, 2, 3],
        };
        for (i, part) in bytes.chunks(12).enumerate() {
            s.events.push_back(Raw::Data {
                request,
                offset: (i * 12) as u16,
                data: Data::new(part)?,
            });
        }
        drop(s);
        self.complete(request);
        Ok(())
    }
    fn read_by_uuid(&mut self, _: u32, request: u32, uuid: u16) -> Result<(), Error> {
        assert_eq!(uuid, 0x2b2a);
        self.hash(request, Hash)
    }
    fn write(
        &mut self,
        _: u32,
        request: u32,
        handle: u16,
        bytes: &[u8],
        response: bool,
    ) -> Result<(), Error> {
        let mut s = self.0.borrow_mut();
        s.gatt.push(Write(handle, response));
        s.responses.push(response);
        s.writes.push((handle, bytes.to_vec()));
        let complete = if std::mem::take(&mut s.out_of_sync) {
            Raw::DatabaseOutOfSync { request }
        } else {
            let rejected = handle == FEATURES && s.reject_features_write;
            Raw::Complete {
                request,
                result: if rejected {
                    Err(Error::UnsupportedHid)
                } else {
                    Ok(())
                },
                att_error: rejected,
            }
        };
        if s.hold_output && matches!(handle, 21 | 23) {
            s.held.push_back(complete);
        } else {
            s.events.push_back(complete);
        }
        Ok(())
    }
    fn subscribe(
        &mut self,
        _: u32,
        request: u32,
        value: u16,
        cccd: u16,
        indications: bool,
    ) -> Result<(), Error> {
        let mut s = self.0.borrow_mut();
        s.gatt.push(Subscribe(value, cccd, indications));
        if s.reject_subscribe {
            return Err(Error::Busy);
        }
        s.responses.push(true);
        s.writes
            .push((cccd, vec![if indications { 2 } else { 1 }, 0]));
        let failure = if value == CHANGE {
            s.change_subscription_error
        } else {
            s.fail_subscribe.take()
        };
        let complete = Raw::Complete {
            request,
            result: failure.map_or(Ok(()), |_| Err(Error::Timeout)),
            att_error: failure == Some(true),
        };
        if s.hold {
            s.held.push_back(complete);
        } else {
            s.events.push_back(complete);
        }
        Ok(())
    }
    async fn import_bond(&mut self, bond: &Bond) -> Result<(), Error> {
        let mut s = self.0.borrow_mut();
        if !s.bonds.contains(&bond.identity) {
            s.bonds.push(bond.identity);
        }
        Ok(())
    }
    fn bonds(&mut self) -> Result<Vec<Peer>, Error> {
        Ok(self.0.borrow().bonds.clone())
    }
    async fn forget(&mut self, peer: Peer) -> Result<(), Error> {
        let mut s = self.0.borrow_mut();
        s.bonds.retain(|p| *p != peer);
        s.forgotten.push(peer);
        Ok(())
    }
}
fn setup(saved: bool) -> (Backend<Mock>, Rc<RefCell<State>>) {
    let state = Rc::new(RefCell::new(State::default()));
    if saved {
        state.borrow_mut().bonds.push(PEER);
    }
    NOW.set(0);
    let mut backend = Backend::new(Mock(state.clone()), || NOW.get()).unwrap();
    backend.start().unwrap();
    block_on(backend.poll());
    assert!(matches!(backend.next_profile_event(), Some(Event::Ready)));
    (backend, state)
}
fn connected(backend: &mut Backend<Mock>) {
    block_on(backend.poll());
    let mut event = backend.next_profile_event().unwrap();
    if let Event::Security { security, .. } = event {
        assert_eq!(security, SECURITY);
        event = backend.next_profile_event().unwrap();
    }
    match event {
        Event::Connected {
            link, descriptors, ..
        } => {
            assert_eq!(link, LINK);
            assert_eq!(descriptors.len(), 2);
            for (i, d) in descriptors.iter().enumerate() {
                assert_eq!(d.service, ServiceId(i as u16));
                assert_eq!(
                    d.map.reports()[0].bits[0],
                    cordial_core::hid::Map::compile(MAP).unwrap().reports()[0].bits[0]
                );
            }
        }
        _ => panic!("expected complete HID setup"),
    }
    // Optional metadata shares ATT; wait before tests submit HID writes.
    settle_information(backend);
}
fn settle_information(backend: &mut Backend<Mock>) {
    for _ in 0..80 {
        block_on(backend.poll());
    }
}
#[test]
fn pairing_waits_for_saved_policy_then_discovers_service_scoped_reports() {
    let (mut b, state) = setup(false);
    b.connect(LINK, PEER.into(), true, None).unwrap();
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Security {
            security: SECURITY,
            ..
        })
    ));
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Bonded {
            link: LINK,
            identity: PEER
        })
    ));
    assert!(b.next_profile_event().is_none());
    assert!(!b.can_write(LINK));
    assert!(state.borrow().writes.is_empty());
    b.adopt(LINK).unwrap();
    assert!(state.borrow().log.contains(&("adopt", 0)));
    assert!(!state.borrow().log.contains(&("promote", 0)));
    b.promote(LINK);
    assert!(state.borrow().log.contains(&("promote", 0)));
    connected(&mut b);
    assert_eq!(state.borrow().writes, [(17, vec![1, 0]), (57, vec![1, 0])]);
    let token = state.borrow().token;
    state.borrow_mut().events.push_back(Raw::Notification {
        token,
        handle: 55,
        early: false,
        data: Data::new(&[8]).unwrap(),
    });
    block_on(b.poll());
    match b.next_profile_event().unwrap() {
        Event::Input(r) => {
            assert_eq!(r.service, ServiceId(1));
            assert_eq!(r.report_id, 9);
            assert_eq!(r.payload(), [8]);
        }
        _ => panic!("expected input"),
    }
    let id = WriteId {
        link: LINK,
        sequence: 7,
    };
    b.write(id, ServiceId(1), ReportType::Output, Some(9), &[2])
        .unwrap();
    assert!(!b.can_write(LINK));
    block_on(b.poll());
    assert!(
        matches!(b.next_profile_event(),Some(Event::Written { id:got,result:Ok(()) }) if got==id)
    );
    assert_eq!(state.borrow().writes.last(), Some(&(61, vec![2])));
    assert!(b.can_write(LINK));
}
#[test]
fn cancellation_removes_only_an_unadopted_new_bond() {
    let (mut b, state) = setup(false);
    b.connect(LINK, PEER.into(), true, None).unwrap();
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Security { .. })
    ));
    assert!(matches!(b.next_profile_event(), Some(Event::Bonded { .. })));
    b.disconnect(LINK);
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Disconnected { .. })
    ));
    assert_eq!(state.borrow().forgotten, [PEER]);
    let (mut b, state) = setup(true);
    assert_eq!(state.borrow().connects, 0);
    b.connect(LINK, PEER.into(), false, None).unwrap();
    connected(&mut b);
    b.disconnect(LINK);
    block_on(b.poll());
    assert!(state.borrow().forgotten.is_empty());
    assert_eq!(state.borrow().bonds, [PEER]);
}
#[test]
fn host_restart_retires_links_and_allows_reconnect_after_resync() {
    let (mut b, state) = setup(true);
    b.connect(LINK, PEER.into(), false, None).unwrap();
    connected(&mut b);
    let token = state.borrow().token;
    state.borrow_mut().events.extend([
        Raw::Disconnected {
            token,
            error: Some(Error::ConnectionFailed),
        },
        Raw::Restarting(Error::ConnectionFailed),
    ]);
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Disconnected { link: LINK, .. })
    ));
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Restarting(Error::ConnectionFailed))
    ));
    assert!(b.connect(LINK, PEER.into(), false, None).is_err());
    state.borrow_mut().events.push_back(Raw::Ready);
    block_on(b.poll());
    assert!(matches!(b.next_profile_event(), Some(Event::Ready)));
    b.connect(LINK, PEER.into(), false, None).unwrap();
    connected(&mut b);
    assert!(state.borrow().forgotten.is_empty());
}
#[test]
fn host_restart_cancels_a_connect_still_in_the_native_queue() {
    let (mut b, state) = setup(true);
    b.connect(LINK, PEER.into(), false, None).unwrap();
    // The host reset happens before the queued connect executes. Its resync
    // can precede the old command's Connected/Security callbacks.
    state.borrow_mut().events.push_front(Raw::Ready);
    state
        .borrow_mut()
        .events
        .push_front(Raw::Restarting(Error::ConnectionFailed));
    block_on(b.poll());
    assert!(matches!(b.next_profile_event(), Some(Event::Restarting(_))));
    assert!(matches!(b.next_profile_event(), Some(Event::Ready)));
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Disconnected { link: LINK, .. })
    ));
    assert!(b.next_profile_event().is_none());
    b.connect(LINK, PEER.into(), false, None).unwrap();
    connected(&mut b);
}
#[test]
fn descriptor_limit_applies_to_the_whole_fragmented_map() {
    for size in [512, 600, 2048, 2049] {
        let (mut b, state) = setup(true);
        state.borrow_mut().map_size = size;
        b.connect(LINK, PEER.into(), false, None).unwrap();
        block_on(b.poll());
        assert!(matches!(
            b.next_profile_event(),
            Some(Event::Security {
                security: SECURITY,
                ..
            })
        ));
        if size <= 2048 {
            assert!(matches!(
                b.next_profile_event(),
                Some(Event::Connected { .. })
            ));
        } else {
            assert!(matches!(
                b.next_profile_event(),
                Some(Event::Disconnected {
                    error: Some(Error::InputOverflow),
                    ..
                })
            ));
            state.borrow_mut().map_size = 0;
            b.connect(LINK, PEER.into(), false, None).unwrap();
            connected(&mut b);
        }
        assert!(b.next_profile_event().is_none());
    }
}
#[test]
fn cancelled_pairing_reconciles_identity_before_admission_and_preserves_existing_bonds() {
    for security_delivered in [false, true] {
        let (mut b, state) = setup(true);
        let candidate = Peer {
            address: [2; 6],
            random: true,
            ..PEER
        };
        let identity = Peer {
            address: [3; 6],
            ..PEER
        };
        b.connect(LINK, candidate.into(), true, None).unwrap();
        {
            let mut s = state.borrow_mut();
            s.bonds = vec![PEER, identity];
            s.events.clear();
            let token = s.token;
            if security_delivered {
                s.events.push_back(Raw::Security {
                    token,
                    identity,
                    security: SECURITY,
                });
            }
        }
        b.disconnect(LINK);
        let other = LinkId {
            slot: 1,
            generation: 2,
        };
        assert_eq!(
            b.connect(
                other,
                Peer {
                    address: [4; 6],
                    ..PEER
                }
                .into(),
                true,
                None
            ),
            Err(Error::Busy)
        );
        block_on(b.poll());
        assert!(matches!(
            b.next_profile_event(),
            Some(Event::Disconnected { error: None, .. })
        ));
        assert_eq!(state.borrow().forgotten, [identity]);
        assert_eq!(state.borrow().bonds, [PEER]);
    }
}
#[test]
fn failed_adoption_setup_keeps_new_bond_cleanup_active() {
    let (mut b, state) = setup(false);
    b.connect(LINK, PEER.into(), true, None).unwrap();
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Security { .. })
    ));
    assert!(matches!(b.next_profile_event(), Some(Event::Bonded { .. })));
    state.borrow_mut().reject_hash = true;
    assert_eq!(b.adopt(LINK), Err(Error::Busy));
    b.disconnect(LINK);
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Disconnected { .. })
    ));
    assert_eq!(state.borrow().forgotten, [PEER]);
    assert!(state.borrow().bonds.is_empty());
}
#[test]
fn reused_slot_rejects_old_input_and_operation_results() {
    let (mut b, state) = setup(true);
    b.connect(LINK, PEER.into(), false, None).unwrap();
    connected(&mut b);
    let old = state.borrow().token;
    b.disconnect(LINK);
    block_on(b.poll());
    b.next_profile_event();
    let new = LinkId {
        generation: 2,
        ..LINK
    };
    b.connect(new, PEER.into(), false, None).unwrap();
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Security { .. })
    ));
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Connected { .. })
    ));
    state.borrow_mut().events.push_back(Raw::Notification {
        token: old,
        handle: 15,
        early: false,
        data: Data::new(&[4]).unwrap(),
    });
    state.borrow_mut().events.push_back(Raw::Complete {
        request: old + 1,
        result: Err(Error::ConnectionFailed),
        att_error: false,
    });
    block_on(b.poll());
    assert!(b.next_profile_event().is_none());
    settle_information(&mut b);
    assert!(b.can_write(new));
}

#[test]
fn live_security_updates_preserve_unknown_properties_without_repairing() {
    let (mut b, state) = setup(true);
    b.connect(LINK, PEER.into(), false, None).unwrap();
    connected(&mut b);
    let security = ConnectionSecurity {
        authenticated: Some(true),
        secure_connections: None,
        key_size: None,
        ..SECURITY
    };
    let token = state.borrow().token;
    state.borrow_mut().events.push_back(Raw::Security {
        token,
        identity: PEER,
        security,
    });
    block_on(b.poll());
    assert!(
        matches!(b.next_profile_event(), Some(Event::Security { security: got, .. }) if got == security)
    );
    assert!(b.next_profile_event().is_none());
    assert!(b.can_write(LINK));
    assert!(state.borrow().forgotten.is_empty());
}

#[test]
fn discovery_moves_the_native_name() {
    let (mut b, state) = setup(false);
    let name: Box<str> = "Keyboard".into();
    let pointer = name.as_ptr();
    state.borrow_mut().events.push_back(Raw::Found {
        kind: cordial_core::model::link::DeviceKind::Unknown,
        address: Some(PEER),
        connectable: true,
        scan: 1,
        peer: PEER,
        name,
        rssi: -40,
    });
    block_on(b.poll());
    let Some(Event::Found { name, .. }) = b.next_profile_event() else {
        panic!("discovery");
    };
    assert_eq!(&*name, "Keyboard");
    assert_eq!(name.as_ptr(), pointer);
}

#[test]
fn pairing_security_waits_for_room_for_both_events() {
    let (mut b, state) = setup(false);
    for _ in 0..7 {
        state.borrow_mut().events.push_back(Raw::Found {
            kind: cordial_core::model::link::DeviceKind::Unknown,
            address: Some(PEER),
            connectable: true,
            scan: 1,
            peer: PEER,
            name: "Keyboard".into(),
            rssi: -40,
        });
    }
    b.connect(LINK, PEER.into(), true, None).unwrap();
    block_on(b.poll());
    // Seven discovery events leave only one slot; defer the two-event pairing.
    assert_eq!(state.borrow().events.len(), 2);
    assert!(matches!(b.next_profile_event(), Some(Event::Found { .. })));
    block_on(b.poll());
    assert!(state.borrow().events.is_empty());
    for _ in 0..6 {
        assert!(matches!(b.next_profile_event(), Some(Event::Found { .. })));
    }
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Security { .. })
    ));
    assert!(matches!(b.next_profile_event(), Some(Event::Bonded { .. })));
    assert!(b.next_profile_event().is_none());
}

#[test]
fn accept_list_admission_uses_current_bond_and_never_queues_duplicate_updates() {
    let (mut backend, state) = setup(true);
    backend.reconnect(&[PEER.into()]).unwrap();
    backend.reconnect(&[PEER.into()]).unwrap();
    assert_eq!(state.borrow().reconnect.len(), 1);
    let fast = ConnectionPeer {
        peer: PEER,
        fast: true,
    };
    backend.reconnect(&[fast]).unwrap();
    assert_eq!(state.borrow().reconnect.len(), 2);
    assert_eq!(state.borrow().reconnect_fast, [true]);
    state.borrow_mut().events.push_back(Raw::Incoming {
        attempt: 42,
        peer: PEER,
    });
    block_on(backend.poll());
    assert!(matches!(
        backend.next_profile_event(),
        Some(Event::Incoming {
            attempt: 42,
            peer: PEER
        })
    ));
    assert_eq!(state.borrow().connects, 0);
    backend.incoming(42, Some(LINK), None).unwrap();
    connected(&mut backend);
    assert_eq!(state.borrow().incoming.len(), 1);
    assert!(state.borrow().incoming[0].1.is_some());
    assert!(state.borrow().forgotten.is_empty());

    let (mut backend, state) = setup(false);
    state.borrow_mut().events.push_back(Raw::Incoming {
        attempt: 43,
        peer: PEER,
    });
    block_on(backend.poll());
    backend.next_profile_event();
    assert_eq!(
        backend.incoming(43, Some(LINK), None),
        Err(Error::AuthenticationFailed)
    );
    assert_eq!(state.borrow().incoming, [(43, None)]);
    assert_eq!(state.borrow().connects, 0);
}

#[test]
fn direct_connect_passes_the_interval_class_to_the_host() {
    let (mut backend, state) = setup(true);
    backend
        .connect(
            LINK,
            ConnectionPeer {
                peer: PEER,
                fast: true,
            },
            false,
            None,
        )
        .unwrap();
    assert!(state.borrow().connect_fast);
}

#[test]
fn output_prefers_advertised_write_commands_and_falls_back_to_requests() {
    for (properties, length, response) in [
        (0x0c, 1, Some(false)),
        (0x04, 1, Some(false)),
        (0x08, 1, Some(true)),
        (0x0c, 245, Some(true)),
        (0x04, 245, None),
    ] {
        let (mut b, state) = setup(false);
        state.borrow_mut().output_properties = Some(properties);
        b.connect(LINK, PEER.into(), true, None).unwrap();
        block_on(b.poll());
        while b.next_profile_event().is_some() {}
        b.adopt(LINK).unwrap();
        connected(&mut b);
        state.borrow_mut().responses.clear();
        let id = WriteId {
            link: LINK,
            sequence: 7,
        };
        let result = b.write(
            id,
            ServiceId(1),
            ReportType::Output,
            Some(9),
            &vec![2; length],
        );
        let Some(response) = response else {
            assert_eq!(result, Err(Error::HidReportTooLarge));
            assert!(state.borrow().responses.is_empty());
            assert!(b.can_write(LINK));
            continue;
        };
        result.unwrap();
        assert_eq!(state.borrow().responses.last(), Some(&response));
        assert!(!b.can_write(LINK));
        block_on(b.poll());
        assert!(
            matches!(b.next_profile_event(), Some(Event::Written { id: got, result: Ok(()) }) if got == id)
        );
        assert!(b.can_write(LINK));
    }
}

// Most HID tests use peers without information services. Consume the empty BAS
// discovery result while keeping every HID/security/completion event visible.
trait ProfileEvents {
    fn next_profile_event(&mut self) -> Option<Event>;
}
impl ProfileEvents for Backend<Mock> {
    fn next_profile_event(&mut self) -> Option<Event> {
        loop {
            match self.next_event() {
                Some(Event::Information {
                    uuid: 0x180f,
                    bytes,
                    ..
                }) if *bytes == [0] => {}
                event => return event,
            }
        }
    }
}
#[test]
fn successful_discovery_without_bas_reports_zero_instances() {
    let (mut b, _) = setup(true);
    b.connect(LINK, PEER.into(), false, None).unwrap();
    let mut zero = false;
    for _ in 0..20 {
        block_on(b.poll());
        while let Some(e) = b.next_event() {
            if matches!(e, Event::Information { uuid: 0x180f, success: true, bytes, .. } if *bytes == [0])
            {
                zero = true;
            }
        }
    }
    assert!(zero);
}

fn primary_services(s: &State) -> Vec<(u16, u16, Uuid)> {
    let mut services = Vec::new();
    if s.change_properties.is_some() {
        services.push((1, 9, 0x1801.into()));
    } else if s.hash_characteristic {
        services.push((1, 4, 0x1801.into()));
    }
    if !s.no_hid {
        services.extend([
            (10, 29 + u16::from(s.moved_service), 0x1812.into()),
            (50, 69, 0x1812.into()),
        ]);
    }
    if s.information {
        services.extend([
            (100, 119, 0x180f.into()),
            (140, 159, 0x180f.into()),
            (200, 219, 0x180a.into()),
            (240, 259, vendor()),
            (300, 319, 0x1800.into()),
        ]);
    }
    services.extend((0..s.vendor_services).map(|i| (500 + i, 500 + i, vendor())));
    services
}

fn vendor() -> Uuid {
    Uuid::from_wire(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]).unwrap()
}

fn chars(s: &State, start: u16) -> Vec<(u16, u16, u8, Uuid)> {
    if start == 1 {
        if let Some(properties) = s.change_properties {
            let mut chars = vec![(4, CHANGE, properties, 0x2a05.into())];
            if s.hash_characteristic {
                chars.insert(0, (2, 3, 2, 0x2b2a.into()));
            }
            if s.features.is_some() {
                chars.push((8, FEATURES, 0x0a, 0x2b29.into()));
            }
            return chars;
        }
        return vec![(2, HASH_HANDLE, 2, 0x2b2a.into())];
    }
    if start < 100 {
        let moved = u16::from(start == 10 && s.moved_report);
        let mut chars = vec![
            (start + 1, start + 2, 2, 0x2a4b.into()),
            (start + 4, start + 5 + moved, 0x12, 0x2a4d.into()),
            (
                start + 10,
                start + 11 + moved * 2,
                s.output_properties.unwrap_or(8),
                0x2a4d.into(),
            ),
        ];
        if s.information {
            chars.push((
                start + 15,
                start + 16,
                if start == 10 { 8 } else { 0x0c },
                0x2a4e.into(),
            ));
        }
        return chars;
    }
    let (properties, uuid) = match start {
        100 | 140 => (0x12, 0x2a19.into()),
        200 => (2, 0x2a26.into()),
        240 => return vec![(245, 246, 2, vendor())],
        _ => (2, 0x2a00.into()),
    };
    vec![(start + 1, start + 2, properties, uuid)]
}

fn descriptors(s: &State) -> Vec<(u16, Uuid)> {
    let moved = u16::from(s.moved_report);
    let mut descriptors = vec![
        (16 + moved, 0x2908.into()),
        (17 + 2 * moved, 0x2902.into()),
        (22 + 2 * moved, 0x2908.into()),
        (56, 0x2908.into()),
        (57, 0x2902.into()),
        (62, 0x2908.into()),
        (103, 0x2902.into()),
        (104, 0x2904.into()),
        (247, vendor()),
        (248, 0x2908.into()),
    ];
    if s.change_properties.is_some() && !s.missing_change_cccd {
        descriptors.insert(0, (CHANGE_CCCD, 0x2902.into()));
    }
    descriptors
}

fn layout_for(s: &State) -> Layout {
    let mut rows = Vec::new();
    for (start, end, uuid) in primary_services(s) {
        rows.push(Attribute::primary_service(start, end, uuid).unwrap());
        if start == 240 {
            rows.extend(INCLUDED.map(|(handle, start, end, uuid)| {
                Attribute::included_service(handle, start, end, uuid).unwrap()
            }));
        }
        for (declaration, value, properties, uuid) in chars(s, start) {
            rows.push(Attribute::characteristic(declaration, properties, value, uuid).unwrap());
        }
        for (handle, uuid) in descriptors(s)
            .into_iter()
            .filter(|(h, _)| (start..=end).contains(h))
        {
            let value: &[u8] = match handle {
                _ if s.read_error == Some((handle, true)) => &[],
                16 | 17 | 56 if uuid.as_u16() == Some(0x2908) => &[9, 1],
                22 | 24 | 62 => &[9, 2],
                248 => &[1, 3],
                _ => &[],
            };
            rows.push(Attribute::descriptor(handle, uuid, value).unwrap());
        }
    }
    Layout {
        maps: vec![
            ReportMap(MAP.to_vec()),
            ReportMap(if s.changed_map {
                changed_map()
            } else {
                MAP.to_vec()
            }),
        ],
        table: Some(Table::new(rows).unwrap()),
        hash: s
            .hash
            .filter(|_| !s.short_hash && s.hash_error.is_none())
            .map(DatabaseHash),
    }
}

fn layout() -> Layout {
    layout_for(&State::default())
}

fn layout_with_hash() -> Layout {
    layout_for(&State {
        hash: Some(HASH),
        hash_characteristic: true,
        ..State::default()
    })
}

fn changed_map() -> Vec<u8> {
    let mut map = MAP.to_vec();
    map[7] = 7;
    map
}

fn notify(state: &Rc<RefCell<State>>, handle: u16, bytes: &[u8]) {
    let token = state.borrow().token;
    state.borrow_mut().events.push_back(Raw::Notification {
        token,
        handle,
        early: false,
        data: Data::new(bytes).unwrap(),
    });
}

fn release(state: &Rc<RefCell<State>>) {
    let mut s = state.borrow_mut();
    let held = std::mem::take(&mut s.held);
    s.events.extend(held);
}

fn drain(b: &mut Backend<Mock>) -> Vec<Event> {
    let mut events = Vec::new();
    for _ in 0..40 {
        block_on(b.poll());
        while let Some(e) = b.next_event() {
            events.push(e);
        }
    }
    events
}

const SUBSCRIPTIONS: [Request; 2] = [Subscribe(15, 17, false), Subscribe(55, 57, false)];
const SAVED_HASH: Request = Hash;
const MAPS: [Request; 2] = [Read(12, false), Read(52, false)];
const INFO: [Request; 6] = [
    Read(102, false),
    Subscribe(102, 103, false),
    Read(104, true),
    Read(142, false),
    Read(202, false),
    Read(302, false),
];
const REFRESH: [Request; 5] = [
    Read(102, false),
    Read(104, true),
    Read(142, false),
    Read(202, false),
    Read(302, false),
];
const DISCOVERY: [Request; 20] = [
    Hash,
    Services,
    Includes(10, 29),
    Characteristics(10, 29),
    Descriptors(13, 13),
    Descriptors(16, 19),
    Descriptors(22, 29),
    Read(16, true),
    Read(22, true),
    Includes(50, 69),
    Characteristics(50, 69),
    Descriptors(53, 53),
    Descriptors(56, 59),
    Descriptors(62, 69),
    Read(56, true),
    Read(62, true),
    Read(12, false),
    Read(52, false),
    Subscribe(15, 17, false),
    Subscribe(55, 57, false),
];

fn assert_connected(events: &[Event], expected: Option<&Layout>) {
    assert!(matches!(
        events.first(),
        Some(Event::Security { link: LINK, .. })
    ));
    let Some(Event::Connected {
        link: LINK,
        descriptors,
        max_output: 244,
        layout,
    }) = events
        .iter()
        .skip(1)
        .find(|e| matches!(e, Event::Connected { .. }))
    else {
        panic!("expected Connected");
    };
    assert_eq!(layout.as_ref(), expected);
    assert_eq!(descriptors.len(), 2);
}

fn assert_closed(events: &[Event], expected: Error) {
    assert!(
        matches!(events.last(), Some(Event::Disconnected { link: LINK, error: Some(e) }) if *e == expected)
    );
}

#[test]
fn pairing_collects_the_whole_table_before_reading_maps() {
    let (mut b, state) = setup(false);
    {
        let mut s = state.borrow_mut();
        s.information = true;
        s.hash = Some(HASH);
        s.hash_characteristic = true;
        s.read_error = Some((248, true));
    }
    b.connect(LINK, PEER.into(), true, Some(&layout())).unwrap();
    assert!(matches!(
        &drain(&mut b)[..],
        [Event::Security { .. }, Event::Bonded { .. }]
    ));
    assert!(state.borrow().gatt.is_empty());
    b.adopt(LINK).unwrap();
    b.promote(LINK);
    let events = drain(&mut b);
    let expected = layout_for(&state.borrow());
    assert!(
        matches!(events.first(), Some(Event::Connected { layout: Some(layout), .. }) if *layout == expected)
    );
    let mut requests = vec![
        Hash,
        Services,
        Includes(1, 4),
        Characteristics(1, 4),
        Includes(10, 29),
        Characteristics(10, 29),
        Descriptors(13, 13),
        Descriptors(16, 19),
        Descriptors(22, 24),
        Descriptors(27, 29),
        Read(16, true),
        Read(22, true),
        Includes(50, 69),
        Characteristics(50, 69),
        Descriptors(53, 53),
        Descriptors(56, 59),
        Descriptors(62, 64),
        Descriptors(67, 69),
        Read(56, true),
        Read(62, true),
        Includes(100, 119),
        Characteristics(100, 119),
        Descriptors(103, 119),
        Includes(140, 159),
        Characteristics(140, 159),
        Descriptors(143, 159),
        Includes(200, 219),
        Characteristics(200, 219),
        Descriptors(203, 219),
        Includes(240, 259),
        Includes(243, 259),
        Includes(244, 259),
        Characteristics(240, 259),
        Descriptors(247, 259),
        Read(248, true),
        Includes(300, 319),
        Characteristics(300, 319),
        Descriptors(303, 319),
        Read(12, false),
        Write(26, true),
        Read(52, false),
        Write(66, false),
    ];
    requests.extend(SUBSCRIPTIONS);
    requests.extend(INFO);
    assert_eq!(state.borrow().gatt, requests);
    assert_eq!(&state.borrow().writes[..2], &[(26, vec![1]), (66, vec![1])]);
    let table = expected.table.unwrap();
    for row in table.rows() {
        let (handle, kind, value, _) = row.stored_parts();
        match handle {
            240 => assert_eq!(value, vendor().as_wire()),
            241 => assert_eq!(value, [100, 0, 119, 0, 0x0f, 0x18]),
            242 => assert_eq!(value, [200, 0, 219, 0, 0x0a, 0x18]),
            243 => assert_eq!(value, [44, 1, 63, 1]),
            247 => assert_eq!(kind, vendor().as_wire()),
            248 => assert!(value.is_empty()),
            _ => {}
        }
    }
}

#[test]
fn hash_and_primary_services_each_admit_a_saved_layout_without_discovery() {
    for hash in [None, Some(HASH)] {
        let (mut b, state) = setup(true);
        {
            let mut s = state.borrow_mut();
            s.hash = hash;
            s.hash_characteristic = hash.is_some();
            s.information = true;
        }
        let saved = layout_for(&state.borrow());
        b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
        let events = drain(&mut b);
        assert_connected(&events, None);
        assert!(
            events[2..]
                .iter()
                .all(|e| matches!(e, Event::Information { .. }))
        );
        let mut requests = vec![if hash.is_some() { SAVED_HASH } else { Services }];
        requests.extend(SUBSCRIPTIONS);
        requests.extend(INFO);
        requests.extend(MAPS);
        assert_eq!(state.borrow().gatt, requests);
    }
}

#[test]
fn mismatching_or_unreadable_confirmation_restarts_full_discovery() {
    for (probe, hash, hash_error, short, moved) in [
        (SAVED_HASH, Some([1; 16]), None, false, false),
        (
            SAVED_HASH,
            Some(HASH),
            Some((Error::ConnectionFailed, true)),
            false,
            false,
        ),
        (SAVED_HASH, Some(HASH), None, true, false),
        (Services, None, None, false, true),
    ] {
        let (mut b, state) = setup(true);
        let saved = if probe == SAVED_HASH {
            layout_with_hash()
        } else {
            layout()
        };
        {
            let mut s = state.borrow_mut();
            s.hash = hash;
            s.hash_error = hash_error;
            s.short_hash = short;
            s.moved_service = moved;
        }
        b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
        let events = drain(&mut b);
        assert!(matches!(events[1], Event::LayoutInvalidated { link: LINK }));
        assert_connected(&events, Some(&layout_for(&state.borrow())));
        let mut discovery = DISCOVERY;
        if moved {
            discovery[2] = Includes(10, 30);
            discovery[3] = Characteristics(10, 30);
            discovery[6] = Descriptors(22, 30);
        }
        assert_eq!(
            state.borrow().gatt,
            [&[probe], discovery.as_slice()].concat()
        );
    }
}

#[test]
fn saved_hash_without_a_value_handle_is_confirmed_by_uuid() {
    let (mut b, state) = setup(true);
    state.borrow_mut().hash = Some(HASH);
    let saved = Layout {
        hash: Some(DatabaseHash(HASH)),
        ..layout()
    };
    b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
    assert_connected(&drain(&mut b), None);
    assert_eq!(
        state.borrow().gatt,
        [&[Hash][..], &SUBSCRIPTIONS, &MAPS].concat()
    );
}

fn notification(s: &mut State, token: u32, handle: u16, bytes: &[u8]) {
    s.events.push_back(Raw::Notification {
        token,
        handle,
        early: false,
        data: Data::new(bytes).unwrap(),
    });
}

const CHANGED: &[u8] = &[10, 0, 29, 0];

#[test]
fn service_changed_rebuilds_same_ranges_and_drains_the_old_write() {
    let (mut b, state) = setup(true);
    state.borrow_mut().change_properties = Some(0x30);
    let saved = layout_for(&state.borrow());
    b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
    assert_connected(&drain(&mut b), None);
    let token = state.borrow().token;
    assert_eq!(
        state.borrow().gatt,
        [
            Services,
            Subscribe(CHANGE, CHANGE_CCCD, true),
            SUBSCRIPTIONS[0],
            SUBSCRIPTIONS[1],
            MAPS[0],
            MAPS[1],
        ]
    );

    let peer = Peer {
        address: [7; 6],
        ..PEER
    };
    let other = LinkId {
        slot: 1,
        generation: 2,
    };
    state.borrow_mut().bonds.push(peer);
    b.connect(other, peer.into(), false, Some(&saved)).unwrap();
    drain(&mut b);
    let other_token = state.borrow().token;
    let id = WriteId {
        link: LINK,
        sequence: 7,
    };
    {
        let mut s = state.borrow_mut();
        s.gatt.clear();
        s.hold_output = true;
        notification(&mut s, token, CHANGE, &[29, 0, 10, 0]);
    }
    assert!(
        !drain(&mut b)
            .iter()
            .any(|e| matches!(e, Event::LayoutInvalidated { .. }))
    );
    b.write(id, ServiceId(0), ReportType::Output, Some(9), &[9])
        .unwrap();
    {
        let mut s = state.borrow_mut();
        s.moved_report = true;
        notification(&mut s, token, 15, &[1]);
        notification(&mut s, token, CHANGE, CHANGED);
        notification(&mut s, token, CHANGE, CHANGED);
        notification(&mut s, token, 15, &[2]);
        notification(&mut s, other_token, 15, &[3]);
    }
    let events = drain(&mut b);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::LayoutInvalidated { link: LINK }))
            .count(),
        1
    );
    assert!(events.iter().any(
        |e| matches!(e, Event::Input(report) if report.link == other && report.payload() == [3])
    ));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Input(report) if report.link == LINK))
    );
    assert_eq!(state.borrow().gatt, [Write(21, true)]);
    assert!(!b.can_write(LINK));
    assert!(b.can_write(other));

    release(&state);
    let events = drain(&mut b);
    let replacement = layout_for(&state.borrow());
    assert!(events.iter().any(|e| matches!(e, Event::Connected { link: LINK, layout: Some(layout), .. } if layout == &replacement)));
    assert!(!events.iter().any(|e| matches!(e, Event::Written { .. })));
    assert_eq!(
        state.borrow().gatt.iter().filter(|r| **r == Hash).count(),
        1
    );
    assert!(state.borrow().gatt.contains(&Subscribe(16, 19, false)));
    assert_eq!(
        state
            .borrow()
            .writes
            .iter()
            .filter(|(handle, _)| *handle == 21)
            .count(),
        1
    );
    {
        let mut s = state.borrow_mut();
        notification(&mut s, token, 15, &[4]);
        notification(&mut s, token, 16, &[5]);
        s.hold_output = false;
    }
    let inputs: Vec<_> = drain(&mut b)
        .into_iter()
        .filter_map(|e| match e {
            Event::Input(report) => Some((report.link, report.payload()[0])),
            _ => None,
        })
        .collect();
    assert_eq!(inputs, [(LINK, 5)]);
    b.write(
        WriteId { sequence: 8, ..id },
        ServiceId(0),
        ReportType::Output,
        Some(9),
        &[0],
    )
    .unwrap();
    assert_eq!(state.borrow().writes.last(), Some(&(23, vec![0])));
}

#[test]
fn early_change_cannot_be_displaced_by_hid_or_publish_after_disconnect() {
    let (mut b, state) = setup(true);
    state.borrow_mut().change_properties = Some(0x10);
    let saved = layout_for(&state.borrow());
    b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
    {
        let mut s = state.borrow_mut();
        let token = s.token;
        s.events.push_front(Raw::Notification {
            token,
            handle: CHANGE,
            early: false,
            data: Data::new(CHANGED).unwrap(),
        });
        for _ in 0..64 {
            notification(&mut s, token, 15, &[1]);
        }
        s.moved_report = true;
        s.hold = true;
    }
    let events = drain(&mut b);
    assert!(matches!(
        events.first(),
        Some(Event::LayoutInvalidated { link: LINK })
    ));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Connected { .. } | Event::Input(_)))
    );
    assert_eq!(state.borrow().gatt.first(), Some(&Hash));
    assert!(
        state
            .borrow()
            .gatt
            .contains(&Subscribe(CHANGE, CHANGE_CCCD, false))
    );
    let token = state.borrow().token;
    state
        .borrow_mut()
        .events
        .push_back(Raw::Disconnected { token, error: None });
    release(&state);
    let events = drain(&mut b);
    assert!(matches!(
        events.as_slice(),
        [Event::Disconnected { link: LINK, .. }]
    ));
}

#[test]
fn service_changed_received_while_closing_retires_the_cache() {
    let (mut b, state) = setup(true);
    state.borrow_mut().change_properties = Some(0x20);
    let saved = layout_for(&state.borrow());
    b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
    assert_connected(&drain(&mut b), None);
    b.disconnect(LINK);
    {
        let mut s = state.borrow_mut();
        let token = s.token;
        s.gatt.clear();
        s.events.push_front(Raw::Notification {
            token,
            handle: CHANGE,
            early: false,
            data: Data::new(CHANGED).unwrap(),
        });
    }
    assert!(matches!(
        drain(&mut b).as_slice(),
        [
            Event::PeerCacheChange {
                peer: PEER,
                change: CacheChange::Confirmed
            },
            Event::Disconnected { link: LINK, .. }
        ]
    ));
    assert!(state.borrow().gatt.is_empty());
}

#[test]
fn cache_notices_after_radio_failure_keep_the_peer_and_confirmation() {
    for watched in [true, false] {
        let (mut b, state) = setup(true);
        state.borrow_mut().change_properties = Some(0x20);
        let saved = layout_for(&state.borrow());
        b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
        assert_connected(&drain(&mut b), None);
        let token = state.borrow().token;
        state.borrow_mut().events.extend([
            Raw::Failed(Error::ConnectionFailed),
            if watched {
                Raw::CacheChanged {
                    token,
                    revision: 3,
                    peer: PEER,
                    handle: CHANGE,
                }
            } else {
                Raw::CacheCandidate {
                    peer: PEER,
                    handle: Some(CHANGE),
                }
            },
        ]);
        let expected = if watched {
            CacheChange::Confirmed
        } else {
            CacheChange::Candidate(Some(CHANGE))
        };
        assert!(matches!(
            drain(&mut b).as_slice(),
            [
                Event::Failed(Error::ConnectionFailed),
                Event::PeerCacheChange {
                    peer: PEER,
                    change
                },
                Event::Disconnected { link: LINK, .. }
            ] if *change == expected
        ));
        let ack = watched.then_some((token, 3));
        assert_eq!(state.borrow().change_acks, ack.as_slice());
    }
}

#[test]
fn out_of_sync_on_hash_and_output_does_not_retry_old_operations() {
    for during_hash in [true, false] {
        let (mut b, state) = setup(true);
        {
            let mut s = state.borrow_mut();
            s.hash = Some(HASH);
            s.hash_characteristic = true;
            s.out_of_sync = during_hash;
        }
        let saved = layout_for(&state.borrow());
        b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
        if !during_hash {
            assert_connected(&drain(&mut b), None);
            state.borrow_mut().out_of_sync = true;
            state.borrow_mut().moved_report = true;
            let id = WriteId {
                link: LINK,
                sequence: 1,
            };
            b.write(id, ServiceId(0), ReportType::Output, Some(9), &[1])
                .unwrap();
        }
        let events = drain(&mut b);
        let invalidated = events
            .iter()
            .position(|e| matches!(e, Event::LayoutInvalidated { link: LINK }))
            .unwrap();
        assert!(events[invalidated + 1..].iter().any(|e| matches!(
            e,
            Event::Connected {
                link: LINK,
                layout: Some(_),
                ..
            }
        )));
        assert!(!events.iter().any(|e| matches!(e, Event::Written { .. })));
        assert_eq!(
            state
                .borrow()
                .gatt
                .iter()
                .filter(|r| **r == Write(21, true))
                .count(),
            usize::from(!during_hash)
        );
    }
}

#[test]
fn out_of_sync_retires_the_cache_if_the_profile_closes_first() {
    let (mut b, state) = setup(true);
    let saved = layout_for(&state.borrow());
    b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
    assert_connected(&drain(&mut b), None);
    {
        let mut s = state.borrow_mut();
        s.hold_output = true;
        s.out_of_sync = true;
        s.full = 1;
        s.gatt.clear();
    }
    let id = WriteId {
        link: LINK,
        sequence: 1,
    };
    b.write(id, ServiceId(0), ReportType::Output, Some(9), &[1])
        .unwrap();
    b.disconnect(LINK);
    release(&state);
    assert!(matches!(
        drain(&mut b).as_slice(),
        [
            Event::PeerCacheChange {
                peer: PEER,
                change: CacheChange::Confirmed
            },
            Event::Disconnected { link: LINK, .. }
        ]
    ));
    assert_eq!(state.borrow().gatt, [Write(21, true)]);
}

#[test]
fn broken_change_subscription_rediscovers_without_saving_unwatched_handles() {
    for (warm, missing) in [(true, false), (true, true), (false, false)] {
        let (mut b, state) = setup(true);
        state.borrow_mut().change_properties = Some(0x20);
        let saved = layout_for(&state.borrow());
        {
            let mut s = state.borrow_mut();
            s.moved_report = true;
            s.missing_change_cccd = missing;
            s.change_subscription_error = Some(true);
        }
        b.connect(LINK, PEER.into(), false, warm.then_some(&saved))
            .unwrap();
        let events = drain(&mut b);
        assert_connected(&events, None);
        assert!(matches!(
            events.as_slice(),
            [
                Event::Security { .. },
                Event::LayoutInvalidated { link: LINK },
                Event::Connected { .. },
                ..
            ]
        ));
        let s = state.borrow();
        assert!(!s.gatt.contains(&SUBSCRIPTIONS[0]));
        assert!(s.gatt.contains(&Subscribe(16, 19, false)));
        assert_eq!(
            s.gatt
                .iter()
                .filter(|r| **r == Subscribe(CHANGE, CHANGE_CCCD, true))
                .count(),
            if warm && !missing { 2 } else { 1 }
        );
    }
}

#[test]
fn matching_hash_validates_handles_when_the_change_cccd_is_broken() {
    let (mut b, state) = setup(true);
    {
        let mut s = state.borrow_mut();
        s.change_properties = Some(0x20);
        s.change_subscription_error = Some(true);
        s.hash = Some(HASH);
        s.hash_characteristic = true;
    }
    let saved = layout_for(&state.borrow());
    assert_eq!(saved.hash.map(|hash| hash.0), Some(HASH));
    b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
    let events = drain(&mut b);
    assert_connected(&events, None);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::LayoutInvalidated { .. }))
    );
    assert_eq!(
        state.borrow().gatt,
        [
            Hash,
            Subscribe(CHANGE, CHANGE_CCCD, true),
            SUBSCRIPTIONS[0],
            SUBSCRIPTIONS[1],
            MAPS[0],
            MAPS[1]
        ]
    );
}

#[test]
fn transient_change_subscription_failure_leaves_the_saved_layout_valid() {
    for immediate in [true, false] {
        let (mut b, state) = setup(true);
        {
            let mut s = state.borrow_mut();
            s.change_properties = Some(0x20);
            s.reject_subscribe = immediate;
            s.change_subscription_error = Some(false);
        }
        let saved = layout_for(&state.borrow());
        b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
        let events = drain(&mut b);
        assert_eq!(events.len(), 2);
        assert_closed(
            &events,
            if immediate {
                Error::Busy
            } else {
                Error::Timeout
            },
        );
        {
            let mut s = state.borrow_mut();
            assert_eq!(s.gatt, [Services, Subscribe(CHANGE, CHANGE_CCCD, true)]);
            s.reject_subscribe = false;
            s.change_subscription_error = None;
            s.gatt.clear();
        }
        b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
        assert_connected(&drain(&mut b), None);
        assert_eq!(state.borrow().gatt.first(), Some(&Services));
    }
}

fn pending_fresh_subscription(failure: Option<bool>) -> (Backend<Mock>, Rc<RefCell<State>>) {
    let (mut b, state) = setup(true);
    state.borrow_mut().change_properties = Some(0x20);
    let saved = layout_for(&state.borrow());
    b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
    assert_connected(&drain(&mut b), None);
    {
        let mut s = state.borrow_mut();
        s.moved_report = true;
        s.hold = true;
        s.fail_subscribe = failure;
    }
    notify(&state, CHANGE, CHANGED);
    assert!(matches!(
        drain(&mut b).as_slice(),
        [Event::LayoutInvalidated { link: LINK }]
    ));
    assert_eq!(
        state.borrow().gatt.last(),
        Some(&Subscribe(CHANGE, CHANGE_CCCD, true))
    );
    release(&state);
    assert!(drain(&mut b).is_empty());
    assert_eq!(state.borrow().gatt.last(), Some(&Subscribe(16, 19, false)));
    (b, state)
}

#[test]
fn fresh_reports_use_the_rebuilt_runtime_during_subscriptions() {
    let (mut b, state) = pending_fresh_subscription(None);
    notify(&state, 15, &[4]); // The old input handle.
    notify(&state, 16, &[1]);
    notify(&state, 55, &[8]); // Its mapping is known even before its CCCD write.
    notify(&state, 16, &[0]);
    let events = drain(&mut b);
    assert!(matches!(
        events.first(),
        Some(Event::InputReady { link: LINK, .. })
    ));
    assert_eq!(input_values(&events), [(0, 1), (1, 8), (0, 0)]);
    release(&state);
    assert!(drain(&mut b).is_empty());
    assert_eq!(state.borrow().gatt.last(), Some(&SUBSCRIPTIONS[1]));
    notify(&state, 16, &[2]);
    notify(&state, 55, &[4]);
    notify(&state, 16, &[0]);
    notify(&state, 55, &[0]);
    assert_eq!(
        input_values(&drain(&mut b)),
        [(0, 2), (1, 4), (0, 0), (1, 0)]
    );
    release(&state);
    let events = drain(&mut b);
    assert!(
        matches!(events.first(), Some(Event::SubscriptionsReady { link: LINK, layout: Some(layout), reused: false }) if *layout == layout_for(&state.borrow()))
    );
    assert!(input_values(&events).is_empty());
}

fn input_values(events: &[Event]) -> Vec<(u16, u8)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Input(report) => Some((report.service.0, report.payload()[0])),
            _ => None,
        })
        .collect()
}

#[test]
fn early_input_stops_on_failure_another_change_or_close() {
    enum End {
        Fail,
        Invalidate,
        Close,
    }
    for end in [End::Fail, End::Invalidate, End::Close] {
        let (mut b, state) = pending_fresh_subscription(matches!(end, End::Fail).then_some(true));
        notify(&state, 16, &[1]);
        assert_eq!(input_values(&drain(&mut b)), [(0, 1)]);
        match end {
            End::Fail => {}
            End::Invalidate => notify(&state, CHANGE, CHANGED),
            End::Close => b.disconnect(LINK),
        }
        release(&state);
        notify(&state, 16, &[2]);
        state.borrow_mut().hold = false;
        let events = drain(&mut b);
        assert!(input_values(&events).is_empty());
        if matches!(end, End::Invalidate) {
            assert!(matches!(
                events.first(),
                Some(Event::LayoutInvalidated { link: LINK })
            ));
            assert!(events.iter().any(|e| matches!(e,
                Event::Connected { link: LINK, layout: Some(layout), .. } if *layout == layout_for(&state.borrow()))));
        } else if matches!(end, End::Fail) {
            assert!(matches!(
                events.as_slice(),
                [
                    Event::SetupFailed { link: LINK, .. },
                    Event::Disconnected { link: LINK, .. }
                ]
            ));
        } else {
            assert!(matches!(
                events.as_slice(),
                [Event::Disconnected { link: LINK, .. }]
            ));
        }
    }
}

#[test]
fn cold_change_precedes_admission_and_fresh_discovery_runs_once() {
    let (mut b, state) = setup(true);
    {
        let mut s = state.borrow_mut();
        s.change_properties = Some(0x20);
        s.events.push_back(Raw::Incoming {
            attempt: 42,
            peer: PEER,
        });
        s.events.push_back(Raw::CacheCandidate {
            peer: PEER,
            handle: Some(CHANGE),
        });
    }
    assert!(matches!(
        drain(&mut b).as_slice(),
        [
            Event::PeerCacheChange {
                peer: PEER,
                change: CacheChange::Candidate(Some(CHANGE))
            },
            Event::Incoming {
                attempt: 42,
                peer: PEER
            },
        ]
    ));
    b.incoming(42, Some(LINK), None).unwrap();
    let token = state.borrow().token;
    {
        let mut s = state.borrow_mut();
        s.events.push_front(Raw::CacheCandidate {
            peer: PEER,
            handle: Some(CHANGE),
        });
        s.events.push_back(Raw::Notification {
            token,
            handle: CHANGE,
            early: true,
            data: Data::new(CHANGED).unwrap(),
        });
    }
    let events = drain(&mut b);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Connected { link: LINK, .. }))
    );
    assert!(
        events
            .iter()
            .all(|e| !matches!(e, Event::Input(_) | Event::LayoutInvalidated { .. }))
    );
    assert_eq!(
        state.borrow().gatt.iter().filter(|r| **r == Hash).count(),
        1
    );
    state.borrow_mut().events.push_back(Raw::Disconnected {
        token,
        error: Some(Error::InputOverflow),
    });
    assert!(matches!(
        drain(&mut b).as_slice(),
        [Event::Disconnected { link: LINK, .. }]
    ));
}

#[test]
fn narrowed_discovery_watches_changes_without_dropping_information_for_a_gatt_fault() {
    for malformed in [1, 100] {
        let (mut b, state) = setup(true);
        {
            let mut s = state.borrow_mut();
            s.information = true;
            s.malformed = Some(malformed);
            s.change_properties = Some(0x20);
        }
        b.connect(LINK, PEER.into(), false, None).unwrap();
        let events = drain(&mut b);
        assert_connected(&events, None);
        assert!(matches!(
            events.as_slice(),
            [
                Event::Security { .. },
                Event::LayoutInvalidated { link: LINK },
                Event::Connected { .. },
                ..
            ]
        ));
        {
            let mut s = state.borrow_mut();
            assert!(s.gatt.contains(&Subscribe(CHANGE, CHANGE_CCCD, true)));
            assert_eq!(s.gatt.contains(&Read(102, false)), malformed == 1);
            assert_eq!(s.gatt.contains(&Read(202, false)), malformed == 1);
            s.hold = true;
        }
        notify(&state, CHANGE, CHANGED);
        assert!(matches!(
            drain(&mut b).as_slice(),
            [Event::LayoutInvalidated { link: LINK }]
        ));
        assert_eq!(
            state.borrow().gatt.last(),
            Some(&Subscribe(CHANGE, CHANGE_CCCD, true))
        );
        notify(&state, CHANGE, CHANGED);
        assert!(drain(&mut b).is_empty());
        state.borrow_mut().hold = false;
        release(&state);
        let events = drain(&mut b);
        assert!(matches!(
            events.first(),
            Some(Event::Connected {
                link: LINK,
                layout: None,
                ..
            })
        ));
        assert_eq!(
            state.borrow().gatt.iter().filter(|r| **r == Hash).count(),
            3
        );
    }
}

#[test]
fn robust_caching_preserves_supported_feature_bits_and_a_rejection_is_optional() {
    for (initial, rejected, write) in [
        (&[][..], false, Some(&[1][..])),
        (&[0x20, 0x40][..], false, Some(&[0x21, 0x40][..])),
        (&[0x21, 0x40][..], false, None),
        (&[0x20, 0x40][..], true, Some(&[0x21, 0x40][..])),
    ] {
        let (mut b, state) = setup(true);
        {
            let mut s = state.borrow_mut();
            s.change_properties = Some(0x20);
            s.hash = Some(HASH);
            s.hash_characteristic = true;
            s.features = Some(initial.to_vec());
            s.reject_features_write = rejected;
        }
        let saved = layout_for(&state.borrow());
        b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
        assert_connected(&drain(&mut b), None);
        let s = state.borrow();
        assert!(s.gatt.contains(&Read(FEATURES, false)));
        assert_eq!(
            s.writes
                .iter()
                .filter(|(handle, _)| *handle == FEATURES)
                .map(|(_, bytes)| bytes.as_slice())
                .collect::<Vec<_>>(),
            write.into_iter().collect::<Vec<_>>()
        );
        assert!(s.gatt.contains(&SUBSCRIPTIONS[0]));
    }
}

#[test]
fn att_error_on_saved_service_listing_triggers_discovery() {
    let (mut b, state) = setup(true);
    state.borrow_mut().services_error = Some((Error::ConnectionFailed, true));
    let saved = layout();
    b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
    assert_connected(&drain(&mut b), Some(&saved));
    assert_eq!(
        state.borrow().gatt,
        [&[Services], DISCOVERY.as_slice()].concat()
    );
}

#[test]
fn host_confirmation_failures_end_setup_without_full_discovery() {
    for (probe, rejected) in [
        (SAVED_HASH, true),
        (SAVED_HASH, false),
        (Services, true),
        (Services, false),
    ] {
        let (mut b, state) = setup(true);
        let saved = if probe == SAVED_HASH {
            layout_with_hash()
        } else {
            layout()
        };
        let error = if rejected {
            Error::Busy
        } else {
            Error::Timeout
        };
        {
            let mut s = state.borrow_mut();
            if probe == SAVED_HASH {
                s.reject_hash = rejected;
                s.hash_error = Some((error, false));
            } else {
                s.reject_services = rejected;
                s.services_error = Some((error, false));
            }
        }
        b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
        let events = drain(&mut b);
        assert_eq!(events.len(), 2);
        assert_closed(&events, error);
        assert_eq!(state.borrow().gatt, [probe]);
    }
}

#[test]
fn att_cccd_failure_rediscovers_and_host_cccd_failure_closes() {
    for (saved, failure) in [
        (true, Some(true)),
        (true, Some(false)),
        (true, None),
        (false, Some(true)),
        (false, Some(false)),
        (false, None),
    ] {
        let (mut b, state) = setup(true);
        state.borrow_mut().fail_subscribe = failure;
        state.borrow_mut().reject_subscribe = failure.is_none();
        let saved_layout = layout();
        b.connect(LINK, PEER.into(), false, saved.then_some(&saved_layout))
            .unwrap();
        let events = drain(&mut b);
        let mut requests = if saved {
            vec![Services, SUBSCRIPTIONS[0]]
        } else {
            DISCOVERY[..19].to_vec()
        };
        if saved && failure == Some(true) {
            assert_connected(&events, Some(&saved_layout));
            requests.extend(DISCOVERY);
        } else {
            assert_eq!(events.len(), 2);
            assert_closed(&events, Error::ConnectionFailed);
        }
        assert_eq!(state.borrow().gatt, requests);
    }
}

#[test]
fn discovery_rejects_malformed_characteristics_and_bounds_table_rows() {
    // The table fills during the service listing, or later inside the first HID service.
    for (malformed, completion_error, vendor_services) in [
        (Some(240), None, 0),
        (None, Some((240, true)), 0),
        (None, None, MAX_ATTRIBUTES as u16),
        (None, None, MAX_ATTRIBUTES as u16 - 6),
    ] {
        let overflow = vendor_services != 0;
        let (mut b, state) = setup(true);
        {
            let mut s = state.borrow_mut();
            s.information = !overflow;
            s.vendor_services = vendor_services;
            s.malformed = malformed;
            s.characteristics_error = completion_error;
        }
        b.connect(LINK, PEER.into(), false, None).unwrap();
        assert_narrowed_hid(&mut b, &state, 2);
        let s = state.borrow();
        assert_eq!(
            s.gatt
                .iter()
                .filter(|r| **r == Characteristics(240, 259))
                .count(),
            usize::from(!overflow)
        );
        assert_eq!(s.gatt.contains(&Read(102, false)), !overflow);
    }

    // A fault in the HID service, or a host failure that ends a faulty listing, closes the link
    // without a narrower attempt.
    for (service, completion_error, expected) in [
        (10, None, Error::UnsupportedHid),
        (240, Some((240, false)), Error::Timeout),
    ] {
        let (mut b, state) = setup(true);
        {
            let mut s = state.borrow_mut();
            s.information = service == 240;
            s.malformed = Some(service);
            s.characteristics_error = completion_error;
        }
        b.connect(LINK, PEER.into(), false, None).unwrap();
        let events = drain(&mut b);
        assert_eq!(events.len(), 2);
        assert_closed(&events, expected);
        let s = state.borrow();
        assert_eq!(s.gatt.iter().filter(|r| **r == Services).count(), 1);
        assert_eq!(s.gatt.last(), Some(&Characteristics(service, service + 19)));
    }
}

fn assert_narrowed_hid(b: &mut Backend<Mock>, state: &Rc<RefCell<State>>, listings: usize) {
    let events = drain(b);
    assert_connected(&events, None);
    assert!(
        events[3..]
            .iter()
            .all(|e| matches!(e, Event::Information { .. }))
    );
    {
        let s = state.borrow();
        assert_eq!(s.gatt.iter().filter(|r| **r == Hash).count(), 1);
        assert_eq!(s.gatt.iter().filter(|r| **r == Services).count(), listings);
        assert!(!s.gatt.contains(&Read(HASH_HANDLE, false)));
        assert_eq!(s.gatt.iter().filter(|r| **r == MAPS[0]).count(), 1);
        assert_eq!(s.gatt.iter().filter(|r| **r == MAPS[1]).count(), 1);
    }
    notify(state, 15, &[0x37]);
    notify(state, 55, &[0x81]);
    assert!(matches!(&drain(b)[..], [Event::Input(a), Event::Input(b)]
        if a.service == ServiceId(0) && a.report_id == 9 && a.payload() == [0x37]
        && b.service == ServiceId(1) && b.report_id == 9 && b.payload() == [0x81]));
}

#[test]
fn include_below_the_current_page_start_narrows_discovery() {
    let (mut b, state) = setup(true);
    {
        let mut s = state.borrow_mut();
        s.information = true;
        s.bad_include = true;
    }
    b.connect(LINK, PEER.into(), false, None).unwrap();
    assert_narrowed_hid(&mut b, &state, 2);
    assert!(
        state
            .borrow()
            .gatt
            .windows(3)
            .any(|page| page == [Includes(240, 259), Includes(243, 259), Services,])
    );
}

#[test]
fn a_battery_service_fault_narrows_discovery_to_hid() {
    let (mut b, state) = setup(true);
    {
        let mut s = state.borrow_mut();
        s.information = true;
        s.malformed = Some(100);
    }
    b.connect(LINK, PEER.into(), false, None).unwrap();
    assert_narrowed_hid(&mut b, &state, 2);
    let s = state.borrow();
    assert_eq!(
        s.gatt
            .iter()
            .filter(|r| **r == Characteristics(100, 119))
            .count(),
        1
    );
    assert!(!s.gatt.contains(&Read(102, false)));
    assert!(!s.gatt.contains(&Read(202, false)));
}

#[test]
fn primary_services_without_hid_stop_after_one_listing() {
    let (mut b, state) = setup(true);
    {
        let mut s = state.borrow_mut();
        s.information = true;
        s.no_hid = true;
    }
    b.connect(LINK, PEER.into(), false, None).unwrap();
    let events = drain(&mut b);
    assert_eq!(events.len(), 2);
    assert_closed(&events, Error::UnsupportedHid);
    assert_eq!(state.borrow().gatt, [Hash, Services]);
}

#[test]
fn host_report_reference_failure_ends_discovery() {
    let (mut b, state) = setup(true);
    state.borrow_mut().read_error = Some((16, false));
    b.connect(LINK, PEER.into(), false, None).unwrap();
    let events = drain(&mut b);
    assert_closed(&events, Error::Timeout);
    assert_eq!(state.borrow().gatt, DISCOVERY[..8]);
    state.borrow_mut().read_error = Some((16, true));
    state.borrow_mut().gatt.clear();
    b.connect(LINK, PEER.into(), false, None).unwrap();
    assert_closed(&drain(&mut b), Error::UnsupportedHid);
    assert_eq!(
        state.borrow().gatt,
        [&DISCOVERY[..16], &DISCOVERY[1..16], &DISCOVERY[1..16]].concat()
    );
}

#[test]
fn unusable_saved_layouts_use_full_discovery() {
    let table = layout().table.unwrap();
    let edit = |keep: fn(u32) -> bool, change_properties: bool| {
        let rows = table
            .rows()
            .iter()
            .filter_map(|row| {
                let (handle, _, _, _) = row.stored_parts();
                if !keep(handle) {
                    return None;
                }
                if change_properties && handle == 14 {
                    return Some(Attribute::characteristic(14, 2, 15, 0x2a4du16.into()).unwrap());
                }
                Some(*row)
            })
            .collect();
        Layout {
            table: Some(Table::new(rows).unwrap()),
            ..layout()
        }
    };
    for invalid in [
        edit(|h| h != 57, false),
        edit(|h| !matches!(h, 14..=17 | 54..=57), false),
        edit(|_| true, true),
        Layout {
            table: None,
            ..layout()
        },
        Layout {
            maps: vec![ReportMap(MAP.to_vec())],
            ..layout()
        },
        Layout {
            maps: vec![ReportMap(vec![0xc0]); 2],
            ..layout()
        },
    ] {
        let (mut b, state) = setup(true);
        b.connect(LINK, PEER.into(), false, Some(&invalid)).unwrap();
        assert_connected(&drain(&mut b), Some(&layout()));
        assert_eq!(state.borrow().gatt, DISCOVERY);
    }
}

#[test]
fn early_notifications_follow_connected_and_keep_the_newest_32_in_order() {
    let (mut b, state) = setup(true);
    state.borrow_mut().hold = true;
    b.connect(LINK, PEER.into(), false, Some(&layout()))
        .unwrap();
    // The mock has queued security but has not answered the primary-service check.
    for value in 0..34 {
        notify(&state, 15, &[value]);
    }
    let events = drain(&mut b);
    assert!(matches!(events.get(1), Some(Event::InputReady { .. })));
    let input: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Input(report) => Some(report.payload()[0]),
            _ => None,
        })
        .collect();
    assert_eq!(input, (2..34).collect::<Vec<_>>());
    assert_eq!(state.borrow().gatt.last(), Some(&SUBSCRIPTIONS[0]));
    assert!(!b.can_write(LINK));
}

#[test]
fn incoming_connection_uses_the_saved_layout() {
    let (mut b, state) = setup(true);
    state.borrow_mut().events.push_back(Raw::Incoming {
        attempt: 42,
        peer: PEER,
    });
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Incoming { .. })
    ));
    b.incoming(42, Some(LINK), Some(&layout())).unwrap();
    assert_connected(&drain(&mut b), None);
    assert_eq!(
        state.borrow().gatt,
        [
            Services,
            SUBSCRIPTIONS[0],
            SUBSCRIPTIONS[1],
            MAPS[0],
            MAPS[1]
        ]
    );
}

#[test]
fn information_reads_subscribes_polls_and_refreshes_without_discovery() {
    for fail in [false, true] {
        let (mut b, state) = setup(true);
        state.borrow_mut().information = true;
        state.borrow_mut().fail_info_reads = fail;
        let saved = layout_for(&state.borrow());
        b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
        block_on(b.poll());
        assert!(matches!(b.next_event(), Some(Event::Security { .. })));
        assert!(matches!(b.next_event(), Some(Event::Connected { .. })));
        assert!(b.info_busy(LINK));
        let mut events: Vec<_> = b.next_event().into_iter().collect();
        let mut wrote = false;
        for _ in 0..20 {
            block_on(b.poll());
            while let Some(e) = b.next_event() {
                events.push(e);
            }
            if !wrote && b.can_write(LINK) && b.info_busy(LINK) {
                b.write(
                    WriteId {
                        link: LINK,
                        sequence: 55,
                    },
                    ServiceId(1),
                    ReportType::Output,
                    Some(9),
                    &[2],
                )
                .unwrap();
                wrote = true;
            }
        }
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Written { result: Ok(()), .. }))
        );
        assert!(
            matches!(events.first(), Some(Event::Information { uuid: 0x180f, instance: 0, bytes, success: true, .. }) if **bytes == [2])
        );
        let info: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                Event::Information {
                    uuid,
                    instance,
                    bytes,
                    success,
                    ..
                } if *uuid != 0x180f => Some((*uuid, *instance, &**bytes, *success)),
                _ => None,
            })
            .collect();
        let expected: &[(u16, u8, &[u8])] = &[
            (0x2a19, 0, &[51]),
            (0x2904, 0, &[4, 0, 0, 0, 0, 0, 0]),
            (0x2a19, 1, &[80]),
            (0x2a26, 0, b"1.2.3"),
            (0x2a00, 0, b"Full device name"),
        ];
        assert!(
            info.into_iter()
                .eq(expected.iter().map(|&(uuid, instance, value)| (
                    uuid,
                    instance,
                    if fail { &[] } else { value },
                    !fail
                )))
        );
        let mut initial = vec![Services];
        initial.extend(SUBSCRIPTIONS);
        initial.push(INFO[0]);
        initial.push(Write(61, true));
        initial.extend(&INFO[1..]);
        initial.extend(MAPS);
        assert_eq!(state.borrow().gatt, initial);
        assert!(!b.info_busy(LINK));
        assert!(b.can_write(LINK));
        NOW.set(59_999);
        assert!(drain(&mut b).is_empty());
        assert_eq!(state.borrow().gatt, initial);
        NOW.set(60_000);
        assert!(matches!(
            &drain(&mut b)[..],
            [Event::Information {
                uuid: 0x2a19,
                instance: 1,
                ..
            }]
        ));
        initial.push(Read(142, false));
        assert_eq!(state.borrow().gatt, initial);
        b.refresh_info(LINK).unwrap();
        assert!(b.info_busy(LINK));
        let events = drain(&mut b);
        assert_eq!(events.len(), REFRESH.len());
        initial.extend(REFRESH);
        assert_eq!(state.borrow().gatt, initial);
        notify(&state, 102, &[50]);
        notify(&state, 15, &[4]);
        assert!(matches!(&drain(&mut b)[..], [
            Event::Information { uuid: 0x2a19, instance: 0, bytes, success: true, .. },
            Event::Input(_),
        ] if **bytes == [50]));
    }
}

#[test]
fn background_map_check_yields_and_reports_new_maps_after_earlier_input() {
    let (mut b, state) = setup(true);
    state.borrow_mut().hash = Some(HASH);
    state.borrow_mut().changed_map = true;
    state.borrow_mut().hash_characteristic = true;
    let saved = layout_with_hash();
    b.connect(LINK, PEER.into(), false, Some(&saved)).unwrap();
    block_on(b.poll());
    let events: Vec<_> = std::iter::from_fn(|| b.next_event()).collect();
    assert_connected(&events, None);
    assert_eq!(
        state.borrow().gatt,
        [SAVED_HASH, SUBSCRIPTIONS[0], SUBSCRIPTIONS[1], MAPS[0]]
    );
    block_on(b.poll());
    assert!(b.can_write(LINK));
    b.write(
        WriteId {
            link: LINK,
            sequence: 55,
        },
        ServiceId(1),
        ReportType::Output,
        Some(9),
        &[2],
    )
    .unwrap();
    notify(&state, 55, &[1]);
    let events = drain(&mut b);
    assert!(
        matches!(&events[..], [Event::Written { .. }, Event::Input(input), Event::Layout { layout, .. }]
        if input.payload() == [1] && *layout == layout_for(&state.borrow()))
    );
    assert_eq!(
        state.borrow().gatt,
        [
            SAVED_HASH,
            SUBSCRIPTIONS[0],
            SUBSCRIPTIONS[1],
            MAPS[0],
            Write(61, true),
            MAPS[1]
        ]
    );
    notify(&state, 55, &[2]);
    assert!(matches!(&drain(&mut b)[..], [Event::Input(input)] if input.payload() == [2]));
}

#[test]
fn an_invalid_map_closes_the_link_but_a_failed_read_does_not() {
    for failure in [0, 1, 2, 3, 4] {
        let (mut b, state) = setup(true);
        {
            let mut s = state.borrow_mut();
            s.read_error = match failure {
                0 => Some((12, true)),
                1 => Some((52, false)),
                _ => None,
            };
            s.reject_read = (failure == 2).then_some(12);
            s.bad_map = failure == 3;
            s.empty_map = failure == 4;
        }
        b.connect(LINK, PEER.into(), false, Some(&layout()))
            .unwrap();
        let events = drain(&mut b);
        assert_connected(&events, None);
        let mut requests = vec![Services, SUBSCRIPTIONS[0], SUBSCRIPTIONS[1], MAPS[0]];
        if failure != 0 && failure != 2 {
            requests.push(MAPS[1]);
        }
        assert_eq!(state.borrow().gatt, requests);
        if failure >= 3 {
            assert_closed(&events, Error::UnsupportedHid);
        } else {
            assert!(
                events[2..]
                    .iter()
                    .all(|e| matches!(e, Event::Information { .. }))
            );
            assert!(b.can_write(LINK));
            notify(&state, 15, &[4]);
            assert!(matches!(&drain(&mut b)[..], [Event::Input(r)] if r.payload() == [4]));
        }
    }
}

#[test]
fn disabled_ble_declines_every_connection_until_enabled() {
    let (mut b, state) = setup(true);
    b.set_transport(Transport::Classic, true).unwrap();
    b.reconnect(&[PEER.into()]).unwrap();
    b.scan(1, false, true).unwrap();
    b.connect(LINK, PEER.into(), false, None).unwrap();
    connected(&mut b);
    state.borrow_mut().events.push_back(Raw::Incoming {
        attempt: 5,
        peer: PEER,
    });
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Incoming { attempt: 5, .. })
    ));

    b.set_transport(Transport::Ble, false).unwrap();
    assert_eq!(state.borrow().reconnect, [vec![PEER], vec![]]);
    assert_eq!(state.borrow().incoming, [(5, None)]);
    assert_eq!(state.borrow().log.last(), Some(&("scan", 0)));
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Disconnected { link: LINK, .. })
    ));
    assert_eq!(b.incoming(5, Some(LINK), None), Err(Error::NotConnected));

    // Connections, scans, and offers are declined while disabled.
    let other = LinkId {
        slot: 1,
        generation: 2,
    };
    assert_eq!(
        b.connect(other, PEER.into(), false, None),
        Err(Error::UnsupportedTransport)
    );
    assert_eq!(b.scan(1, false, true), Err(Error::UnsupportedTransport));
    b.scan(1, false, false).unwrap();
    b.reconnect(&[PEER.into()]).unwrap();
    state.borrow_mut().events.push_back(Raw::Incoming {
        attempt: 6,
        peer: PEER,
    });
    block_on(b.poll());
    assert!(b.next_profile_event().is_none());
    assert_eq!(state.borrow().incoming, [(5, None), (6, None)]);
    assert_eq!(state.borrow().reconnect.len(), 2);

    // Re-enabling restores the application's latest accept list.
    b.set_transport(Transport::Ble, true).unwrap();
    assert_eq!(state.borrow().reconnect.last(), Some(&vec![PEER]));
    b.scan(1, false, true).unwrap();
    b.connect(other, PEER.into(), false, None).unwrap();
}

#[test]
fn disabled_ble_survives_a_host_restart() {
    let (mut b, state) = setup(true);
    b.reconnect(&[PEER.into()]).unwrap();
    b.set_transport(Transport::Ble, false).unwrap();
    state
        .borrow_mut()
        .events
        .extend([Raw::Restarting(Error::ConnectionFailed), Raw::Ready]);
    block_on(b.poll());
    assert!(matches!(b.next_profile_event(), Some(Event::Restarting(_))));
    assert!(matches!(b.next_profile_event(), Some(Event::Ready)));
    assert_eq!(b.scan(1, false, true), Err(Error::UnsupportedTransport));
    // The application reapplies its settings after Ready.
    b.set_transport(Transport::Ble, false).unwrap();
    b.reconnect(&[PEER.into()]).unwrap();
    assert_eq!(state.borrow().reconnect, [vec![PEER], vec![]]);
    assert_eq!(
        b.connect(LINK, PEER.into(), false, None),
        Err(Error::UnsupportedTransport)
    );

    // Re-enabling uses the list supplied after the restart.
    b.set_transport(Transport::Ble, true).unwrap();
    assert_eq!(state.borrow().reconnect, [vec![PEER], vec![], vec![PEER]]);
    b.connect(LINK, PEER.into(), false, None).unwrap();
}

#[derive(Default)]
struct Store(BTreeMap<RecordKey, Vec<u8>>);

impl RecordStore for Store {
    async fn keys(&mut self) -> Result<Vec<RecordKey>, storage::Error> {
        Ok(self.0.keys().copied().collect())
    }
    async fn available(&mut self) -> Result<usize, storage::Error> {
        Ok(65536)
    }
    async fn load(
        &mut self,
        key: RecordKey,
        out: &mut [u8],
    ) -> Result<Option<usize>, storage::Error> {
        let Some(bytes) = self.0.get(&key) else {
            return Ok(None);
        };
        out.get_mut(..bytes.len())
            .ok_or(storage::Error::TooLarge)?
            .copy_from_slice(bytes);
        Ok(Some(bytes.len()))
    }
    async fn save(&mut self, key: RecordKey, bytes: &[u8]) -> Result<(), storage::Error> {
        self.0.insert(key, bytes.to_vec());
        Ok(())
    }
    async fn remove(&mut self, key: RecordKey) -> Result<(), storage::Error> {
        self.0.remove(&key);
        Ok(())
    }
}

async fn saved_keyboard() -> (Application, Store, Backend<Mock>, Rc<RefCell<State>>) {
    let state = Rc::new(RefCell::new(State::default()));
    let mut radio = Backend::new(Mock(state.clone()), || 0).unwrap();
    let mut store = Store::default();
    storage::open(&mut store).await.unwrap();
    use cordial_core::profiles::{self, Effect, KEYBOARD, Output, Rule, Rules, usage};
    let mut policy = Policy::paired(1, PEER, b"Keyboard");
    let rules = Rules::new(vec![Rule {
        input: usage(7, 0xe0),
        collection: KEYBOARD,
        effect: Effect::Remap(vec![Output {
            usage: usage(7, 0xe2),
            collection: KEYBOARD,
        }]),
    }])
    .unwrap();
    profiles::save_rules(&mut store, 1, &rules).await.unwrap();
    profiles::save_metadata(
        &mut store,
        1,
        &profiles::Metadata {
            name: "Modifiers".into(),
            roles: cordial_core::devices::Roles(rules.roles()),
        },
    )
    .await
    .unwrap();
    policy.profiles.push(1);
    let bond = Bond {
        owner: policy.id,
        identity: PEER,
        complete: true,
        keys: Keys::Ble {
            local: Security::default(),
            peer: Security {
                flags: 1,
                key_size: 16,
                ltk: [42; 16],
                ..Security::default()
            },
        },
    };
    bonds::commit(&mut store, &policy, &bond).await.unwrap();
    let mut app = Application::new(Build {
        development: false,
        version: "test",
        board: "test",
        default_adapter_name: "Test adapter",
        adapter_id: "adapter".into(),
        profile_memory_budget: Some(24 * 1024),
        restart: || panic!("restarted"),
        bootloader: None,
    });
    radio.start().unwrap();
    radio.poll().await;
    let ready = radio.next_profile_event().unwrap();
    assert!(matches!(ready, Event::Ready));
    app.event(ready, &mut store, &mut radio, 0).await;
    app.operate(&mut store, &mut radio, 0, 0).await;
    (app, store, radio, state)
}

async fn deliver(app: &mut Application, store: &mut Store, radio: &mut Backend<Mock>) {
    for event in drain(radio) {
        app.event(event, store, radio, 1).await;
    }
}

fn usb_modifiers(app: &mut Application) -> Vec<u8> {
    let usb = &mut app.manager.forward;
    let mut modifiers = Vec::new();
    while let Some(packet) = usb.packet() {
        if packet.id == cordial_core::forward::REPORT_KEYBOARD {
            modifiers.push(packet.bytes()[0xe0 / 8]);
        }
        usb.complete();
    }
    modifiers
}

#[test]
fn saved_keyboard_forwards_to_usb_while_a_later_subscription_is_pending() {
    block_on(async {
        for failure in [None, Some(false), Some(true)] {
            let (mut app, mut store, mut radio, state) = saved_keyboard().await;
            assert!(
                cordial_core::layouts::save(&mut store, 1, Transport::Ble, &layout_with_hash())
                    .await
            );
            app.manager.forward.enable(true);
            usb_modifiers(&mut app);
            state.borrow_mut().hold = true;
            state.borrow_mut().hash = Some(HASH);
            state.borrow_mut().events.push_back(Raw::Incoming {
                attempt: 1,
                peer: PEER,
            });
            deliver(&mut app, &mut store, &mut radio).await;
            deliver(&mut app, &mut store, &mut radio).await;
            assert_eq!(state.borrow().gatt, [Hash, SUBSCRIPTIONS[0]]);
            state.borrow_mut().fail_subscribe = failure;
            release(&state);
            deliver(&mut app, &mut store, &mut radio).await;
            assert_eq!(state.borrow().gatt.last(), Some(&SUBSCRIPTIONS[1]));
            for (modifier, mapped) in [(1, 4), (0, 0), (2, 2)] {
                notify(&state, 15, &[modifier]);
                deliver(&mut app, &mut store, &mut radio).await;
                assert_eq!(usb_modifiers(&mut app), [mapped]);
            }
            assert_eq!(state.borrow().held.len(), 1);
            assert!(!app.manager.ble_admission());
            if failure == Some(false) {
                state.borrow_mut().hold_disconnect = true;
            }
            release(&state);
            deliver(&mut app, &mut store, &mut radio).await;
            if failure.is_none() {
                assert!(app.manager.ble_admission());
                assert!(usb_modifiers(&mut app).is_empty());
                continue;
            }
            assert_eq!(usb_modifiers(&mut app), [0]);
            if failure == Some(false) {
                let link = app.manager.connections.iter().flatten().next().unwrap();
                assert!(link.closing);
                assert_eq!(link.error, Some(Error::ConnectionFailed));
                release(&state);
                deliver(&mut app, &mut store, &mut radio).await;
                assert!(app.manager.connections.iter().all(Option::is_none));
                assert_eq!(
                    app.manager.devices[0].as_ref().unwrap().error,
                    Some(cordial_core::wire::error(
                        Error::ConnectionFailed,
                        None,
                        false
                    ))
                );
            }
        }
    });
}

#[test]
fn restart_restores_saved_bonds_before_rearming_reconnect() {
    block_on(async {
        let (mut app, mut store, mut radio, state) = saved_keyboard().await;
        assert_eq!(state.borrow().reconnect, [vec![PEER]]);

        {
            let mut host = state.borrow_mut();
            host.bonds.clear();
            host.events
                .extend([Raw::Restarting(Error::RadioUnavailable), Raw::Ready]);
        }
        radio.poll().await;
        let restarting = radio.next_profile_event().unwrap();
        assert!(matches!(restarting, Event::Restarting(_)));
        app.event(restarting, &mut store, &mut radio, 1).await;
        let ready = radio.next_profile_event().unwrap();
        assert!(matches!(ready, Event::Ready));
        assert!(state.borrow().bonds.is_empty());
        app.event(ready, &mut store, &mut radio, 1).await;
        assert_eq!(state.borrow().bonds, [PEER]);
        assert_eq!(state.borrow().reconnect, [vec![PEER]]);
        app.operate(&mut store, &mut radio, 0, 1).await;
        assert_eq!(state.borrow().reconnect, [vec![PEER], vec![PEER]]);
    });
}

fn scans(state: &Rc<RefCell<State>>) -> Vec<u16> {
    state
        .borrow()
        .log
        .iter()
        .filter(|e| e.0 == "scan")
        .map(|e| e.1)
        .collect()
}
#[test]
fn transport_changes_finish_once_the_host_queue_drains() {
    let (mut b, state) = setup(true);
    b.reconnect(&[PEER.into()]).unwrap();
    b.scan(1, false, true).unwrap();
    b.connect(LINK, PEER.into(), false, None).unwrap();
    connected(&mut b);
    state.borrow_mut().events.push_back(Raw::Incoming {
        attempt: 5,
        peer: PEER,
    });
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Incoming { attempt: 5, .. })
    ));

    // Every submission is refused, now and on a repeated call.
    state.borrow_mut().full = 10;
    b.set_transport(Transport::Ble, false).unwrap();
    b.set_transport(Transport::Ble, false).unwrap();
    assert_eq!(state.borrow().reconnect, [vec![PEER]]);
    assert!(state.borrow().incoming.is_empty());
    assert_eq!(scans(&state), [1]);
    assert_eq!(
        b.connect(
            LinkId {
                slot: 1,
                generation: 2
            },
            PEER.into(),
            false,
            None
        ),
        Err(Error::UnsupportedTransport)
    );

    // The queue drains without a host restart; polling completes the change.
    // The retried disconnect is reported on the following poll.
    state.borrow_mut().full = 0;
    block_on(b.poll());
    block_on(b.poll());
    assert_eq!(state.borrow().reconnect, [vec![PEER], vec![]]);
    assert_eq!(state.borrow().incoming, [(5, None)]);
    assert_eq!(scans(&state), [1, 0]);
    let mut disconnected = false;
    while let Some(event) = b.next_profile_event() {
        disconnected |= matches!(event, Event::Disconnected { link: LINK, .. });
    }
    assert!(disconnected);
    let submissions = (
        state.borrow().reconnect.len(),
        state.borrow().incoming.len(),
    );
    for _ in 0..3 {
        block_on(b.poll());
    }
    assert_eq!(
        (
            state.borrow().reconnect.len(),
            state.borrow().incoming.len()
        ),
        submissions,
        "a finished change is not submitted again"
    );
    assert_eq!(scans(&state), [1, 0]);

    // Re-enabling restores the accept list once the queue drains.
    state.borrow_mut().full = 1;
    b.set_transport(Transport::Ble, true).unwrap();
    assert_eq!(state.borrow().reconnect.len(), 2);
    block_on(b.poll());
    assert_eq!(state.borrow().reconnect.last(), Some(&vec![PEER]));
    b.connect(LINK, PEER.into(), false, None).unwrap();
}

#[test]
fn bonded_security_must_match_the_admitted_identity() {
    let (mut b, state) = setup(true);
    b.connect(LINK, PEER.into(), false, Some(&layout()))
        .unwrap();
    for event in &mut state.borrow_mut().events {
        if let Raw::Security { identity, .. } = event {
            identity.address[0] ^= 1;
        }
    }
    assert!(matches!(
        drain(&mut b).as_slice(),
        [Event::Disconnected {
            link: LINK,
            error: Some(Error::AuthenticationFailed)
        }]
    ));
    assert!(state.borrow().gatt.is_empty());
}

#[test]
fn hashless_early_input_checks_its_live_report_reference() {
    for (changed, final_write) in [(false, false), (true, false), (false, true), (true, true)] {
        let (mut b, state) = setup(true);
        state.borrow_mut().hold = true;
        b.connect(LINK, PEER.into(), false, Some(&layout()))
            .unwrap();
        drain(&mut b);
        if final_write {
            release(&state);
            drain(&mut b);
        }
        let before = state.borrow().gatt.len();
        notify(&state, 15, &[1]);
        notify(&state, 15, &[0]);
        assert!(drain(&mut b).is_empty());
        assert_eq!(state.borrow().gatt.len(), before);
        state.borrow_mut().changed_reference = changed;
        release(&state);
        let events = drain(&mut b);
        assert_eq!(
            &state.borrow().gatt[before..before + 3],
            &[Characteristics(14, 16), Descriptors(16, 16), Read(16, true)]
        );
        if changed {
            assert!(input_values(&events).is_empty());
            assert!(
                events
                    .iter()
                    .any(|event| matches!(event, Event::LayoutInvalidated { link: LINK }))
            );
        } else {
            assert_eq!(input_values(&events), [(0, 1), (0, 0)]);
            if final_write {
                assert!(
                    events
                        .iter()
                        .any(|e| matches!(e, Event::SubscriptionsReady { reused: true, .. }))
                );
            } else {
                assert_eq!(state.borrow().gatt.last(), Some(&SUBSCRIPTIONS[1]));
                assert_eq!(state.borrow().held.len(), 1);
            }
        }
    }
}

#[test]
fn reconnect_failures_during_encryption_keep_the_host_classification() {
    for error in [Error::ConnectionFailed, Error::AuthenticationFailed] {
        let (mut b, state) = setup(true);
        b.connect(LINK, PEER.into(), false, Some(&layout()))
            .unwrap();
        {
            // The link drops before the host reports security.
            let mut s = state.borrow_mut();
            let token = s.token;
            s.events.retain(|e| !matches!(e, Raw::Security { .. }));
            s.events.push_back(Raw::Disconnected {
                token,
                error: Some(error),
            });
        }
        block_on(b.poll());
        assert!(matches!(
            b.next_profile_event(),
            Some(Event::Disconnected { link: LINK, error: Some(got) }) if got == error
        ));
        assert!(state.borrow().forgotten.is_empty());
    }

    // Security the host reports without bonded encryption rejects the keys.
    let (mut b, state) = setup(true);
    b.connect(LINK, PEER.into(), false, None).unwrap();
    {
        let mut s = state.borrow_mut();
        for event in s.events.iter_mut() {
            if let Raw::Security { security, .. } = event {
                security.encrypted = Some(false);
            }
        }
    }
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Disconnected {
            error: Some(Error::AuthenticationFailed),
            ..
        })
    ));
}

#[test]
fn a_disconnect_the_host_cannot_queue_is_retried() {
    // An explicit disconnect.
    let (mut b, state) = setup(true);
    b.connect(LINK, PEER.into(), false, None).unwrap();
    connected(&mut b);
    state.borrow_mut().full = 2;
    b.disconnect(LINK);
    assert!(!b.can_write(LINK));
    notify(&state, 15, &[1]);
    block_on(b.poll());
    // The closing link admits nothing while its request waits.
    assert!(b.next_profile_event().is_none());
    block_on(b.poll());
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Disconnected {
            link: LINK,
            error: None
        })
    ));
    assert!(b.next_profile_event().is_none());

    // A link the profile closes after an error.
    let (mut b, state) = setup(true);
    b.connect(LINK, PEER.into(), false, None).unwrap();
    state.borrow_mut().full = 1;
    for event in state.borrow_mut().events.iter_mut() {
        if let Raw::Security { security, .. } = event {
            security.encrypted = Some(false);
        }
    }
    block_on(b.poll());
    assert!(b.next_profile_event().is_none());
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Disconnected {
            error: Some(Error::AuthenticationFailed),
            ..
        })
    ));
}

#[test]
fn adopted_reserve_accepts_encryption_but_rejects_pairing_and_keeps_bond_on_close() {
    let (mut backend, state) = setup(false);
    backend.connect(LINK, PEER.into(), true, None).unwrap();
    block_on(backend.poll());
    while backend.next_profile_event().is_some() {}
    backend.adopt(LINK).unwrap();
    connected(&mut backend);
    let token = state.borrow().token;
    state.borrow_mut().events.push_back(Raw::Security {
        token,
        identity: PEER,
        security: SECURITY,
    });
    block_on(backend.poll());
    assert_eq!(
        backend.pair_reply(LINK, PromptMethod::ConfirmPasskey, true, None),
        Err(Error::StalePrompt)
    );
    assert!(backend.can_write(LINK));
    backend.disconnect(LINK);
    block_on(backend.poll());
    assert!(state.borrow().forgotten.is_empty());
    assert_eq!(state.borrow().bonds, [PEER]);
    assert!(!state.borrow().log.contains(&("promote", 0)));
}

#[test]
fn identity_presence_preserves_the_absent_on_air_address() {
    let (mut b, state) = setup(false);
    state.borrow_mut().events.push_back(Raw::Found {
        kind: cordial_core::model::link::DeviceKind::Unknown,
        address: None,
        connectable: true,
        scan: 1,
        peer: PEER,
        name: "".into(),
        rssi: -40,
    });
    block_on(b.poll());
    assert!(matches!(
        b.next_profile_event(),
        Some(Event::Found {
            address: None,
            peer: PEER,
            connectable: true,
            ..
        })
    ));
}

#[test]
fn radio_failure_closes_the_last_shared_slot() {
    for failure in [
        Raw::Restarting(Error::ConnectionFailed),
        Raw::Failed(Error::RadioUnavailable),
    ] {
        let (mut backend, state) = setup(true);
        let link = LinkId {
            slot: (cordial_core::devices::ACTIVE_CONNECTIONS - 1) as u8,
            ..LINK
        };
        backend.connect(link, PEER.into(), false, None).unwrap();
        state.borrow_mut().events.push_front(failure);
        block_on(backend.poll());
        assert!(matches!(
            backend.next_profile_event(),
            Some(Event::Restarting(_) | Event::Failed(_))
        ));
        assert!(
            matches!(backend.next_profile_event(), Some(Event::Disconnected { link: ended, .. }) if ended == link)
        );
        assert!(backend.next_profile_event().is_none());
    }
}

#[test]
fn radio_faults_pass_an_unanswered_incoming_offer() {
    for failure in [
        Raw::Restarting(Error::ConnectionFailed),
        Raw::Failed(Error::StorageFailed),
    ] {
        let (mut backend, state) = setup(true);
        state.borrow_mut().events.extend([
            Raw::Incoming {
                attempt: 77,
                peer: PEER,
            },
            failure,
        ]);
        block_on(backend.poll());
        assert!(matches!(
            backend.next_profile_event(),
            Some(Event::Restarting(_) | Event::Failed(_))
        ));
        assert_eq!(state.borrow().incoming, [(77, None)]);
        assert_eq!(
            backend.incoming(77, Some(LINK), None),
            Err(Error::NotConnected)
        );
    }
}
