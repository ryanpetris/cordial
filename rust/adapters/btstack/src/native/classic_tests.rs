use super::super::gap::tests::fixture;
use super::*;
use fixture::{Fixture, NOW};
use std::sync::atomic::Ordering::Relaxed;
const MAP: &[u8] = &[
    5, 1, 9, 6, 0xa1, 1, 5, 7, 9, 4, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 1, 0x81, 2, 0xc0,
];
const NUMBERED: &[u8] = &[
    5, 1, 9, 6, 0xa1, 1, 0x85, 4, 5, 7, 9, 4, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 1, 0x81, 2, 0xc0,
];
fn id(slot: usize) -> LinkId {
    LinkId {
        slot: slot as u8,
        generation: slot as u64 + 1,
    }
}
fn peer(n: u8) -> Peer {
    classic_peer([n, 0, 0, 0, 0, 1])
}
fn bond(mut peer: Peer) {
    unsafe {
        sys::gap_store_link_key_for_bd_addr(
            peer.address.as_mut_ptr(),
            [0x35; 16].as_mut_ptr(),
            sys::AUTHENTICATED_COMBINATION_KEY_GENERATED_FROM_P256,
        );
    }
}
fn layout(map: &[u8]) -> Layout {
    Layout {
        maps: vec![ReportMap(map.to_vec())],
        ..Layout::default()
    }
}
fn acl(mut peer: Peer, handle: u16) {
    unsafe {
        assert_eq!(
            sys::gap_connect(peer.address.as_ptr(), sys::BD_ADDR_TYPE_ACL),
            0
        );
        let c = sys::hci_connection_for_bd_addr_and_type(
            peer.address.as_mut_ptr(),
            sys::BD_ADDR_TYPE_ACL,
        )
        .as_mut()
        .unwrap();
        c.con_handle = handle;
    }
}
fn secure(handle: u16) {
    unsafe {
        let c = sys::hci_connection_for_handle(handle).as_mut().unwrap();
        c.authentication_flags |=
            (sys::AUTH_FLAG_CONNECTION_ENCRYPTED | sys::AUTH_FLAG_CONNECTION_AUTHENTICATED) as u16;
        c.encryption_key_size = 16;
        c.encryption_key_type = sys::AUTHENTICATED_COMBINATION_KEY_GENERATED_FROM_P256;
        c.link_key_type = c.encryption_key_type;
    }
}
fn opened(r: &mut Radio, core: &Core, cid: u16, handle: u16, error: u8) {
    let mut tail = [0; 10];
    tail[0] = error;
    tail[7..9].copy_from_slice(&handle.to_le_bytes());
    hid(r, core, sys::HID_SUBEVENT_CONNECTION_OPENED, cid, &tail);
}
fn descriptor(peer: Peer, bytes: &[u8]) -> u16 {
    unsafe {
        let mut address = peer.address;
        let c = sys::hid_host_create_connection(address.as_mut_ptr());
        assert!(!c.is_null());
        sys::hid_descriptor_storage_init(c);
        for &byte in bytes {
            assert!(sys::hid_descriptor_storage_store(c, byte));
        }
        (*c).hid_cid
    }
}
fn hid(r: &mut Radio, core: &Core, event: u32, cid: u16, tail: &[u8]) {
    let mut p = vec![
        sys::HCI_EVENT_HID_META as u8,
        (3 + tail.len()) as u8,
        event as u8,
        cid as u8,
        (cid >> 8) as u8,
    ];
    p.extend(tail);
    r.classic_event(&p, core);
}
fn report(r: &mut Radio, core: &Core, cid: u16, data: &[u8]) {
    let mut tail = ((data.len() + 1) as u16).to_le_bytes().to_vec();
    tail.push(0xa1);
    tail.extend(data);
    hid(r, core, sys::HID_SUBEVENT_REPORT, cid, &tail);
}
fn allocate(r: &mut Radio, core: &Core, n: u8, pairing: bool, saved: Option<&Layout>) -> usize {
    let slot = r.classic.links.iter().position(Option::is_none).unwrap();
    r.classic
        .allocate(Some(id(slot)), peer(n), pairing, saved, core)
        .unwrap()
}
#[test]
fn callback_regressions() {
    let Ok(case) = std::env::var("CORDIAL_CLASSIC_CALLBACKS") else {
        for case in [
            "peer_services",
            "layout",
            "descriptor_errors",
            "invalid_saved",
            "refresh",
            "refresh_short",
            "refresh_lost",
            "pin_pending",
            "pin_refused",
            "pin_sent_finish",
            "security",
            "first_connection",
            "pressure",
            "early",
            "controls",
            "report_size",
            "prompts",
            "capacity",
            "pending",
            "bonds",
            "bounds",
            "pools",
            "descriptor_pool",
            "incoming",
            "memory",
            "descriptor_pressure",
            "ended_acl",
            "incoming_accept",
            "outgoing_saved",
            "incoming_sdp_failure",
            "attempt_wrap",
            "failed_bounds",
        ] {
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "native::classic::tests::callback_regressions",
                        "--nocapture"
                    ])
                    .env("CORDIAL_CLASSIC_CALLBACKS", case)
                    .status()
                    .unwrap()
                    .success(),
                "{case}"
            );
        }
        return;
    };
    let f = Fixture::new(Some(true));
    let core = &f.state.core;
    if case == "peer_services" {
        let mut connection = sys::att_connection_t {
            mtu: 23,
            max_mtu: 23,
            ..unsafe { core::mem::zeroed() }
        };
        let mut response = [0u8; 64];
        let mut request = |bytes: &mut [u8]| {
            let n = unsafe {
                sys::att_handle_request(
                    &mut connection,
                    bytes.as_mut_ptr(),
                    bytes.len() as u16,
                    response.as_mut_ptr(),
                )
            };
            response[..usize::from(n)].to_vec()
        };
        let mut discover = [0x10, 1, 0, 0xff, 0xff, 0, 0x28];
        let reply = request(&mut discover);
        assert_eq!(reply.len(), 8);
        assert_eq!(reply[0], 0x11);
        assert_eq!(word(&reply, 6), 0x1800);
        discover[1..3].copy_from_slice(&(word(&reply, 4) + 1).to_le_bytes());
        let reply = request(&mut discover);
        assert_eq!(reply.len(), 5);
        assert_eq!(reply[0], 1);
        assert_eq!(reply[4], sys::ATT_ERROR_ATTRIBUTE_NOT_FOUND as u8);
        let reply = request(&mut [8, 1, 0, 0xff, 0xff, 0, 0x2a]);
        assert_eq!(reply[0], 9);
        assert_eq!(&reply[4..], b"Cordial");
        let handle = word(&reply, 2);
        let reply = request(&mut [0x12, handle as u8, (handle >> 8) as u8, 0]);
        assert_eq!(reply.len(), 5);
        assert_eq!(reply[0], 1);
        assert_eq!(reply[4], sys::ATT_ERROR_WRITE_NOT_PERMITTED as u8);
        return;
    }
    if case == "pools" {
        macro_rules! pool {
            ($get:ident, $free:ident, $count:expr) => {{
                let mut entries = Vec::new();
                for _ in 0..$count {
                    let c = unsafe { sys::$get() };
                    assert!(!c.is_null());
                    entries.push(c);
                }
                assert!(unsafe { sys::$get() }.is_null());
                for c in entries {
                    unsafe {
                        sys::$free(c);
                    }
                }
                let reused = unsafe { sys::$get() };
                assert!(!reused.is_null());
                unsafe {
                    sys::$free(reused);
                }
            }};
        }
        pool!(
            btstack_memory_hci_connection_get,
            btstack_memory_hci_connection_free,
            CLASSIC_CONNECTIONS + BLE_DEVICES + 1
        );
        pool!(
            btstack_memory_hid_host_connection_get,
            btstack_memory_hid_host_connection_free,
            CLASSIC_CONNECTIONS + 1
        );
        pool!(
            btstack_memory_gatt_client_get,
            btstack_memory_gatt_client_free,
            BLE_CONNECTIONS
        );
        pool!(
            btstack_memory_l2cap_channel_get,
            btstack_memory_l2cap_channel_free,
            3 * (CLASSIC_CONNECTIONS + 1)
        );
        pool!(
            btstack_memory_sm_lookup_entry_get,
            btstack_memory_sm_lookup_entry_free,
            BLE_DEVICES + 1
        );
        pool!(
            btstack_memory_whitelist_entry_get,
            btstack_memory_whitelist_entry_free,
            BLE_DEVICES + 1
        );
        return;
    }
    if case == "descriptor_pool" {
        let mut cids = Vec::new();
        for n in 0..CLASSIC_CONNECTIONS + 1 {
            cids.push(descriptor(
                peer(n as u8 + 1),
                &vec![n as u8; DESCRIPTOR_BYTES],
            ));
        }
        unsafe {
            assert_eq!(sys::hid_descriptor_storage_get_available_space(), 0);
            let c = sys::hid_host_get_connection_for_hid_cid(cids[1]);
            assert!(!sys::hid_descriptor_storage_store(
                sys::hid_host_get_connection_for_hid_cid(*cids.last().unwrap()),
                0
            ));
            sys::hid_descriptor_storage_delete(c);
            assert_eq!(
                usize::from(sys::hid_descriptor_storage_get_available_space()),
                DESCRIPTOR_BYTES
            );
            for (n, &cid) in cids.iter().enumerate().skip(2) {
                let bytes = core::slice::from_raw_parts(
                    sys::hid_descriptor_storage_get_descriptor_data(cid),
                    DESCRIPTOR_BYTES,
                );
                assert!(bytes.iter().all(|&v| v == n as u8));
            }
            sys::hid_descriptor_storage_init(c);
            for _ in 0..DESCRIPTOR_BYTES {
                assert!(sys::hid_descriptor_storage_store(c, 1));
            }
            assert_eq!(sys::hid_descriptor_storage_get_available_space(), 0);
        }
        return;
    }
    if case == "pending" {
        for n in 1..=CLASSIC_CONNECTIONS + 1 {
            acl(peer(n as u8), 0x40 + n as u16);
        }
        let mut r = core.inner.borrow_mut();
        r.classic.enabled = true;
        let i = allocate(&mut r, core, 1, true, None);
        assert_eq!(i, 0);
        bond(peer(2));
        drop(r);
        assert_eq!(
            unsafe { accept(peer(2).address.as_mut_ptr(), sys::HCI_LINK_TYPE_ACL) },
            1
        );
        let mut r = core.inner.borrow_mut();
        allocate(&mut r, core, 2, false, None);
        drop(r);
        bond(peer(42));
        assert_eq!(
            unsafe { accept(peer(42).address.as_mut_ptr(), sys::HCI_LINK_TYPE_ACL) },
            0
        );
        assert_eq!(
            core.inner
                .borrow_mut()
                .classic
                .allocate(Some(id(2)), peer(42), false, None, core),
            Err(Error::Capacity)
        );
        return;
    }
    let mut r = core.inner.borrow_mut();
    r.classic.enabled = true;
    match case.as_str() {
        "memory" => {
            let mut events = queue::Events::new();
            assert_eq!(events.capacity(), queue::BASELINE);
            assert_eq!(core.packets.borrow().capacity(), PACKET_BASELINE);
            assert_eq!(core.controls.borrow().len(), CONTROL_PACKETS);
            assert!(
                core.controls
                    .borrow()
                    .iter()
                    .all(|b| b.capacity() == CONTROL_BYTES)
            );
            for i in 0..BLE_CONNECTIONS {
                for row in 0..64 {
                    assert_eq!(
                        events.push(
                            Some(i),
                            Event::Data {
                                request: row,
                                offset: 0,
                                data: Data::new(&[1; 64]).unwrap()
                            }
                        ),
                        Ok(())
                    );
                }
                assert_eq!(
                    events.push(
                        Some(i),
                        Event::Data {
                            request: 65,
                            offset: 0,
                            data: Data::new(&[1]).unwrap()
                        }
                    ),
                    Err(Error::InputOverflow)
                );
            }
            assert!(events.capacity() < BLE_CONNECTIONS * 64 + queue::RESERVED + ROW_BATCH);
            for _ in 0..100 {
                events.push_back(Event::Failed(Error::StorageFailed));
            }
            let mut rows = 0;
            while events.pop_front().is_some() {
                rows += 1;
            }
            assert_eq!(rows, BLE_CONNECTIONS * 64 + 1);
            assert_eq!(events.capacity(), queue::BASELINE);
            let entry = queue::Events::entry_bytes();
            let packet = core::mem::size_of::<Packet>();
            let buffers = core.controls.borrow().capacity() * core::mem::size_of::<Vec<u8>>()
                + core
                    .controls
                    .borrow()
                    .iter()
                    .map(|b| b.capacity())
                    .sum::<usize>();
            let baseline =
                events.capacity() * entry + core.packets.borrow().capacity() * packet + buffers;
            // This estimate covers native queue storage and payloads. It excludes the
            // Classic event queue, compiled descriptors, the BLE profile's state,
            // deferred scan names, early input, GATT rows that belong to no link,
            // and temporary allocator resize storage. The packet queue grows from
            // its length by the control reserve and one batch.
            let burst = (EVENTS + BLE_CONNECTIONS * 64 + queue::RESERVED + ROW_BATCH - 1) * entry
                + (2 * CONTROL_PACKETS + DATA_PACKETS + ROW_BATCH - 1) * packet
                + buffers
                + BLE_CONNECTIONS * 4096 * 2
                + CLASSIC_LINKS * 4096
                + EVENTS * (128 + CONTROL_BYTES)
                + BLE_CONNECTIONS * 10;
            assert!(baseline <= 13_532);
            assert!(burst <= 150_606);
        }
        "layout" => {
            let i = allocate(&mut r, core, 1, false, Some(&layout(MAP)));
            let cid = descriptor(peer(1), NUMBERED);
            let l = r.classic.links[i].as_mut().unwrap();
            l.cid = cid;
            l.handle = 0x40;
            report(&mut r, core, cid, &[0x31]);
            acl(peer(1), 0x40);
            secure(0x40);
            opened(&mut r, core, cid, 0x40, 0);
            assert!(matches!(r.classic.pop(), Some(AppEvent::Security { .. })));
            assert!(matches!(
                r.classic.pop(),
                Some(AppEvent::Connected { layout: None, .. })
            ));
            assert!(
                matches!(r.classic.pop(), Some(AppEvent::Input(p)) if p.payload() == [0x31] && p.report_id == 0)
            );
            assert!(!r.classic.can_write(id(i)));
            hid(
                &mut r,
                core,
                sys::HID_SUBEVENT_DESCRIPTOR_AVAILABLE,
                cid,
                &[0],
            );
            assert!(
                r.classic.can_write(id(i)),
                "ready {} sdp {} closing {:?} ended {} cached {}",
                r.classic.links[i].as_ref().unwrap().ready,
                r.classic.links[i].as_ref().unwrap().sdp,
                r.classic.links[i].as_ref().unwrap().closing,
                r.classic.links[i].as_ref().unwrap().ended,
                r.classic.links[i].as_ref().unwrap().cached.is_some()
            );
            assert!(r.classic.events.is_empty());
            r.classic_tick(core);
            assert!(
                matches!(r.classic.pop(), Some(AppEvent::Layout { layout: l, .. }) if l == layout(NUMBERED))
            );
            report(&mut r, core, cid, &[4, 0x32]);
            assert!(
                matches!(r.classic.pop(), Some(AppEvent::Input(p)) if p.report_id == 4 && p.payload() == [0x32])
            );
            r.classic_tick(core);
            assert!(r.classic.pop().is_none());
        }
        "descriptor_errors" => {
            let cid = descriptor(peer(1), &[]);
            for (code, bytes, error) in [
                (0, vec![0; DESCRIPTOR_BYTES + 1], Error::UnsupportedHid),
                (0, vec![], Error::UnsupportedHid),
                (7, vec![], Error::Capacity),
                (0x11, vec![], Error::UnsupportedHid),
                (0, vec![0xff], Error::UnsupportedHid),
            ] {
                let saved = layout(MAP);
                let i = allocate(&mut r, core, 1, false, (bytes != [0xff]).then_some(&saved));
                unsafe {
                    let c = sys::hid_host_get_connection_for_hid_cid(cid);
                    sys::hid_descriptor_storage_init(c);
                    for byte in bytes {
                        assert!(sys::hid_descriptor_storage_store(c, byte));
                    }
                }
                r.classic.links[i].as_mut().unwrap().cid = cid;
                hid(
                    &mut r,
                    core,
                    sys::HID_SUBEVENT_DESCRIPTOR_AVAILABLE,
                    cid,
                    &[code],
                );
                assert_eq!(r.classic.links[i].as_ref().unwrap().error, Some(error));
                assert!(!r.classic.links[i].as_ref().unwrap().ready);
                unsafe {
                    sys::hid_descriptor_storage_delete(sys::hid_host_get_connection_for_hid_cid(
                        cid,
                    ));
                }
                r.classic.links[i] = None;
            }
        }
        "invalid_saved" => {
            bond(peer(1));
            let saved = layout(&[0xff]);
            assert!(saved.valid(Transport::Classic));
            r.classic
                .connect(id(0), peer(1), false, Some(&saved), core)
                .unwrap();
            let i = r.classic.slot(id(0)).unwrap();
            assert!(r.classic.links[i].as_ref().unwrap().cached.is_none());
            let cid = descriptor(peer(1), MAP);
            r.classic.links[i].as_mut().unwrap().cid = cid;
            acl(peer(1), 0x40);
            secure(0x40);
            opened(&mut r, core, cid, 0x40, 0);
            assert!(!r.classic.links[i].as_ref().unwrap().ready);
            hid(
                &mut r,
                core,
                sys::HID_SUBEVENT_DESCRIPTOR_AVAILABLE,
                cid,
                &[0],
            );
            assert!(r.classic.links[i].as_ref().unwrap().ready);
            assert!(r.classic.events.iter().any(|e| matches!(e,
                AppEvent::Connected { layout: Some(saved), .. } if saved.maps[0].0 == MAP)));
        }
        "refresh" | "refresh_short" | "refresh_lost" => {
            acl(peer(1), 0x40);
            secure(0x40);
            let i = allocate(&mut r, core, 1, false, Some(&layout(MAP)));
            let cid = descriptor(peer(1), MAP);
            r.classic.links[i].as_mut().unwrap().cid = cid;
            opened(&mut r, core, cid, 0x40, 0);
            r.classic.events.clear();
            drop(r);
            f.receive(&[
                sys::HCI_EVENT_ENCRYPTION_KEY_REFRESH_COMPLETE as u8,
                3,
                0,
                0x40,
                0,
            ]);
            let mut r = core.inner.borrow_mut();
            assert!(!r.classic.links[i].as_ref().unwrap().authenticated);
            r.classic.events.clear();
            report(&mut r, core, cid, &[0x31]);
            report(&mut r, core, cid, &[0x32]);
            r.classic.flush(i, core);
            assert!(r.classic.events.is_empty());
            assert!(!r.classic.can_write(id(i)));
            if case == "refresh_lost" {
                // The controller never reports the refreshed key's size.
                NOW.store(29_999, Relaxed);
                r.classic_tick(core);
                assert_eq!(r.classic.links[i].as_ref().unwrap().error, None);
                NOW.store(30_000, Relaxed);
                r.classic_tick(core);
                assert_eq!(
                    r.classic.links[i].as_ref().unwrap().error,
                    Some(Error::Timeout)
                );
                assert!(
                    r.classic
                        .events
                        .iter()
                        .all(|e| !matches!(e, AppEvent::Input(_)))
                );
                return;
            }
            drop(r);
            // Controller completion validates the refreshed key after both reports arrive.
            f.receive(&[
                0x0e,
                7,
                1,
                8,
                0x14,
                0,
                0x40,
                0,
                if case == "refresh_short" { 1 } else { 16 },
            ]);
            let r = &mut *core.inner.borrow_mut();
            if case == "refresh_short" {
                assert_eq!(
                    r.classic.links[i].as_ref().unwrap().error,
                    Some(Error::AuthenticationFailed)
                );
                assert!(
                    r.classic
                        .events
                        .iter()
                        .all(|e| !matches!(e, AppEvent::Input(_)))
                );
            } else {
                let input: Vec<_> = r
                    .classic
                    .events
                    .iter()
                    .filter_map(|e| match e {
                        AppEvent::Input(p) => Some(p.payload()[0]),
                        _ => None,
                    })
                    .collect();
                assert_eq!(input, [0x31, 0x32]);
                assert!(r.classic.links[i].as_ref().unwrap().authenticated);
            }
        }
        "pin_sent_finish" => {
            let i = allocate(&mut r, core, 1, true, None);
            r.classic.links[i].as_mut().unwrap().prompt = Some(PromptMethod::EnterPin);
            drop(r);
            f.receive(&[0x0e, 4, 1, 0, 0, 0]);
            let mut r = core.inner.borrow_mut();
            r.classic
                .reply(id(i), PromptMethod::EnterPin, true, Some("1234"), core)
                .unwrap();
            drop(r);
            let command = f.until(0x040d);
            assert_eq!(&command[10..14], b"1234");
            let mut r = core.inner.borrow_mut();
            r.classic.finish(i, core);
            assert_eq!(r.classic.pin, [0; 17]);
            assert!(!r.classic.pin_pending);
        }
        "pin_refused" => {
            let i = allocate(&mut r, core, 1, true, None);
            r.classic.links[i].as_mut().unwrap().prompt = Some(PromptMethod::EnterPin);
            drop(r);
            f.receive(&[0x0e, 4, 0, 0, 0, 0]);
            assert_eq!(
                unsafe { sys::gap_pin_code_negative(peer(2).address.as_mut_ptr()) },
                0
            );
            let mut r = core.inner.borrow_mut();
            assert_eq!(
                r.classic
                    .reply(id(i), PromptMethod::EnterPin, true, Some("1234"), core),
                Err(Error::ConnectionFailed)
            );
            assert_eq!(
                r.classic.links[i].as_ref().unwrap().error,
                Some(Error::ConnectionFailed)
            );
            assert!(r.classic.links[i].as_ref().unwrap().ended);
            assert_eq!(r.classic.pin, [0; 17]);
            assert!(!r.classic.pin_pending);
        }
        "pin_pending" => {
            let i = allocate(&mut r, core, 1, true, None);
            r.classic.links[i].as_mut().unwrap().prompt = Some(PromptMethod::EnterPin);
            drop(r);
            // The controller withholds command credit until after the link ends.
            f.receive(&[0x0e, 4, 0, 0, 0, 0]);
            let mut r = core.inner.borrow_mut();
            r.classic
                .reply(id(i), PromptMethod::EnterPin, true, Some("1234"), core)
                .unwrap();
            r.classic.finish(i, core);
            assert_eq!(&r.classic.pin[..4], b"1234");
            assert!(r.classic.pin_pending);
            r.classic.links[i] = None;
            drop(r);
            f.receive(&[0x0e, 4, 1, 0, 0, 0]);
            let command = f.until(0x040d);
            assert_eq!(command[9], 4);
            assert_eq!(&command[10..14], b"1234");
            f.receive(&[0x0e, 4, 1, 0x0d, 4, 0]);
            let r = core.inner.borrow();
            assert_eq!(r.classic.pin, [0; 17]);
            assert!(!r.classic.pin_pending);
        }
        "first_connection" => {
            acl(peer(1), 0x40);
            let i = allocate(&mut r, core, 1, true, None);
            let cid = descriptor(peer(1), MAP);
            r.classic.links[i].as_mut().unwrap().cid = cid;
            opened(&mut r, core, cid, 0x40, 0);
            hid(
                &mut r,
                core,
                sys::HID_SUBEVENT_DESCRIPTOR_AVAILABLE,
                cid,
                &[0],
            );
            report(&mut r, core, cid, &[1]);
            assert!(r.classic.pop().is_none());
            bond(peer(1));
            r.classic_hci(
                &[sys::HCI_EVENT_AUTHENTICATION_COMPLETE as u8, 3, 0, 0x40, 0],
                core,
            );
            assert!(matches!(r.classic.pop(), Some(AppEvent::Bonded { .. })));
            r.classic.adopt(id(i), core).unwrap();
            assert!(r.classic.pop().is_none());
            secure(0x40);
            r.classic_hci(
                &[sys::GAP_EVENT_SECURITY_LEVEL as u8, 4, 0x40, 0, 4, 0],
                core,
            );
            assert!(matches!(r.classic.pop(), Some(AppEvent::Security { .. })));
            assert!(matches!(r.classic.pop(), Some(AppEvent::Connected { .. })));
            assert!(matches!(r.classic.pop(), Some(AppEvent::Input(_))));
        }
        "security" => {
            acl(peer(1), 0x31);
            let i = allocate(&mut r, core, 1, false, Some(&layout(MAP)));
            let l = r.classic.links[i].as_mut().unwrap();
            l.handle = 0x31;
            l.profile = true;
            r.classic_hci(&[8, 4, 0, 0x31, 0, 1], core);
            assert!(r.classic.events.is_empty());
            assert!(!r.classic.links[i].as_ref().unwrap().ready);
            secure(0x31);
            r.classic_hci(
                &[sys::GAP_EVENT_SECURITY_LEVEL as u8, 4, 0x31, 0, 4, 0],
                core,
            );
            assert!(matches!(
                r.classic.pop(),
                Some(AppEvent::Security {
                    security: ConnectionSecurity {
                        encrypted: Some(true),
                        authenticated: Some(true),
                        secure_connections: Some(true),
                        key_size: Some(16),
                        ..
                    },
                    ..
                })
            ));
            assert!(matches!(r.classic.pop(), Some(AppEvent::Connected { .. })));
            unsafe {
                sys::hci_connection_for_handle(0x31)
                    .as_mut()
                    .unwrap()
                    .encryption_key_size = 6;
            }
            r.classic_hci(
                &[sys::GAP_EVENT_SECURITY_LEVEL as u8, 4, 0x31, 0, 0, 0],
                core,
            );
            assert_eq!(
                r.classic.links[i].as_ref().unwrap().error,
                Some(Error::AuthenticationFailed)
            );
            report(&mut r, core, 0, &[1]);
            assert!(r.classic.events.is_empty());
            for event in [
                sys::HCI_EVENT_AUTHENTICATION_COMPLETE,
                sys::HCI_EVENT_ENCRYPTION_CHANGE,
            ] {
                for (code, error) in [
                    (5, Error::AuthenticationFailed),
                    (6, Error::AuthenticationFailed),
                    (0x22, Error::ConnectionFailed),
                ] {
                    let l = r.classic.links[i].as_mut().unwrap();
                    l.ended = false;
                    l.closing = None;
                    r.classic_hci(&[event as u8, 4, code, 0x31, 0, 0], core);
                    assert_eq!(r.classic.links[i].as_ref().unwrap().error, Some(error));
                }
            }
            let l = r.classic.links[i].as_mut().unwrap();
            l.ended = false;
            l.closing = None;
            r.classic_hci(&[8, 4, 0, 0x31, 0, 0], core);
            assert_eq!(
                r.classic.links[i].as_ref().unwrap().error,
                Some(Error::AuthenticationFailed)
            );
        }
        "pressure" => {
            let i = allocate(&mut r, core, 1, false, Some(&layout(MAP)));
            let l = r.classic.links[i].as_mut().unwrap();
            l.authenticated = true;
            l.profile = true;
            l.sdp = true;
            for _ in 0..QUEUE - 1 {
                assert!(r.classic.emit(AppEvent::Ready, core));
            }
            r.classic.ready(i, core);
            let l = r.classic.links[i].as_ref().unwrap();
            assert!(l.ready && l.security_pending && l.closing.is_none());
            r.classic.events.clear();
            r.classic_tick(core);
            assert!(matches!(r.classic.pop(), Some(AppEvent::Security { .. })));
            assert!(!r.classic.links[i].as_ref().unwrap().security_pending);
        }
        "early" => {
            let i = allocate(&mut r, core, 1, false, Some(&layout(MAP)));
            let l = r.classic.links[i].as_mut().unwrap();
            l.cid = 0x50;
            l.handle = 0x40;
            l.sdp = true;
            for byte in 0..40 {
                report(&mut r, core, 0x50, &[byte; 8]);
            }
            assert_eq!(r.classic.links[i].as_ref().unwrap().early.len(), 23 * 11);
            let l = r.classic.links[i].as_mut().unwrap();
            l.authenticated = true;
            l.profile = true;
            r.classic.ready(i, core);
            let mut values = Vec::new();
            while !r.classic.events.is_empty()
                || !r.classic.links[i].as_ref().unwrap().early.is_empty()
            {
                while let Some(event) = r.classic.pop() {
                    if let AppEvent::Input(p) = event {
                        values.push(p.payload()[0]);
                    }
                }
                r.classic_tick(core);
            }
            assert_eq!(values, (17..40).collect::<Vec<_>>());
        }
        "report_size" => {
            let mut c: sys::hid_host_connection_t = unsafe { core::mem::zeroed() };
            c.control_cid = 7;
            c.state = sys::HID_HOST_CONNECTION_ESTABLISHED;
            let bytes = vec![0x35; 512];
            let requests = Cell::new(0);
            let send = |cid| {
                assert_eq!(cid, 7);
                requests.set(requests.get() + 1);
            };
            for (numbered, remote, local, expected) in [
                (true, 514, 1024, Err(Error::HidReportTooLarge)),
                (true, 515, 1024, Ok(())),
                (true, 515, 513, Err(Error::HidReportTooLarge)),
                (false, 514, 513, Ok(())),
                (false, 513, 1024, Err(Error::HidReportTooLarge)),
                (false, 514, 512, Err(Error::HidReportTooLarge)),
            ] {
                c.state = sys::HID_HOST_CONNECTION_ESTABLISHED;
                c.report = ptr::null();
                requests.set(0);
                assert_eq!(
                    set_report(
                        Some(&mut c),
                        sys::HID_REPORT_TYPE_OUTPUT,
                        numbered.then_some(1),
                        &bytes,
                        remote,
                        local,
                        send
                    ),
                    expected
                );
                assert_eq!(requests.get(), usize::from(expected.is_ok()));
                if expected.is_ok() {
                    assert_eq!(c.report, bytes.as_ptr());
                    assert_eq!(c.report_len, 512);
                    assert_eq!(c.report_id, if numbered { 1 } else { 0xffff });
                    assert_eq!(c.report_type, sys::HID_REPORT_TYPE_OUTPUT);
                    assert_eq!(
                        set_report(
                            Some(&mut c),
                            sys::HID_REPORT_TYPE_OUTPUT,
                            Some(1),
                            &[0],
                            515,
                            1024,
                            send
                        ),
                        Err(Error::Busy)
                    );
                    assert_eq!(requests.get(), 1);
                    assert_eq!(c.report, bytes.as_ptr());
                    assert_eq!(c.report_len, 512);
                } else {
                    assert!(c.report.is_null());
                }
            }
            requests.set(0);
            assert_eq!(
                set_report(
                    None,
                    sys::HID_REPORT_TYPE_OUTPUT,
                    Some(1),
                    &[0],
                    515,
                    1024,
                    send
                ),
                Err(Error::ConnectionFailed)
            );
            c.control_cid = 0;
            assert_eq!(
                set_report(
                    Some(&mut c),
                    sys::HID_REPORT_TYPE_OUTPUT,
                    Some(1),
                    &[0],
                    515,
                    1024,
                    send
                ),
                Err(Error::ConnectionFailed)
            );
            assert_eq!(requests.get(), 0);
        }
        "controls" => {
            let i = allocate(&mut r, core, 1, false, None);
            let l = r.classic.links[i].as_mut().unwrap();
            l.cid = 0x50;
            l.ready = true;
            l.authenticated = true;
            l.numbered = true;
            for (code, expected) in [
                (0, Ok(())),
                (1, Err(Error::Busy)),
                (2, Err(Error::UnsupportedHid)),
                (3, Err(Error::UnsupportedHid)),
                (4, Err(Error::UnsupportedHid)),
                (14, Err(Error::ConnectionFailed)),
            ] {
                let op = Control {
                    id: WriteId {
                        link: id(i),
                        sequence: 37,
                    },
                    kind: ReportType::Feature,
                    report: Some(4),
                    bytes: Box::new([]),
                    read: Some(10_000),
                };
                r.classic.links[i].as_mut().unwrap().operation = Some(op);
                hid(
                    &mut r,
                    core,
                    sys::HID_SUBEVENT_GET_REPORT_RESPONSE,
                    0x50,
                    &[code, 2, 0, 4, 0x42],
                );
                assert!(
                    matches!(r.classic.pop(), Some(AppEvent::Read { result, .. }) if result.as_ref().map(|p| { assert_eq!(p.payload(), &[0x42]); }).map_err(|e| *e) == expected)
                );
            }
            r.classic.links[i].as_mut().unwrap().operation = Some(Control {
                id: WriteId {
                    link: id(i),
                    sequence: 38,
                },
                kind: ReportType::Feature,
                report: Some(4),
                bytes: Box::new([]),
                read: Some(10_000),
            });
            NOW.store(10_000, Relaxed);
            r.classic_tick(core);
            assert!(matches!(
                r.classic.pop(),
                Some(AppEvent::Read {
                    result: Err(Error::Timeout),
                    ..
                })
            ));
            assert!(r.classic.links[i].as_ref().unwrap().read_abandoned);
            hid(
                &mut r,
                core,
                sys::HID_SUBEVENT_GET_REPORT_RESPONSE,
                0x50,
                &[0, 2, 0, 4, 0x42],
            );
            assert!(r.classic.pop().is_none());
            assert_eq!(
                r.classic.control(
                    WriteId {
                        link: id(i),
                        sequence: 39
                    },
                    ServiceId(0),
                    ReportType::Feature,
                    Some(4),
                    None,
                    core
                ),
                Err(Error::UnsupportedHid)
            );
            r.classic.links[i].as_mut().unwrap().operation = Some(Control {
                id: WriteId {
                    link: id(i),
                    sequence: 40,
                },
                kind: ReportType::Output,
                report: Some(4),
                bytes: vec![0; 512].into_boxed_slice(),
                read: None,
            });
            hid(
                &mut r,
                core,
                sys::HID_SUBEVENT_SET_REPORT_RESPONSE,
                0x50,
                &[0],
            );
            assert!(matches!(
                r.classic.pop(),
                Some(AppEvent::Written { result: Ok(()), .. })
            ));
            hid(
                &mut r,
                core,
                sys::HID_SUBEVENT_VIRTUAL_CABLE_UNPLUG,
                0x50,
                &[],
            );
            assert_eq!(
                r.classic.links[i].as_ref().unwrap().error,
                Some(Error::AuthenticationFailed)
            );
        }
        "prompts" => {
            let i = allocate(&mut r, core, 1, true, None);
            let mut request = vec![sys::HCI_EVENT_PIN_CODE_REQUEST as u8, 6];
            request.extend(peer(1).address.iter().rev());
            r.classic_hci(&request, core);
            assert!(matches!(
                r.classic.pop(),
                Some(AppEvent::Prompt {
                    method: PromptMethod::EnterPin,
                    ..
                })
            ));
            assert_eq!(
                r.classic
                    .reply(id(i), PromptMethod::EnterPin, true, Some(""), core),
                Err(Error::InvalidArgs)
            );
            assert_eq!(
                r.classic.reply(
                    id(i),
                    PromptMethod::EnterPin,
                    true,
                    Some("01234567890123456"),
                    core
                ),
                Err(Error::InvalidArgs)
            );
            assert_eq!(
                r.classic
                    .reply(id(i), PromptMethod::EnterPin, true, Some("1234"), core),
                Ok(())
            );
            assert_eq!(&r.classic.pin[..4], b"1234");
            r.classic_hci(&[0x0e, 4, 1, 0x0d, 4, 0], core);
            assert_eq!(r.classic.pin, [0; 17]);
            r.classic.pin[..4].copy_from_slice(b"1234");
            request[0] = sys::HCI_EVENT_USER_PASSKEY_REQUEST as u8;
            r.classic_hci(&request, core);
            assert!(matches!(
                r.classic.pop(),
                Some(AppEvent::Prompt {
                    method: PromptMethod::EnterPasskey,
                    ..
                })
            ));
            assert_eq!(
                r.classic.reply(
                    id(i),
                    PromptMethod::EnterPasskey,
                    true,
                    Some("abc123"),
                    core
                ),
                Err(Error::InvalidArgs)
            );
            assert_eq!(
                r.classic.reply(
                    id(i),
                    PromptMethod::EnterPasskey,
                    true,
                    Some("123456"),
                    core
                ),
                Ok(())
            );
            r.classic.links[i].as_mut().unwrap().remote_io =
                sys::SSP_IO_CAPABILITY_DISPLAY_YES_NO as u8;
            request[0] = sys::HCI_EVENT_USER_CONFIRMATION_REQUEST as u8;
            request.extend(42u32.to_le_bytes());
            r.classic_hci(&request, core);
            assert!(
                matches!(r.classic.pop(), Some(AppEvent::Prompt { method: PromptMethod::ConfirmPasskey, value: Some(v), .. }) if &*v == "000042")
            );
            assert_eq!(
                r.classic
                    .reply(id(i), PromptMethod::ConfirmPasskey, false, None, core),
                Ok(())
            );
            request[8..12].copy_from_slice(&1_000_000u32.to_le_bytes());
            r.classic_hci(&request, core);
            assert!(r.classic.pop().is_none());
            let l = r.classic.links[i].as_ref().unwrap();
            assert_eq!(l.error, Some(Error::AuthenticationFailed));
            assert!(l.closing.is_some());
            r.classic.finish(i, core);
            assert_eq!(r.classic.pin, [0; 17]);
        }
        "descriptor_pressure" => {
            let i = allocate(&mut r, core, 1, false, Some(&layout(MAP)));
            let cid = descriptor(peer(1), MAP);
            r.classic.links[i].as_mut().unwrap().cid = cid;
            ALLOCATION_FAILS.store(true, Relaxed);
            r.classic.descriptor(i, core);
            assert!(r.classic.links[i].as_ref().unwrap().cached.is_none());
            assert!(r.classic.links[i].as_ref().unwrap().error.is_none());
            ALLOCATION_FAILS.store(false, Relaxed);
            r.classic.links[i].as_mut().unwrap().cached = Some(layout(NUMBERED));
            for _ in 0..QUEUE {
                assert!(r.classic.emit(AppEvent::Ready, core));
            }
            ALLOCATION_FAILS.store(true, Relaxed);
            for _ in 0..3 {
                r.classic.descriptor(i, core);
            }
            assert!(r.classic.links[i].as_ref().unwrap().cached.is_some());
            assert!(r.classic.links[i].as_ref().unwrap().error.is_none());
            r.classic.events.clear();
            r.classic.descriptor(i, core);
            assert_eq!(
                r.classic.links[i].as_ref().unwrap().error,
                Some(Error::Capacity)
            );
            assert_eq!(
                r.classic
                    .allocate(Some(id(1)), peer(2), false, Some(&layout(MAP)), core),
                Err(Error::Capacity)
            );
            ALLOCATION_FAILS.store(false, Relaxed);
        }
        "ended_acl" => {
            let i = allocate(&mut r, core, 1, true, None);
            bond(peer(1));
            r.classic.finish(i, core);
            assert!(r.classic.links[i].as_ref().unwrap().closing.is_some());
            assert!(!has_key(peer(1)));
            drop(r);
            assert_eq!(
                unsafe { accept(peer(1).address.as_mut_ptr(), sys::HCI_LINK_TYPE_ACL) },
                0
            );
        }
        "failed_bounds" => {
            acl(peer(1), 0x40);
            let i = allocate(&mut r, core, 1, false, None);
            r.classic.links[i].as_mut().unwrap().handle = 0x40;
            r.failure(Error::StorageFailed, core);
            NOW.store(22_000, Relaxed);
            r.tick(core);
            assert!(r.failed && !r.stopping);
            assert!(r.classic.links[i].as_ref().unwrap().abandoned);
            drop(r);
            f.advance(23_001);
            assert_eq!(unsafe { sys::hci_get_state() }, sys::HCI_STATE_OFF);
            assert!(core.inner.borrow().classic.links[i].as_ref().unwrap().ended);
        }
        "incoming_accept" | "outgoing_saved" | "incoming_sdp_failure" | "attempt_wrap" => {
            bond(peer(1));
            acl(peer(1), 0x40);
            secure(0x40);
            let cid;
            if case == "outgoing_saved" {
                r.classic
                    .connect(id(0), peer(1), false, Some(&layout(MAP)), core)
                    .unwrap();
                r.begin_classic(core);
                cid = r.classic.links[0].as_ref().unwrap().cid;
                assert_ne!(cid, 0);
                unsafe {
                    let c = sys::hid_host_get_connection_for_hid_cid(cid);
                    sys::hid_descriptor_storage_init(c);
                    for &byte in MAP {
                        assert!(sys::hid_descriptor_storage_store(c, byte));
                    }
                }
            } else {
                cid = descriptor(peer(1), MAP);
                unsafe {
                    (*sys::hid_host_get_connection_for_hid_cid(cid)).state =
                        sys::HID_HOST_W4_CONTROL_CONNECTION_ESTABLISHED;
                }
                if case == "attempt_wrap" {
                    r.next_attempt = u32::MAX;
                }
                let mut tail: Vec<_> = peer(1).address.iter().rev().copied().collect();
                tail.extend([0x40, 0, 0]);
                hid(
                    &mut r,
                    core,
                    sys::HID_SUBEVENT_INCOMING_CONNECTION,
                    cid,
                    &tail,
                );
                let Some(AppEvent::Incoming { attempt, .. }) = r.classic.pop() else {
                    panic!("offer");
                };
                if case == "attempt_wrap" {
                    assert_eq!(attempt, 1);
                }
                r.classic
                    .incoming(attempt, Some(id(0)), Some(&layout(MAP)), core)
                    .unwrap();
            }
            opened(&mut r, core, cid, 0x40, 0);
            assert!(r.classic.links[0].as_ref().unwrap().sdp);
            assert!(matches!(r.classic.pop(), Some(AppEvent::Security { .. })));
            assert!(matches!(r.classic.pop(), Some(AppEvent::Connected { .. })));
            assert!(!r.classic.can_write(id(0)));
            if case == "incoming_sdp_failure" {
                opened(&mut r, core, cid, 0x40, 0x11);
                assert_eq!(
                    r.classic.links[0].as_ref().unwrap().error,
                    Some(Error::ConnectionFailed)
                );
                assert!(r.classic.links[0].as_ref().unwrap().closing.is_some());
            } else {
                hid(
                    &mut r,
                    core,
                    sys::HID_SUBEVENT_DESCRIPTOR_AVAILABLE,
                    cid,
                    &[0],
                );
                r.classic_tick(core);
                assert!(r.classic.links[0].as_ref().unwrap().cached.is_none());
                assert!(r.classic.can_write(id(0)));
                assert!(r.classic.pop().is_none());
            }
        }
        "capacity" => {
            for n in 0..CLASSIC_CONNECTIONS {
                allocate(&mut r, core, n as u8 + 1, false, None);
            }
            assert_eq!(
                r.classic
                    .allocate(Some(id(CLASSIC_CONNECTIONS)), peer(99), false, None, core),
                Err(Error::Capacity)
            );
            let i = allocate(&mut r, core, 99, true, None);
            bond(peer(99));
            r.classic.links[i].as_mut().unwrap().bonded = true;
            r.classic.adopt(id(i), core).unwrap();
            assert_eq!(r.classic.count(), CLASSIC_CONNECTIONS);
            r.classic.close(0, core);
            assert_eq!(
                r.classic.allocate(Some(id(7)), peer(42), false, None, core),
                Err(Error::Capacity)
            );
            r.classic_tick(core);
            r.classic.pop();
            allocate(&mut r, core, 42, false, None);
            r.classic.close(i, core);
            r.classic_tick(core);
            r.classic.pop();
            assert!(has_key(peer(99)));
        }
        "bonds" => {
            for n in 0..CLASSIC_CONNECTIONS + 1 {
                bond(peer(n as u8 + 1));
            }
            assert_eq!(bonds().unwrap().len(), CLASSIC_CONNECTIONS + 1);
            for n in 0..CLASSIC_CONNECTIONS + 1 {
                forget(peer(n as u8 + 1)).unwrap();
            }
            assert!(bonds().unwrap().is_empty());
            let i = allocate(&mut r, core, 1, true, None);
            bond(peer(1));
            r.classic.finish(i, core);
            assert!(!has_key(peer(1)));
        }
        "bounds" => {
            acl(peer(1), 0x40);
            let i = allocate(&mut r, core, 1, false, None);
            r.classic.links[i].as_mut().unwrap().handle = 0x40;
            NOW.store(1000, Relaxed);
            r.classic.close(i, core);
            assert_eq!(r.classic.links[i].as_ref().unwrap().closing, Some(23000));
            NOW.store(5000, Relaxed);
            r.classic.close(i, core);
            assert_eq!(r.classic.links[i].as_ref().unwrap().closing, Some(23000));
            r.classic_hci(
                &[
                    sys::HCI_EVENT_LINK_SUPERVISION_TIMEOUT_CHANGED as u8,
                    4,
                    0x40,
                    0,
                    0x40,
                    0x1f,
                ],
                core,
            );
            let l = r.classic.links[i].as_mut().unwrap();
            l.closing = None;
            r.classic.close(i, core);
            assert_eq!(r.classic.links[i].as_ref().unwrap().closing, Some(12000));
            NOW.store(12000, Relaxed);
            r.classic_tick(core);
            assert!(r.restarting && r.classic.links[i].as_ref().unwrap().abandoned);
            assert!(r.classic.events.is_empty());
            r.classic_retire(core);
            assert!(r.classic.links[i].as_ref().unwrap().ended);
        }
        "incoming" => {
            bond(peer(1));
            let cid = descriptor(peer(1), MAP);
            let mut tail: Vec<u8> = peer(1).address.iter().rev().copied().collect();
            tail.extend([0x40, 0, 0]);
            hid(
                &mut r,
                core,
                sys::HID_SUBEVENT_INCOMING_CONNECTION,
                cid,
                &tail,
            );
            let attempt = match r.classic.pop() {
                Some(AppEvent::Incoming { attempt, .. }) => attempt,
                _ => panic!("offer"),
            };
            assert_eq!(
                r.classic.links.iter().flatten().next().unwrap().supervision,
                0
            );
            r.classic.incoming(attempt, None, None, core).unwrap();
            assert!(r.classic.links.iter().all(Option::is_none));
            assert_eq!(
                r.classic.incoming(attempt, Some(id(0)), None, core),
                Err(Error::ConnectionFailed)
            );
        }
        _ => unreachable!(),
    }
}
