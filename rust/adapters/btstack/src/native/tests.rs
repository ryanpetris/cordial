use super::*;
#[allow(clashing_extern_declarations)]
#[path = "../../tests/native_common/mod.rs"]
pub(crate) mod fixture;
use fixture::{Fixture, NOW, PEER};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

fn sm_event(kind: u32, handle: u16, length: usize) -> Vec<u8> {
    let mut p = vec![0; length];
    p[0] = kind as u8;
    p[1] = (length - 2) as u8;
    p[2..4].copy_from_slice(&handle.to_le_bytes());
    p
}
fn enqueue_bytes(kind: Kind, p: &mut [u8]) {
    // The callback copies the packet before this temporary buffer is released.
    unsafe {
        enqueue(kind, p.as_mut_ptr(), p.len() as u16);
    }
}

fn notification(handle: u16, data: &[u8]) -> Vec<u8> {
    let mut p = vec![0; 12];
    p[0] = sys::GATT_EVENT_NOTIFICATION as u8;
    p[2..4].copy_from_slice(&handle.to_le_bytes());
    p[8..10].copy_from_slice(&3u16.to_le_bytes());
    p[10..12].copy_from_slice(&(data.len() as u16).to_le_bytes());
    p.extend_from_slice(data);
    p
}

#[test]
fn callback_regressions() {
    let Ok(case) = std::env::var("CORDIAL_NATIVE_CALLBACKS") else {
        // Each scenario owns BTstack in a separate process.
        for case in [
            "refusal",
            "binding",
            "overflow",
            "passkey",
            "short_key",
            "resolved_pair",
            "saved_pair",
            "saved_just_works",
            "admission_error",
            "power",
            "full",
            "rejected_full",
            "rejected_unexpected",
            "rejected_role",
            "rejected_offer",
            "unbound_input",
            "reused_incoming",
            "admitted_input",
            "missing_key",
            "hidden_cancel",
            "cancel_success",
            "failed_queued",
            "failed_rejected",
            "failed_transport",
            "attempt_wrap",
            "admission_security",
            "offer_resolution",
            "allocation",
            "early_queue_pressure",
            "live_queue_allocation",
            "advertising_batch",
            "control_overflow",
            "oversized_control",
            "steady_input",
            "shrink_pressure",
        ] {
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "native::gap::tests::callback_regressions",
                        "--nocapture"
                    ])
                    .env("CORDIAL_NATIVE_CALLBACKS", case)
                    .status()
                    .unwrap()
                    .success(),
                "{case}"
            );
        }
        return;
    };
    let mut f = Fixture::new(Some(true));
    let core = &f.state.core;
    match case.as_str() {
        "failed_queued" | "failed_rejected" | "failed_transport" => {
            if case == "failed_rejected" {
                f.bond(PEER);
            }
            f.host.reconnect(&[PEER.into()]).unwrap();
            f.until(0x200d);
            if case == "failed_rejected" {
                f.status(0x200d, 0);
                f.connection(PEER, 0x40);
                let Some(Event::Incoming { attempt, .. }) = f.host.next_event() else {
                    panic!("offer");
                };
                f.host.incoming(attempt, None).unwrap();
                assert_eq!(word(&f.until(0x0406), 3), 0x40);
                f.status(0x0406, 0x0c);
            }
            let at = NOW.load(Relaxed);
            f.fail_storage();
            if case == "failed_transport" {
                f.io.fail();
            }
            f.poll();
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Failed(Error::StorageFailed))
            ));
            if case == "failed_transport" {
                assert!(!core.inner.borrow().stopping);
            }
            f.advance(at + 34_100);
            let r = core.inner.borrow();
            assert!(r.failed && !r.stopping);
            assert!(matches!(r.auto, Initiation::Idle));
            drop(r);
            f.advance(at + 35_101);
            assert_eq!(unsafe { sys::hci_get_state() }, sys::HCI_STATE_OFF);
            assert!(core.inner.borrow().links.iter().all(Option::is_none));
        }
        "attempt_wrap" => {
            f.bond(PEER);
            f.host.reconnect(&[PEER.into()]).unwrap();
            f.until(0x200d);
            f.status(0x200d, 0);
            core.inner.borrow_mut().next_attempt = u32::MAX;
            f.connection(PEER, 0x40);
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Incoming { attempt: 1, .. })
            ));
        }
        "admission_security" | "offer_resolution" => {
            f.bond(PEER);
            f.host.reconnect(&[PEER.into()]).unwrap();
            f.until(0x200d);
            f.status(0x200d, 0);
            f.connection(PEER, 0x40);
            let attempt = match f.host.next_event() {
                Some(Event::Incoming { attempt, .. }) => attempt,
                _ => panic!("offer"),
            };
            let c = unsafe { sys::hci_connection_for_handle(0x40).as_mut().unwrap() };
            let mut r = core.inner.borrow_mut();
            if case == "admission_security" {
                c.sm_connection.sm_actual_encryption_key_size = 16;
                c.sm_connection.sm_connection_encrypted = 1;
                c.sm_connection.sm_irk_lookup_state = sys::IRK_LOOKUP_SUCCEEDED;
                c.sm_connection.sm_le_db_index = index(PEER).unwrap();
                drop(r);
                f.host.incoming(attempt, Some(1)).unwrap();
                f.exchange_mtu(0x40, 64);
                assert!(matches!(
                    f.host.next_event(),
                    Some(Event::Connected { token: 1, .. })
                ));
                let mut r = core.inner.borrow_mut();
                for (size, waiting, bonded, pairing, resolved, secured, failed) in [
                    (16, false, true, false, true, true, false),
                    (0, false, true, false, true, false, false),
                    (16, true, true, false, true, false, false),
                    (16, false, false, false, true, false, false),
                    (16, false, true, true, true, true, false),
                    (16, false, true, false, false, false, true),
                ] {
                    let l = r.links[0].as_mut().unwrap();
                    l.secured = false;
                    l.pairing = pairing;
                    l.adopted = true;
                    c.sm_connection.sm_actual_encryption_key_size = size;
                    c.sm_connection.sm_connection_encrypted = 1;
                    c.sm_connection.sm_le_db_index = if bonded { index(PEER).unwrap() } else { -1 };
                    c.sm_connection.sm_irk_lookup_state = if resolved {
                        sys::IRK_LOOKUP_SUCCEEDED
                    } else {
                        sys::IRK_LOOKUP_FAILED
                    };
                    core.waits[0].set(if waiting {
                        SecurityWait {
                            handle: 0x40,
                            until: 100,
                            reencrypt: false,
                        }
                    } else {
                        SecurityWait::EMPTY
                    });
                    r.security(0, core);
                    assert_eq!(r.links[0].as_ref().unwrap().secured, secured);
                    assert_eq!(
                        r.links[0].as_ref().unwrap().error,
                        failed.then_some(Error::AuthenticationFailed)
                    );
                }
            } else {
                let private = peer([0x45, 1, 2, 3, 4, 5], true);
                r.links[0].as_mut().unwrap().peer = private;
                r.links[0].as_mut().unwrap().offered = false;
                c.sm_connection.sm_irk_lookup_state = sys::IRK_LOOKUP_IDLE;
                r.offer(0, core);
                assert!(r.events.pop_front().is_none());
                c.sm_connection.sm_irk_lookup_state = sys::IRK_LOOKUP_SUCCEEDED;
                r.offer(0, core);
                assert!(
                    matches!(r.events.pop_front(), Some(Event::Incoming { peer, attempt: a }) if peer == PEER && a == attempt)
                );
                r.offer(0, core);
                assert!(r.events.pop_front().is_none());
                let l = r.links[0].as_mut().unwrap();
                l.offered = false;
                l.peer = private;
                for _ in 0..64 {
                    assert_eq!(
                        r.events.push(
                            Some(0),
                            Event::Incoming {
                                attempt: 90,
                                peer: PEER
                            }
                        ),
                        Ok(())
                    );
                }
                r.offer(0, core);
                assert!(r.links[0].as_ref().unwrap().closing.is_some());
                let l = r.links[0].as_mut().unwrap();
                l.closing = None;
                l.offered = false;
                l.peer = private;
                while r.events.pop_front().is_some() {}
                c.sm_connection.sm_irk_lookup_state = sys::IRK_LOOKUP_FAILED;
                r.offer(0, core);
                assert!(r.links[0].as_ref().unwrap().closing.is_some());
                assert!(r.events.pop_front().is_none());
            }
        }
        "advertising_batch" => {
            f.bond(PEER);
            f.connect(1, PEER, 0x40);
            while f.host.next_event().is_some() {}
            f.host.scan(1, true).unwrap();
            f.until(0x200c);
            f.receive(&[0x0e, 4, 1, 0x0c, 0x20, 0]);
            // 25 empty rows fit in the 255-byte HCI parameter limit.
            let mut batch = vec![0x3e, 252, 2, 25];
            for n in 0..25 {
                batch.extend([0, 0, n, 2, 3, 4, 5, 6, 0, 0xd0]);
            }
            for round in 0..3 {
                let mut packet = crate::transport::Packet::empty();
                packet.kind = 4;
                packet.len = batch.len() as u16;
                packet.data_mut().copy_from_slice(&batch);
                unsafe {
                    crate::runtime::receive(4, packet.incoming_ptr(), packet.len);
                }
                assert_eq!(core.controls.borrow().len(), CONTROL_PACKETS);
                assert_eq!(
                    core.packets
                        .borrow()
                        .iter()
                        .filter(|p| matches!(p.kind, Kind::Scan))
                        .count(),
                    ((round + 1) * 25).min(EVENTS)
                );
            }
            let capacity = core.packets.borrow().capacity();
            ALLOCATION_FAILS.store(true, Relaxed);
            enqueue_bytes(Kind::Hci, &mut [0x05, 4, 0, 0x40, 0, 0x13]);
            assert_eq!(core.controls.borrow().len(), CONTROL_PACKETS - 1);
            assert_eq!(core.packets.borrow().capacity(), capacity);
            assert!(!core.hardware_error.get());
            ALLOCATION_FAILS.store(false, Relaxed);
            core.drain();
            assert!(core.inner.borrow().links[0].as_ref().unwrap().ended);
            assert!(!core.inner.borrow().restarting);
            assert_eq!(core.controls.borrow().len(), CONTROL_PACKETS);
            assert_eq!(core.packets.borrow().capacity(), PACKET_BASELINE);
        }
        "oversized_control" => {
            let mut bytes = [0; 1033];
            bytes[0] = 0xff;
            enqueue_bytes(Kind::Hci, &mut bytes);
            assert!(core.hardware_error.get());
            core.drain();
            assert!(core.inner.borrow().restarting);
        }
        "control_overflow" => {
            for _ in 0..CONTROL_PACKETS + 1 {
                enqueue_bytes(Kind::Hci, &mut [0xff, 0]);
            }
            assert!(core.hardware_error.get());
            core.drain();
            assert!(core.inner.borrow().restarting);
            assert_eq!(core.controls.borrow().len(), CONTROL_PACKETS);
        }
        "shrink_pressure" => {
            let mut queue = VecDeque::<u8>::new();
            queue.try_reserve_exact(ROW_BATCH * 3).unwrap();
            ALLOCATION_FAILS.store(true, Relaxed);
            shrink_rows(&mut queue, ROW_BATCH);
            assert_eq!(queue.capacity(), ROW_BATCH * 3);
            ALLOCATION_FAILS.store(false, Relaxed);
            shrink_rows(&mut queue, ROW_BATCH);
            assert_eq!(queue.capacity(), ROW_BATCH);
        }
        "steady_input" => {
            f.bond(PEER);
            f.connect(1, PEER, 0x40);
            while f.host.next_event().is_some() {}
            let mut data = notification(0x40, &[7]);
            for _ in 0..1000 {
                enqueue_bytes(Kind::Gatt, &mut data);
                assert_eq!(core.packets.borrow().capacity(), PACKET_BASELINE);
                core.drain();
                assert_eq!(core.packets.borrow().capacity(), PACKET_BASELINE);
                assert_eq!(core.inner.borrow().events.capacity(), queue::BASELINE);
                assert!(matches!(
                    f.host.next_event(),
                    Some(Event::Notification { .. })
                ));
                assert_eq!(core.inner.borrow().events.capacity(), queue::BASELINE);
            }
            for row in 0..ROW_BATCH {
                enqueue_bytes(Kind::Gatt, &mut data);
                assert_eq!(
                    core.packets.borrow().capacity(),
                    PACKET_BASELINE,
                    "row {row}"
                );
            }
            enqueue_bytes(Kind::Gatt, &mut data);
            assert_eq!(
                core.packets.borrow().capacity(),
                PACKET_BASELINE + ROW_BATCH
            );
            core.drain();
            assert_eq!(core.packets.borrow().capacity(), PACKET_BASELINE);
        }
        "early_queue_pressure" | "live_queue_allocation" => {
            f.bond(PEER);
            f.connect(1, PEER, 0x40);
            while f.host.next_event().is_some() {}
            if case == "early_queue_pressure" {
                let mut r = core.inner.borrow_mut();
                for _ in 0..EVENTS {
                    r.events
                        .push(
                            Some(0),
                            Event::Notification {
                                token: 1,
                                handle: 3,
                                early: false,
                                data: Data::new(&[0]).unwrap(),
                            },
                        )
                        .unwrap();
                }
                r.links[0]
                    .as_mut()
                    .unwrap()
                    .early
                    .extend([3, 0, 1, 7, 3, 0, 1, 8]);
                r.flush_input(0, core);
                assert_eq!(r.links[0].as_ref().unwrap().early.len(), 8);
                assert!(r.links[0].as_ref().unwrap().closing.is_none());
                r.events.pop_front().unwrap();
                r.flush_input(0, core);
                assert_eq!(r.links[0].as_ref().unwrap().early.len(), 4);
                for _ in 1..EVENTS {
                    r.events.pop_front().unwrap();
                }
                assert!(
                    matches!(r.events.pop_front(), Some(Event::Notification { early: true, data, .. }) if data.bytes() == [7])
                );
            }
            let mut change = notification(0x40, &[1, 0, 0xff, 0xff]);
            enqueue_bytes(Kind::Gatt, &mut change);
            ALLOCATION_FAILS.store(true, Relaxed);
            core.drain();
            ALLOCATION_FAILS.store(false, Relaxed);
            let mut r = core.inner.borrow_mut();
            let link = r.links[0].as_ref().unwrap();
            assert_eq!(link.error, Some(Error::Capacity));
            if case == "early_queue_pressure" {
                assert_eq!(link.early.iter().copied().collect::<Vec<_>>(), [3, 0, 1, 8]);
            }
            assert!(matches!(
                r.events.pop_front(),
                Some(Event::CacheCandidate {
                    handle: Some(3),
                    ..
                })
            ));
        }
        "allocation" => {
            f.bond(PEER);
            f.connect(1, PEER, 0x40);
            let mut data = notification(0x40, &[7]);
            ALLOCATION_FAILS.store(true, Relaxed);
            enqueue_bytes(Kind::Gatt, &mut data);
            assert!(core.overflow[0].get());
            let mut event = [
                sys::HCI_EVENT_DISCONNECTION_COMPLETE as u8,
                4,
                0,
                0x40,
                0,
                0x13,
            ];
            enqueue_bytes(Kind::Hci, &mut event);
            ALLOCATION_FAILS.store(false, Relaxed);
            core.drain();
            assert!(core.inner.borrow().links[0].as_ref().unwrap().ended);
            assert_eq!(core.packets.borrow().capacity(), PACKET_BASELINE);
            assert_eq!(core.controls.borrow().len(), CONTROL_PACKETS);
        }
        "cancel_success" => {
            f.bond(PEER);
            f.host.reconnect(&[PEER.into()]).unwrap();
            f.until(0x200d);
            f.status(0x200d, 0);
            f.host.reconnect(&[]).unwrap();
            f.until(0x200e);
            f.receive(&[0x0e, 4, 1, 0x0e, 0x20, 0x0c]);
            f.connection(PEER, 0x40);
            let attempt = match f.host.next_event() {
                Some(Event::Incoming { attempt, .. }) => attempt,
                _ => panic!("offer"),
            };
            f.host.incoming(attempt, Some(1)).unwrap();
            f.encrypted(0x40);
            while f.host.next_event().is_some() {}
            f.advance(11_000);
            assert!(!core.inner.borrow().restarting);
            assert!(
                core.inner.borrow().links[0]
                    .as_ref()
                    .is_some_and(|l| !l.ended && l.closing.is_none())
            );
        }
        "missing_key" => {
            assert_eq!(
                f.host.connect(1, PEER.into(), false),
                Err(Error::AuthenticationFailed)
            );
            assert!(core.inner.borrow().links.iter().all(Option::is_none));
            assert!(f.host.next_event().is_none());
        }
        "rejected_full" | "rejected_unexpected" | "rejected_role" => {
            f.bond(PEER);
            if case != "rejected_role" {
                f.host.reconnect(&[PEER.into()]).unwrap();
                f.until(0x200d);
                f.status(0x200d, 0);
            }
            {
                let mut r = core.inner.borrow_mut();
                if case == "rejected_full" {
                    for i in 0..BLE_CONNECTIONS {
                        r.links[i] = Some(Link::new(Some(i as u32), PEER, false));
                    }
                } else {
                    r.auto = Initiation::Idle;
                    r.reconnect.clear();
                }
            }
            let mut event = [
                0x3e, 19, 1, 0, 0x40, 0, 0, 0, 1, 2, 3, 4, 5, 6, 6, 0, 0, 0, 0, 1, 0,
            ];
            if case == "rejected_role" {
                event[6] = 1;
            }
            f.receive(&event);
            assert!(core.inner.borrow().handle_slot(0x40).is_none());
            assert_eq!(word(&f.until(0x0406), 3), 0x40);
            f.status(0x0406, 0x0c);
            let at = NOW.load(Relaxed);
            assert!(!unsafe { sys::hci_connection_for_handle(0x40) }.is_null());
            {
                let mut r = core.inner.borrow_mut();
                assert!(!r.consumed);
                r.links.fill_with(|| None);
            }
            f.host.reconnect(&[]).unwrap();
            let mut other = PEER;
            other.address[0] ^= 1;
            f.host.connect(90, other.into(), true).unwrap();
            let create = f.until(0x200d);
            assert!(create[9..15].iter().rev().copied().eq(other.address));
            f.status(0x200d, 0);
            f.advance(at + 34_001);
            assert!(core.inner.borrow().links[0].as_ref().unwrap().acknowledged);
            assert!(!unsafe { sys::hci_connection_for_handle(0x40) }.is_null());
            assert!(!core.inner.borrow().restarting);
            f.receive(&[0x05, 4, 0, 0x40, 0, 0x16]);
            assert!(unsafe { sys::hci_connection_for_handle(0x40) }.is_null());
        }
        "rejected_offer" => {
            let mut other = PEER;
            other.address[0] ^= 1;
            f.bond(PEER);
            f.bond(other);
            f.connect(1, PEER, 0x40);
            f.host.reconnect(&[other.into()]).unwrap();
            f.until(0x200d);
            f.status(0x200d, 0);
            f.connection(other, 0x41);
            let Some(Event::Incoming { attempt, .. }) = f.host.next_event() else {
                panic!("offer");
            };
            f.host.incoming(attempt, None).unwrap();
            let deadline = NOW.load(Relaxed) + REJECT_RETRY_MS;
            assert_eq!(word(&f.until(0x0406), 3), 0x41);
            f.status(0x0406, 0x0c);
            for retry in [deadline, deadline + 35_000] {
                f.advance(retry);
                let r = core.inner.borrow();
                assert!(!r.restarting);
                assert!(r.slot(1).is_ok());
                let slot = r.handle_slot(0x41).unwrap();
                assert_eq!(
                    r.links[slot].as_ref().unwrap().closing,
                    Some(retry + REJECT_RETRY_MS)
                );
            }
            f.receive(&[0x05, 4, 0, 0x41, 0, 0x16]);
            assert!(core.inner.borrow().handle_slot(0x41).is_none());
            assert!(f.host.next_event().is_none());
            f.att(&[0x1b, 3, 0, 7]);
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Notification { token: 1, data, .. }) if data.bytes() == [7]
            ));
        }
        "unbound_input" => {
            f.bond(PEER);
            f.connect(1, PEER, 0x40);
            let mut other = PEER;
            other.address[0] ^= 1;
            f.host.connect(2, other.into(), true).unwrap();
            let binding = core.bindings[0].replace(Binding::EMPTY);
            let mut p = notification(0x40, &[7]);
            enqueue_bytes(Kind::Gatt, &mut p);
            core.bindings[0].set(binding);
            core.drain();
            let r = core.inner.borrow();
            assert!(r.links[1].as_ref().unwrap().early.is_empty());
            assert_eq!(r.handle_slot(INVALID), None);
        }
        "reused_incoming" | "admitted_input" => {
            f.bond(PEER);
            f.host.reconnect(&[PEER.into()]).unwrap();
            f.until(0x200d);
            f.status(0x200d, 0);
            f.connection(PEER, 0x40);
            let attempt = match f.host.next_event() {
                Some(Event::Incoming { attempt, .. }) => attempt,
                _ => panic!("offer"),
            };
            f.until(0x2019);
            f.status(0x2019, 0);
            f.receive(&[8, 4, 0, 0x40, 0, 1]);
            let mut p = notification(0x40, &[7]);
            enqueue_bytes(Kind::Gatt, &mut p);
            if case == "reused_incoming" {
                let mut r = core.inner.borrow_mut();
                r.finish(0, core);
                let mut link = Link::new(None, PEER, false);
                link.handle = 0x40;
                link.attempt = Some(attempt + 1);
                r.links[0] = Some(link);
                r.binding(0, core);
                drop(r);
                core.drain();
                assert!(
                    core.inner.borrow().links[0]
                        .as_ref()
                        .unwrap()
                        .early
                        .is_empty()
                );
            } else {
                // Both callbacks drain together after admission, before MTU completion.
                f.host.incoming(attempt, Some(1)).unwrap();
                let mut p = notification(0x40, &[8; 65]);
                enqueue_bytes(Kind::Gatt, &mut p);
                core.drain();
                let mut r = core.inner.borrow_mut();
                assert!(
                    matches!(r.events.pop_front(), Some(Event::Notification { token: 1, data, .. }) if data.bytes() == [7])
                );
                assert!(
                    matches!(r.events.pop_front(), Some(Event::Notification { token: 1, data, .. }) if data.bytes() == [8; 65])
                );
                assert!(r.events.pop_front().is_none());
                r.links[0].as_mut().unwrap().early.extend([3, 0, 1, 9]);
                r.fail(0, Error::AuthenticationFailed, core);
                drop(r);
                enqueue_bytes(Kind::Gatt, &mut p);
                core.drain();
                assert_eq!(
                    core.inner.borrow().links[0].as_ref().unwrap().error,
                    Some(Error::AuthenticationFailed)
                );
            }
        }
        "refusal" => {
            f.bond(PEER);
            f.connect(1, PEER, 0x40);
            let mut other = PEER;
            other.address[0] ^= 1;
            // An occupied native initiator refuses the host's request synchronously.
            assert_eq!(unsafe { sys::gap_connect(other.address.as_ptr(), 0) }, 0);
            other.address[0] ^= 2;
            f.host.connect(2, other.into(), true).unwrap();
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Disconnected {
                    token: 2,
                    error: Some(Error::ConnectionFailed)
                })
            ));
            f.advance(NOW.load(Relaxed) + 10_001);
            assert!(f.host.next_event().is_none());
            f.att(&[0x1b, 3, 0, 7]);
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Notification { token: 1, .. })
            ));
        }
        "binding" => {
            f.bond(PEER);
            f.connect(1, PEER, 0x40);
            f.host.disconnect(1).unwrap();
            f.disconnected(0x40);
            // Keep the terminal event queued while a higher slot reuses the handle.
            let mut other = PEER;
            other.address[0] ^= 1;
            f.bond(other);
            f.host.connect(2, other.into(), false).unwrap();
            f.until(0x200d);
            f.status(0x200d, 0);
            f.connection(other, 0x40);
            f.encrypted(0x40);
            f.att(&[0x1b, 3, 0, 9]);
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Disconnected { token: 1, .. })
            ));
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Connected { token: 2, .. })
            ));
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Security { token: 2, .. })
            ));
            assert!(
                matches!(f.host.next_event(), Some(Event::Notification { token: 2, data, .. }) if data.bytes() == [9])
            );
        }
        "overflow" => {
            f.bond(PEER);
            f.connect(1, PEER, 0x40);
            f.host.descriptors(1, 11, 1, 100).unwrap();
            f.take_att();
            // A deliberately excessive callback burst also carries its completion.
            for handle in 1u16..=65 {
                let mut p = vec![0; 26];
                p[0] = sys::GATT_EVENT_ALL_CHARACTERISTIC_DESCRIPTORS_QUERY_RESULT as u8;
                p[2] = 0x40;
                p[8..10].copy_from_slice(&handle.to_le_bytes());
                enqueue_bytes(Kind::Gatt, &mut p);
            }
            let mut done = [
                sys::GATT_EVENT_QUERY_COMPLETE as u8,
                7,
                0x40,
                0,
                0,
                0,
                0,
                0,
                0,
            ];
            enqueue_bytes(Kind::Gatt, &mut done);
            let before = core.packets.borrow().len();
            let mut complete = [0x0e, 12, 1, 0x1c, 0x20, 0, 0, 0, 0x80, 0, 0, 0, 0, 0];
            enqueue_bytes(Kind::Hci, &mut complete);
            let mut status = [0x0f, 4, 0, 1, 0x0d, 0x20];
            enqueue_bytes(Kind::Hci, &mut status);
            let mut security = sm_event(sys::SM_EVENT_REENCRYPTION_COMPLETE, 0x40, 12);
            enqueue_bytes(Kind::Sm, &mut security);
            let mut refresh = [0x30, 3, 0, 0x40, 0];
            enqueue_bytes(Kind::Hci, &mut refresh);
            let mut connection = [0; 36];
            connection[..4].copy_from_slice(&[
                sys::HCI_EVENT_META_GAP as u8,
                34,
                sys::GAP_SUBEVENT_LE_CONNECTION_COMPLETE as u8,
                2,
            ]);
            enqueue_bytes(Kind::Hci, &mut connection);
            assert_eq!(core.packets.borrow().len(), before + 5);
            core.inner.borrow_mut().states = Some(true);
            core.drain();
            f.complete(11, Err(Error::InputOverflow), false);
            assert!(matches!(f.host.next_event(), Some(Event::Ready)));
            f.disconnected(0x40);
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Disconnected {
                    token: 1,
                    error: Some(Error::InputOverflow)
                })
            ));
        }
        "passkey" => {
            f.host.connect(1, PEER.into(), true).unwrap();
            f.until(0x200d);
            f.status(0x200d, 0);
            f.connection(PEER, 0x40);
            f.take_smp();
            for kind in [
                sys::SM_EVENT_PASSKEY_DISPLAY_NUMBER,
                sys::SM_EVENT_NUMERIC_COMPARISON_REQUEST,
            ] {
                let mut p = sm_event(kind, 0x40, 16);
                p[12..16].copy_from_slice(&123456u32.to_le_bytes());
                core.inner.borrow_mut().sm(&p[..15], core);
                assert!(f.host.next_event().is_none());
                core.inner.borrow_mut().sm(&p, core);
                assert!(
                    matches!(f.host.next_event(), Some(Event::Prompt { value: Some(value), .. }) if value.as_ref() == "123456")
                );
            }
        }
        "short_key" => {
            f.bond(PEER);
            f.connect(1, PEER, 0x40);
            // Bypass SM's own key-size rejection to exercise the host's check.
            unsafe {
                (*sys::hci_connection_for_handle(0x40))
                    .sm_connection
                    .sm_actual_encryption_key_size = 6;
            }
            core.inner.borrow_mut().sm(
                &sm_event(sys::SM_EVENT_REENCRYPTION_COMPLETE, 0x40, 12),
                core,
            );
            f.disconnected(0x40);
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Disconnected {
                    error: Some(Error::AuthenticationFailed),
                    ..
                })
            ));
            assert_eq!(f.host.bonds().unwrap(), [PEER]);
        }
        "resolved_pair" => {
            use aes::cipher::{BlockCipherEncrypt, KeyInit};
            use cordial_core::bonds::Keys;
            use embassy_futures::block_on;
            f.bond(PEER);
            let mut bond = block_on(f.host.export_bond(PEER)).unwrap();
            let Keys::Ble { peer, .. } = &mut bond.keys else {
                unreachable!()
            };
            peer.flags |= 2;
            peer.irk = [0x25; 16];
            block_on(f.host.import_bond(&bond)).unwrap();
            let mut block = aes::Block::default();
            block[13..].copy_from_slice(&[0x41, 2, 3]);
            aes::Aes128::new_from_slice(&[0x25; 16])
                .unwrap()
                .encrypt_block(&mut block);
            let mut private = PEER;
            private.random = true;
            private.address[..3].copy_from_slice(&[0x41, 2, 3]);
            private.address[3..].copy_from_slice(&block[13..]);
            f.host.connect(1, private.into(), true).unwrap();
            f.until(0x200d);
            f.status(0x200d, 0);
            f.connection(private, 0x40);
            assert_eq!(f.take_smp()[0], 1);
            assert!(f.host.bonds().unwrap().is_empty());
        }
        "saved_pair" | "saved_just_works" => {
            f.bond(PEER);
            f.connect(1, PEER, 0x40);
            let kind = if case == "saved_pair" {
                sys::SM_EVENT_PAIRING_STARTED
            } else {
                sys::SM_EVENT_JUST_WORKS_REQUEST
            };
            core.inner.borrow_mut().sm(&sm_event(kind, 0x40, 12), core);
            f.disconnected(0x40);
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Disconnected {
                    token: 1,
                    error: Some(Error::AuthenticationFailed)
                })
            ));
            assert_eq!(f.host.bonds().unwrap(), [PEER]);
        }
        "admission_error" => {
            f.bond(PEER);
            f.host.reconnect(&[PEER.into()]).unwrap();
            f.until(0x200d);
            f.status(0x200d, 0);
            f.connection(PEER, 0x40);
            let attempt = match f.host.next_event() {
                Some(Event::Incoming { attempt, .. }) => attempt,
                _ => panic!("offer"),
            };
            let mut p = sm_event(sys::SM_EVENT_REENCRYPTION_COMPLETE, 0x40, 12);
            p[11] = sys::ERROR_CODE_PIN_OR_KEY_MISSING as u8;
            core.inner.borrow_mut().sm(&p, core);
            f.host.incoming(attempt, Some(1)).unwrap();
            f.host.reconnect(&[]).unwrap();
            f.disconnected(0x40);
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Disconnected {
                    token: 1,
                    error: Some(Error::AuthenticationFailed)
                })
            ));
            assert_eq!(f.host.bonds().unwrap(), [PEER]);
        }
        "power" => {
            unsafe {
                sys::hci_power_control(sys::HCI_POWER_OFF);
            }
            f.settle();
            f.advance(NOW.load(Relaxed) + 51);
            f.settle();
            core.inner.borrow_mut().ready = false;
            static REFUSE: AtomicBool = AtomicBool::new(true);
            static CALLS: AtomicUsize = AtomicUsize::new(0);
            unsafe extern "C" fn on() -> core::ffi::c_int {
                CALLS.fetch_add(1, Relaxed);
                i32::from(REFUSE.load(Relaxed))
            }
            unsafe extern "C" fn init(_: *const core::ffi::c_void) {}
            let control = Box::leak(Box::new(sys::btstack_control_t {
                init: Some(init),
                on: Some(on),
                ..unsafe { core::mem::zeroed() }
            }));
            unsafe {
                sys::hci_set_control(control);
            }
            let start = NOW.load(Relaxed);
            assert_eq!(f.host.start(), Err(Error::RadioUnavailable));
            assert_eq!(CALLS.load(Relaxed), 1);
            let mut at = start;
            for (count, delay) in [
                (2, 250),
                (3, 500),
                (4, 1000),
                (5, 2000),
                (6, 4000),
                (7, 4000),
            ] {
                at += delay;
                f.advance(at - 1);
                assert_eq!(CALLS.load(Relaxed), count - 1);
                f.advance(at);
                assert_eq!(CALLS.load(Relaxed), count);
            }
            REFUSE.store(false, Relaxed);
            f.advance(at + 4000);
            f.settle();
            assert!(matches!(f.host.next_event(), Some(Event::Ready)));
        }
        "full" => {
            f.bond(PEER);
            f.host.reconnect(&[PEER.into()]).unwrap();
            f.until(0x200d);
            f.status(0x200d, 0);
            {
                let mut r = core.inner.borrow_mut();
                for i in 0..BLE_CONNECTIONS - 1 {
                    let mut p = PEER;
                    p.address[0] = 30 + i as u8;
                    r.links[i] = Some(Link::new(Some(i as u32), p, false));
                }
            }
            let mut other = PEER;
            other.address[0] = 20;
            f.host.connect(90, other.into(), true).unwrap();
            f.connection(PEER, 0x40);
            f.disconnected(0x40);
            assert!(!core.inner.borrow().consumed);
            f.status(0x200d, 0);
            f.host.disconnect(90).unwrap();
            f.cancel();
            {
                let mut r = core.inner.borrow_mut();
                for i in 0..BLE_CONNECTIONS - 1 {
                    r.links[i] = None;
                }
            }
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Disconnected { token: 90, .. })
            ));
            f.until(0x200d);
            // A list replacement and a restart each release consumed initiation.
            core.inner.borrow_mut().consumed = true;
            f.host.reconnect(&[]).unwrap();
            assert!(!core.inner.borrow().consumed);
            core.inner.borrow_mut().consumed = true;
            core.inner.borrow_mut().restart(core, true);
            assert!(!core.inner.borrow().consumed);
        }
        "hidden_cancel" => {
            f.host.reconnect(&[PEER.into()]).unwrap();
            f.until(0x200d);
            f.status(0x200d, 0);
            // This raw completion has no corresponding GAP completion.
            core.inner.borrow_mut().hci(&[0x3e, 2, 1, 2], core);
            assert!(matches!(core.inner.borrow().auto, Initiation::Queued));
            f.host.reconnect(&[]).unwrap();
            f.poll();
            assert!(matches!(core.inner.borrow().auto, Initiation::Queued));
            f.status(0x200d, 0);
            f.until(0x200e);
            f.receive(&[0x0e, 4, 1, 0x0e, 0x20, 0x0c]);
            // A failed cancel can race a successful Create completion. Its bound still retires a stuck initiator.
            assert!(f.host.next_event().is_none());
            f.advance(10_000);
            assert!(matches!(f.host.next_event(), Some(Event::Restarting(_))));
        }
        _ => unreachable!(),
    }
}
