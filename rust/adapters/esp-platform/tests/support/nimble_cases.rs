use super::*;
use crate::mock::{self, Connection, Target};
use cordial_core::bluetooth::ConnectionPeer;
use std::sync::{Mutex, MutexGuard};

static TEST: Mutex<()> = Mutex::new(());
pub(crate) fn setup() -> MutexGuard<'static, ()> {
    let guard = TEST.lock().unwrap_or_else(|e| e.into_inner());
    mock::with(|s| *s = mock::State::default());
    FENCES.lock(|f| f.borrow_mut().fill((0, ChangeFence::new())));
    SECURITY_RUNNING.set(false);
    bonds::with_mut(|b| b.clear());
    COMMANDS.lock().unwrap().clear();
    COMMAND_EVENT.store(ptr::dangling_mut(), Ordering::Release);
    HOST.with_borrow_mut(|h| *h = Some(Box::new(Host::new().unwrap())));
    with_host(|h| h.synced = true);
    native::tests::reset_delivery();
    guard
}
fn pass() {
    mock::with(|s| s.scheduled = false);
    unsafe { process_commands(ptr::null_mut()) };
}
fn expire_radio_wake() {
    let key = with_host(|h| &*h.radio_wake.0 as *const _ as usize);
    mock::fire_timer(key);
    mock::with(|s| assert!(s.scheduled));
    pass();
}
fn list(fast: &[bool]) {
    let targets = fast
        .iter()
        .enumerate()
        .map(|(i, fast)| ConnectionPeer {
            peer: Peer {
                address: [i as u8 + 1, 0, 0, 0, 0, 0],
                random: false,
                transport: Transport::Ble,
            },
            fast: *fast,
        })
        .collect();
    with_host(|h| h.command(&cmd(0, 0, Operation::Reconnect(targets))));
}
fn cmd(token: u32, request: u32, operation: Operation) -> Command {
    Command {
        token,
        request,
        revision: 0,
        operation,
    }
}
fn connect(token: u32, pairing: bool, fast: bool) -> Command {
    let target = ConnectionPeer {
        peer: peer(sys::ble_addr_t::default()),
        fast,
    };
    cmd(token, 0, Operation::Connect { target, pairing })
}
fn finish_create(status: i32) {
    let target = mock::with(|s| {
        s.cancelling = false;
        s.master.take().unwrap()
    });
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_CONNECT as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.connect.status = status;
    unsafe { target.callback.unwrap()(&mut event, target.arg) };
}
fn hci_complete(handle: u16, interval: u16) {
    mock::with(|s| {
        let target = s.master.take().unwrap();
        s.cancelling = false;
        s.connections.push(Connection {
            desc: sys::ble_gap_conn_desc {
                conn_handle: handle,
                conn_itvl: interval,
                peer_id_addr: address(Peer {
                    address: [2, 0, 0, 0, 0, 0],
                    random: false,
                    transport: Transport::Ble,
                }),
                ..Default::default()
            },
            target,
        });
    });
}
fn connected_event(handle: u16) {
    let target = mock::with(|s| {
        s.connections
            .iter()
            .find(|c| c.desc.conn_handle == handle)
            .unwrap()
            .target
    });
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_CONNECT as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.connect.conn_handle = handle;
    unsafe { target.callback.unwrap()(&mut event, target.arg) };
}
fn drop_handle(handle: u16, reason: i32) {
    let connection = mock::with(|s| {
        let i = s
            .connections
            .iter()
            .position(|c| c.desc.conn_handle == handle)
            .unwrap();
        s.connections.remove(i)
    });
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_DISCONNECT as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.disconnect.conn = connection.desc;
    event.__bindgen_anon_1.disconnect.reason = reason;
    unsafe { connection.target.callback.unwrap()(&mut event, connection.target.arg) };
}
fn resident(slot: usize, handle: u16, interval: u16, fast: bool) {
    with_host(|h| {
        h.links[slot] = Link {
            token: slot as u32 + 20,
            mtu: 23,
            connection: handle,
            interval,
            fast,
            ..Default::default()
        }
    });
    mock::with(|s| {
        s.connections.push(Connection {
            desc: sys::ble_gap_conn_desc {
                conn_handle: handle,
                conn_itvl: interval,
                ..Default::default()
            },
            target: Target {
                callback: Some(gap),
                arg: ptr::null_mut(),
            },
        })
    });
}
fn notify(conn: u16, handle: u16, bytes: &mut [u8]) {
    #[repr(C)]
    struct Packet {
        mbuf: sys::os_mbuf,
        header: sys::os_mbuf_pkthdr,
    }
    let mut packet = Packet {
        mbuf: sys::os_mbuf {
            om_data: bytes.as_mut_ptr(),
            om_len: bytes.len() as u16,
            ..Default::default()
        },
        header: sys::os_mbuf_pkthdr {
            omp_len: bytes.len() as u16,
            ..Default::default()
        },
    };
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_NOTIFY_RX as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.notify_rx.conn_handle = conn;
    event.__bindgen_anon_1.notify_rx.attr_handle = handle;
    event.__bindgen_anon_1.notify_rx.om = &mut packet.mbuf;
    unsafe { gap(&mut event, ptr::null_mut()) };
}
fn expire_retry() {
    let deadline = with_host(|h| h.retry_deadline);
    mock::with(|s| s.now = deadline);
    unsafe { retry_expired(ptr::null_mut()) };
    pass();
}
fn backoff(delay: u32) {
    with_host(|h| {
        assert!(h.retry_pending);
        assert_eq!(h.retry_delay, delay);
        assert!(!h.auto_active);
    });
}
#[test]
fn pairing_and_closing_links_hold_capacity() {
    let _guard = setup();
    for i in 0..CONNECTIONS {
        with_host(|h| h.command(&connect(i as u32 + 1, i == 0, false)));
    }
    pass();
    with_host(|h| {
        h.command(&connect(99, false, false));
        assert!(h.by_token(99).is_none());
        assert!(h.links[0].started);
        h.fail(0, Error::Connection);
        assert!(h.links[0].closing);
        h.command(&connect(100, false, false));
        assert!(h.by_token(100).is_none());
    });
    finish_create(sys::BLE_HS_EAPP as i32);
    with_host(|h| {
        h.command(&connect(101, true, false));
        assert!(h.by_token(101).is_some());
    });
    mock::with(|s| {
        assert!(s.events.iter().any(|e| matches!(
            e,
            Message::Profile(Event::Disconnected {
                token: 99,
                error: Some(ErrorCode::Capacity)
            })
        )))
    });
}
#[test]
fn accept_list_serializes_scan_manual_connect_and_incoming_admission() {
    let _guard = setup();
    list(&[false, false]);
    pass();
    with_host(|h| assert!(h.auto_active));
    mock::with(|s| assert_eq!(s.whitelist.len(), 2));
    with_host(|h| h.scan_id = 8);
    pass();
    with_host(|h| assert!(h.auto_cancel));
    mock::with(|s| assert!(!s.scanning));
    finish_create(sys::BLE_HS_EAPP as i32);
    pass();
    mock::with(|s| assert!(s.scanning));
    with_host(|h| {
        h.command(&connect(7, false, false));
    });
    pass();
    mock::with(|s| assert!(!s.scanning && s.master.is_some()));
    finish_create(9);
    pass();
    mock::with(|s| assert!(s.scanning));
    with_host(|h| h.scan_id = 0);
    pass();
    hci_complete(42, 12);
    connected_event(42);
    with_host(|h| assert!(h.incoming.attempt != 0 && h.auto_consumed));
    pass();
    let count = mock::with(|s| s.connects);
    unsafe {
        incoming_expired(ptr::null_mut());
    }
    mock::with(|s| assert!(s.terminates.is_empty()));
    mock::with(|s| s.terminate_status = sys::BLE_HS_EBUSY as i32);
    let key = with_host(|h| &*h.incoming_timeout.0 as *const _ as usize);
    mock::fire_timer(key);
    unsafe {
        incoming_expired(ptr::null_mut());
    }
    pass();
    mock::with(|s| {
        assert_eq!(s.connects, count);
        assert_eq!(s.terminates, [42]);
        s.terminate_status = 0;
    });
    expire_radio_wake();
    mock::with(|s| assert_eq!(s.terminates, [42, 42]));
    drop_handle(42, 0);
    pass();
    with_host(|h| assert!(h.auto_active));
}
#[test]
fn retry_preserves_residents_and_releases_on_confirmed_budget_change() {
    let _guard = setup();
    resident(0, 10, 20, false);
    resident(1, 11, 6, false);
    resident(2, 12, 6, false);
    list(&[false, false]);
    mock::with(|s| s.connect_status = 0x20d);
    pass();
    backoff(250);
    mock::with(|s| assert_eq!(s.intervals.last(), Some(&24)));
    with_host(|h| assert_eq!(h.links.iter().filter(|l| l.token != 0).count(), 3));
    let deadline = with_host(|h| h.retry_deadline);
    mock::with(|s| {
        s.now = deadline - 1;
        s.connect_status = 0;
    });
    unsafe { retry_expired(ptr::null_mut()) };
    with_host(|h| assert!(h.retry_pending));
    expire_retry();
    finish_create(0x20d);
    backoff(500);
    with_host(|h| h.interval_updated(11, 0));
    with_host(|h| assert!(h.retry_pending));
    mock::with(|s| {
        s.connections
            .iter_mut()
            .find(|c| c.desc.conn_handle == 11)
            .unwrap()
            .desc
            .conn_itvl = 12
    });
    with_host(|h| h.interval_updated(11, 1));
    with_host(|h| assert!(h.retry_pending));
    with_host(|h| h.interval_updated(11, 0));
    with_host(|h| assert!(!h.retry_pending && h.retry_interval == 0));
    pass();
    finish_create(0x20d);
    backoff(1000);
    drop_handle(10, 0);
    pass();
    finish_create(0x20d);
    backoff(2000);
    for _ in 0..2 {
        expire_retry();
        finish_create(0x20d);
        backoff(4000);
    }
    list(&[]);
    unsafe { retry_expired(ptr::null_mut()) };
    pass();
    with_host(|h| {
        assert!(
            !h.retry_pending
                && h.retry_delay == 0
                && h.links[1].token != 0
                && h.links[2].token != 0
        )
    });
}
#[test]
fn mixed_reconnect_and_direct_create_fallback() {
    let _guard = setup();
    list(&[true, false]);
    pass();
    mock::with(|s| assert_eq!(s.intervals.last(), Some(&6)));
    finish_create(0x20d);
    expire_retry();
    mock::with(|s| assert_eq!(s.intervals.last(), Some(&12)));
    finish_create(0x20d);
    expire_retry();
    mock::with(|s| assert_eq!(s.intervals.last(), Some(&24)));
    hci_complete(42, 24);
    connected_event(42);
    with_host(|h| assert!(!h.incoming.fast && h.retry_delay == 0 && h.retry_interval == 0));
    list(&[]);
    drop_handle(42, 0);
    with_host(|h| h.command(&connect(7, false, true)));
    mock::with(|s| s.connect_status = 0x20d);
    pass();
    with_host(|h| assert!(!h.links[0].started && h.links[0].create_interval == 12));
    mock::with(|s| s.connect_status = 0);
    pass();
    finish_create(0x20d);
    pass();
    mock::with(|s| assert_eq!(s.intervals.last(), Some(&24)));
    finish_create(0x20d);
    pass();
    with_host(|h| assert!(h.by_token(7).is_none()));
}
#[test]
fn sole_link_lengthening_blocks_creates_until_update_or_deadline() {
    let _guard = setup();
    resident(0, 10, 6, false);
    with_host(|h| h.links[0].create_interval = 6);
    let desc = connection(10).unwrap();
    mock::with(|s| s.update_status = 2);
    with_host(|h| h.settle(0, &desc));
    list(&[true]);
    pass();
    with_host(|h| assert!(h.links[0].settling == Settling::WaitPeer && !h.auto_active));
    let deadline = with_host(|h| h.lengthening_deadline);
    mock::with(|s| s.update_status = 0);
    with_host(|h| h.interval_updated(10, 0));
    pass();
    with_host(|h| {
        assert!(
            h.links[0].settling == Settling::Submitted
                && h.lengthening_deadline == deadline
                && !h.auto_active
        )
    });
    mock::with(|s| s.now = deadline - 1);
    unsafe { lengthening_expired(ptr::null_mut()) };
    pass();
    with_host(|h| assert!(!h.auto_active));
    mock::with(|s| s.now = deadline);
    unsafe { lengthening_expired(ptr::null_mut()) };
    pass();
    with_host(|h| assert!(h.auto_active && h.links[0].settling == Settling::Idle));
}
#[test]
fn privacy_commands_wait_for_auto_completion_without_reordering() {
    let _guard = setup();
    let addr = cordial_esp_platform::bonds::Address {
        kind: 0,
        bytes: [0; 6],
    };
    bonds::with_mut(|b| b.mark_dirty(addr).unwrap());
    list(&[false]);
    pass();
    assert_eq!(
        submit(cmd(
            0,
            1,
            Operation::Forget(peer(sys::ble_addr_t::default()))
        )),
        Ok(())
    );
    assert_eq!(submit(connect(7, false, false)), Ok(()));
    pass();
    with_host(|h| assert!(h.auto_cancel));
    assert_eq!(COMMANDS.lock().unwrap().len(), 2);
    hci_complete(42, 12);
    pass();
    with_host(|h| assert!(h.create_waiting && h.auto_active));
    assert_eq!(COMMANDS.lock().unwrap().len(), 2);
    drop_handle(42, 0);
    pass();
    assert!(COMMANDS.lock().unwrap().is_empty());
    with_host(|h| {
        assert!(!h.auto_active && !h.auto_cancel && !h.create_waiting && h.by_token(7).is_some())
    });
}
#[test]
fn missing_create_completions_and_stale_callbacks_do_not_wedge_reconnect() {
    let _guard = setup();
    list(&[true]);
    pass();
    let stale = mock::with(|s| s.master.unwrap());
    mock::with(|s| s.master = None);
    pass();
    backoff(250);
    expire_retry();
    with_host(|h| assert!(h.auto_active));
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_CONNECT as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.connect.conn_handle = 99;
    unsafe { stale.callback.unwrap()(&mut event, stale.arg) };
    with_host(|h| assert!(h.auto_active));
    mock::with(|s| assert!(s.terminates.contains(&99)));
    hci_complete(42, 6);
    pass();
    with_host(|h| assert!(h.create_waiting));
    let deadline = with_host(|h| h.create_deadline);
    mock::with(|s| s.now = deadline);
    pass();
    mock::with(|s| assert!(s.terminates.contains(&42)));
    drop_handle(42, 0);
    pass();
    with_host(|h| assert!(!h.auto_active));
    expire_retry();
    with_host(|h| assert!(h.auto_active));
}
#[test]
fn scan_addresses_and_resolution_recover_after_errors() {
    let _guard = setup();
    with_host(|h| h.scan_id = 1);
    mock::with(|s| s.scan_status = 6);
    pass();
    with_host(|h| assert!(!h.scan_unresolved && h.radio_delay == 250));
    mock::with(|s| assert!(s.resolving));
    mock::with(|s| s.scan_status = 0);
    pass();
    with_host(|h| assert!(h.scan_unresolved && h.running_scan == 1));
    with_host(|h| h.scan_id = 0);
    mock::with(|s| s.resolve_status = 15);
    pass();
    with_host(|h| assert!(h.scan_unresolved && h.radio_delay == 250));
    mock::with(|s| s.resolve_status = 0);
    pass();
    with_host(|h| assert!(!h.scan_unresolved && h.running_scan == 0));
}
#[test]
fn adopted_reserve_rejects_repeat_pairing_and_authentication_failure() {
    let _guard = setup();
    resident(0, 42, 12, false);
    with_host(|h| {
        h.links[0].pairing = true;
        h.links[0].adopted = true;
    });
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_REPEAT_PAIRING as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.repeat_pairing.conn_handle = 42;
    assert_eq!(
        unsafe { gap(&mut event, ptr::null_mut()) },
        sys::BLE_GAP_REPEAT_PAIRING_IGNORE as i32
    );
    with_host(|h| {
        assert!(h.links[0].closing && !h.links[0].secure && h.links[0].error == Error::Auth)
    });
    mock::with(|s| assert_eq!(s.terminates, [42]));
}
fn encryption_failure(handle: u16) {
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_ENC_CHANGE as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.enc_change.conn_handle = handle;
    event.__bindgen_anon_1.enc_change.status = 0x205;
    unsafe { gap(&mut event, ptr::null_mut()) };
}
#[test]
fn refused_encryption_teardown_retries_without_peer_or_host_activity() {
    let _guard = setup();
    resident(0, 42, 12, false);
    resident(1, 10, 12, false);
    mock::with(|s| s.terminate_status = sys::BLE_HS_EBUSY as i32);
    encryption_failure(42);
    with_host(|h| assert!(!h.links[0].secure && h.links[0].closing));
    mock::with(|s| assert!(s.scheduled));
    pass();
    // A queued wake before the retry deadline cannot resubmit the close.
    unsafe { wake(ptr::null_mut()) };
    pass();
    mock::with(|s| {
        assert_eq!(s.terminates, [42]);
        s.terminate_status = 0;
    });
    expire_radio_wake();
    pass();
    with_host(|h| assert!(h.links[0].closing && !h.radio_wake.active()));
    mock::with(|s| {
        assert_eq!(s.terminates, [42, 42]);
        assert!(s.events.is_empty() && s.resets.is_empty());
    });
    drop_handle(42, 0x205);
    with_host(|h| assert!(h.by_handle(42).is_none() && !h.links[1].closing));
    mock::with(|s| {
        assert_eq!(s.connections[0].desc.conn_handle, 10);
        assert!(s.events.iter().any(|e| matches!(
            e,
            Message::Profile(Event::Disconnected {
                error: Some(ErrorCode::AuthenticationFailed),
                ..
            })
        )))
    });
}
#[test]
fn a_late_connect_does_not_offer_a_link_already_terminating() {
    let _guard = setup();
    list(&[true]);
    pass();
    hci_complete(42, 6);
    pass();
    let deadline = with_host(|h| h.create_deadline);
    mock::with(|s| s.now = deadline);
    pass();
    connected_event(42);
    with_host(|h| assert_eq!(h.incoming.handle, NONE));
    mock::with(|s| assert_eq!(s.terminates, [42]));
}
#[test]
fn failed_completion_of_a_live_disconnect_requests_one_reset() {
    for cordial_requested in [true, false] {
        let _guard = setup();
        resident(0, 42, 12, false);
        if cordial_requested {
            encryption_failure(42);
        }
        let mut event = sys::ble_gap_event {
            type_: sys::BLE_GAP_EVENT_TERM_FAILURE as u8,
            ..Default::default()
        };
        event.__bindgen_anon_1.term_failure.status = 0x20c;
        event.__bindgen_anon_1.term_failure.conn_handle = 10;
        unsafe { gap(&mut event, ptr::null_mut()) };
        mock::with(|s| assert!(s.resets.is_empty()));
        event.__bindgen_anon_1.term_failure.conn_handle = 42;
        unsafe { gap(&mut event, ptr::null_mut()) };
        unsafe { gap(&mut event, ptr::null_mut()) };
        mock::with(|s| {
            assert_eq!(s.terminates.len(), usize::from(cordial_requested));
            assert_eq!(s.resets, [sys::BLE_HS_ECONTROLLER as i32]);
        });
    }
}
#[test]
fn a_disconnect_before_the_retry_preserves_a_new_owner_of_the_handle() {
    let _guard = setup();
    resident(0, 42, 12, false);
    mock::with(|s| s.terminate_status = sys::BLE_HS_EBUSY as i32);
    encryption_failure(42);
    pass();
    drop_handle(42, 0);
    resident(1, 42, 12, false);
    mock::with(|s| s.now = 250);
    unsafe { wake(ptr::null_mut()) };
    pass();
    with_host(|h| assert!(!h.links[1].closing));
    mock::with(|s| {
        assert_eq!(s.terminates, [42]);
        assert!(s.resets.is_empty());
    });
}
#[test]
fn persistent_teardown_refusal_requests_one_nimble_reset() {
    let _guard = setup();
    resident(0, 42, 12, false);
    resident(1, 10, 12, false);
    mock::with(|s| s.terminate_status = sys::BLE_HS_EBUSY as i32);
    encryption_failure(42);
    pass();
    for deadline in [250, 750, 1750] {
        mock::with(|s| assert!(s.resets.is_empty()));
        expire_radio_wake();
        mock::with(|s| assert_eq!(s.now, deadline));
    }
    pass();
    mock::with(|s| {
        assert_eq!(s.terminates, [42, 42, 42, 42]);
        assert_eq!(s.resets, [sys::BLE_HS_ECONTROLLER as i32]);
        assert_eq!(s.connections.len(), 2);
        assert!(s.events.is_empty());
    });
    with_host(|h| assert!(!h.synced && h.links[0].closing && !h.links[1].closing));
    drop_handle(42, sys::BLE_HS_ECONTROLLER as i32);
    drop_handle(10, sys::BLE_HS_ECONTROLLER as i32);
    unsafe { reset(sys::BLE_HS_ECONTROLLER as i32) };
    mock::with(|s| assert!(s.timers.values().all(|t| !t.0)));
    unsafe { synced() };
    with_host(|h| assert!(h.synced && h.closes.iter().all(Option::is_none)));
}

#[test]
fn overflowing_native_events_restarts_once_and_accepts_saved_reconnects() {
    use cordial_ble_hid::native::{Event as NativeEvent, Host as _};
    use cordial_core::model::errors::ErrorCode;
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    let _guard = setup();
    let mut native = native::tests::owner();
    unsafe { synced() };
    assert!(matches!(native.next_event(), Some(NativeEvent::Ready)));
    let identity = Peer {
        address: [2, 0, 0, 0, 0, 0],
        random: false,
        transport: Transport::Ble,
    };
    let core_peer = cordial_core::devices::Peer {
        address: identity.address,
        random: false,
        transport: cordial_core::model::identifiers::Transport::Ble,
    };
    let target = core_peer.into();
    native.connect(20, target, false).unwrap();
    pass();
    hci_complete(42, 12);
    connected_event(42);
    mock::with(|s| s.connections[0].desc.sec_state._bitfield_1.set(0, 3, 7));
    with_host(|h| {
        h.links[0].secure = true;
        h.links[0].mtu_done = true;
    });
    native.watch_change(20, Some(3));
    native.connect(21, target, false).unwrap();
    native.scan(99, true).unwrap();
    {
        let mut cx = Context::from_waker(Waker::noop());
        let mut export = pin!(native.export_bond(core_peer));
        assert!(export.as_mut().poll(&mut cx).is_pending());
        notify(42, 3, &mut [1, 0, 0xff, 0xff]);
        for _ in 0..39 {
            notify(42, 9, &mut [4, 2]);
        }
        notify(42, 3, &mut [1, 0, 0xff, 0xff]);
        pass();
        assert_eq!(
            export.poll(&mut cx),
            Poll::Ready(Err(ErrorCode::RadioUnavailable))
        );
    }
    assert_eq!(native.scan(100, true), Err(ErrorCode::Busy));
    assert!(matches!(
        native.next_event(),
        Some(NativeEvent::Restarting(ErrorCode::Capacity))
    ));
    assert!(native.next_event().is_none());
    pass();
    pass();
    mock::with(|s| {
        assert_eq!(s.resets, [sys::BLE_HS_ECONTROLLER as i32]);
        assert_eq!(s.connects, 1);
        assert_eq!(s.scan_starts, 0);
        assert!(COMMANDS.lock().unwrap().is_empty());
    });

    notify(42, 3, &mut [1, 0, 0xff, 0xff]);
    assert!(native.next_event().is_none());
    drop_handle(42, sys::BLE_HS_ECONTROLLER as i32);
    unsafe { reset(sys::BLE_HS_ECONTROLLER as i32) };
    assert!(native.next_event().is_none());
    bonds::with_mut(|b| b.import(&record()).unwrap());
    unsafe { synced() };
    for old in [20, 21] {
        assert!(matches!(
            native.next_event(),
            Some(NativeEvent::Disconnected { token, error: Some(ErrorCode::Capacity) }) if token == old
        ));
    }
    assert_eq!(revision(20), 0);
    // An unadopted pairing cleans up its bond while its disconnect is delivered.
    let [orphan] = native.bonds().unwrap()[..] else {
        panic!("missing pairing bond");
    };
    assert_eq!(native.scan(1, true), Err(ErrorCode::Busy));
    {
        let mut cx = Context::from_waker(Waker::noop());
        let mut forget = pin!(native.forget(orphan));
        assert!(forget.as_mut().poll(&mut cx).is_pending());
        pass();
        assert_eq!(forget.poll(&mut cx), Poll::Ready(Ok(())));
    }
    assert!(native.bonds().unwrap().is_empty());
    assert!(matches!(native.next_event(), Some(NativeEvent::Ready)));
    assert!(native.next_event().is_none());
    assert!(native.bonds().is_ok());

    native.reconnect(&[target]).unwrap();
    pass();
    mock::with(|s| {
        assert_eq!(s.whitelist.len(), 1);
        assert_eq!(s.whitelist[0].val, address(identity).val);
    });
    hci_complete(42, 12);
    connected_event(42);
    let Some(NativeEvent::Incoming { attempt, .. }) = native.next_event() else {
        panic!("saved reconnect offer after sync");
    };
    native.incoming(attempt, Some(22)).unwrap();
    pass();
    with_host(|h| {
        assert_eq!(h.links[0].token, 22);
        h.links[0].secure = true;
    });
    notify(42, 9, &mut [7, 3]);
    assert!(matches!(
        native.next_event(),
        Some(NativeEvent::Notification { token: 22, data, .. }) if data.bytes() == [7, 3]
    ));
}

#[test]
fn overflowing_native_events_wait_for_the_latest_sdk_sync() {
    use cordial_ble_hid::native::{Event as NativeEvent, Host as _};
    use cordial_core::model::errors::ErrorCode;

    let _guard = setup();
    let mut native = native::tests::owner();
    resident(0, 42, 12, false);
    with_host(|h| h.links[0].secure = true);
    for _ in 0..41 {
        notify(42, 9, &mut [4, 2]);
    }
    assert!(matches!(
        native.next_event(),
        Some(NativeEvent::Restarting(ErrorCode::Capacity))
    ));
    pass();
    mock::with(|s| s.now += 10_000);
    assert!(native.next_event().is_none());
    pass();
    drop_handle(42, sys::BLE_HS_ECONTROLLER as i32);
    unsafe { reset(sys::BLE_HS_ECONTROLLER as i32) };
    unsafe { synced() };
    // The controller resets again before the application consumes Ready.
    unsafe { reset(sys::BLE_HS_ECONTROLLER as i32) };
    pass();
    assert!(native.next_event().is_none());
    assert_eq!(native.scan(1, true), Err(ErrorCode::Busy));
    mock::with(|s| s.now += 10_000);
    unsafe { synced() };
    assert!(matches!(native.next_event(), Some(NativeEvent::Ready)));
    assert!(native.next_event().is_none());
    mock::with(|s| assert_eq!(s.resets, [sys::BLE_HS_ECONTROLLER as i32]));
}

#[test]
fn teardown_retry_stops_for_gone_and_already_closing_handles() {
    let _guard = setup();
    for status in [sys::BLE_HS_ENOTCONN, sys::BLE_HS_EALREADY] {
        resident(0, 42, 12, false);
        mock::with(|s| s.terminate_status = sys::BLE_HS_EBUSY as i32);
        encryption_failure(42);
        pass();
        mock::with(|s| {
            s.terminate_status = status as i32;
            if status == sys::BLE_HS_ENOTCONN {
                s.connections.clear();
            }
        });
        expire_radio_wake();
        with_host(|h| {
            assert_eq!(
                h.by_handle(42),
                (status == sys::BLE_HS_EALREADY).then_some(0)
            );
            assert!(!h.radio_wake.active());
        });
        if status == sys::BLE_HS_EALREADY {
            drop_handle(42, 0);
        }
    }
    // The handle can be reused by another link after GAP confirms disconnect.
    resident(1, 42, 12, false);
    unsafe { wake(ptr::null_mut()) };
    pass();
    mock::with(|s| {
        assert_eq!(s.terminates, [42, 42, 42, 42]);
        assert!(s.resets.is_empty());
    });
    with_host(|h| assert!(!h.links[1].closing));
}
#[test]
fn fastest_entitlement_and_fallback_follow_live_load_and_list() {
    let _guard = setup();
    resident(0, 10, 12, false);
    list(&[true, false]);
    pass();
    mock::with(|s| assert_eq!(s.intervals.last(), Some(&6)));
    finish_create(0x20d);
    backoff(250);
    let deadline = with_host(|h| h.retry_deadline);
    list(&[true, true]);
    with_host(|h| assert!(h.retry_interval == 0 && h.retry_deadline == deadline));
    expire_retry();
    mock::with(|s| assert_eq!(s.intervals.last(), Some(&6)));
    finish_create(0x20d);
    mock::with(|s| s.connections[0].desc.conn_itvl = 24);
    with_host(|h| h.interval_updated(10, 0));
    pass();
    mock::with(|s| assert_eq!(s.intervals.last(), Some(&6)));
    finish_create(9);
    mock::with(|s| s.connections[0].desc.conn_itvl = 12);
    resident(1, 11, 6, true);
    pass();
    mock::with(|s| assert_eq!(s.intervals.last(), Some(&24)));
}
#[test]
fn cancelled_direct_owner_keeps_capacity_until_gap_retires_it() {
    let _guard = setup();
    with_host(|h| h.command(&connect(7, false, false)));
    pass();
    mock::with(|s| s.cancel_status = 15);
    with_host(|h| h.fail(0, Error::Auth));
    with_host(|h| assert!(h.links[0].started && h.links[0].closing));
    mock::with(|s| {
        assert!(
            !s.events
                .iter()
                .any(|e| matches!(e, Message::Profile(Event::Disconnected { .. })))
        )
    });
    hci_complete(13, 12);
    mock::with(|s| s.terminate_status = 15);
    connected_event(13);
    pass();
    with_host(|h| {
        assert!(h.links[0].closing && h.links[0].connection == 13 && h.radio_wake.active())
    });
    mock::with(|s| s.terminate_status = 0);
    expire_radio_wake();
    drop_handle(13, 0);
    with_host(|h| assert!(h.by_token(7).is_none()));
    mock::with(|s| {
        assert!(s.events.iter().any(|e| matches!(
            e,
            Message::Profile(Event::Disconnected {
                token: 7,
                error: Some(ErrorCode::AuthenticationFailed)
            })
        )))
    });
}
#[test]
fn direct_owner_precedes_lower_slot_and_retries_early_disconnect() {
    let _guard = setup();
    with_host(|h| {
        h.links[1] = Link {
            token: 15,
            connection: NONE,
            create_interval: 24,
            ..Default::default()
        }
    });
    pass();
    with_host(|h| {
        h.links[0] = Link {
            token: 10,
            connection: NONE,
            ..Default::default()
        }
    });
    hci_complete(13, 24);
    pass();
    with_host(|h| assert!(h.links[1].started && !h.links[0].started && h.create_waiting));
    drop_handle(13, 0x23e);
    with_host(|h| assert!(h.links[1].token == 15 && !h.links[1].started));
    // With no outstanding owner, the next pending slot can take the initiator.
    pass();
    with_host(|h| assert!(h.links[0].started));
    finish_create(9);
    pass();
    with_host(|h| assert!(h.links[1].started));
    mock::with(|s| assert_eq!(s.intervals.last(), Some(&24)));
    finish_create(29);
    pass();
    with_host(|h| assert!(h.links[1].started));
}
#[test]
fn nonresource_auto_failures_keep_interval_and_never_disable_reconnect() {
    let _guard = setup();
    list(&[true, false]);
    with_host(|h| h.retry_interval = 12);
    pass();
    hci_complete(13, 12);
    pass();
    drop_handle(13, 0x23e);
    pass();
    backoff(250);
    with_host(|h| assert!(h.retry_interval == 12 && h.synced && h.reconnect_count == 2));
    expire_retry();
    finish_create(15);
    backoff(500);
    expire_retry();
    for status in [9, 29] {
        finish_create(status);
        pass();
        with_host(|h| assert!(h.auto_active && h.retry_interval == 12 && !h.retry_pending));
    }
}
#[test]
fn unknown_initiators_and_unowned_acls_are_reconciled() {
    let _guard = setup();
    mock::with(|s| {
        s.master = Some(Target {
            callback: Some(gap),
            arg: 90usize as *mut c_void,
        });
        s.cancel_status = 15;
    });
    with_host(|h| h.scan_id = 8);
    pass();
    with_host(|h| assert_eq!(h.radio_delay, 250));
    mock::with(|s| s.cancel_status = 0);
    pass();
    finish_create(9);
    pass();
    mock::with(|s| assert!(s.scanning));
    with_host(|h| h.scan_id = 0);
    mock::with(|s| {
        s.connections.push(Connection {
            desc: sys::ble_gap_conn_desc {
                conn_handle: 14,
                ..Default::default()
            },
            target: Target {
                callback: Some(gap),
                arg: ptr::null_mut(),
            },
        })
    });
    pass();
    mock::with(|s| assert!(s.terminates.contains(&14)));
    drop_handle(14, 0);
    with_host(|h| h.command(&connect(7, false, false)));
    pass();
    let count = mock::with(|s| {
        s.master = None;
        s.connects
    });
    pass();
    mock::with(|s| assert_eq!(s.connects, count + 1));
    with_host(|h| h.fail(0, Error::Auth));
    mock::with(|s| s.master = None);
    pass();
    with_host(|h| assert!(h.by_token(7).is_none()));
}
#[test]
fn wrapped_attempt_ids_do_not_let_resident_disconnect_cancel_new_create() {
    let _guard = setup();
    list(&[false]);
    with_host(|h| {
        h.auto_attempt = u32::MAX;
        h.next_attempt = u32::MAX;
    });
    pass();
    with_host(|h| assert_eq!(h.auto_attempt, 1));
    hci_complete(42, 12);
    connected_event(42);
    with_host(|h| {
        assert_eq!(h.incoming.attempt, 1);
        h.links[0] = Link {
            token: 20,
            connection: 42,
            ..Default::default()
        };
        h.incoming.attempt = 0;
        h.incoming.handle = NONE;
        h.auto_consumed = false;
        h.incoming_timeout.stop();
        h.auto_attempt = u32::MAX;
    });
    pass();
    drop_handle(42, 0);
    with_host(|h| assert!(h.auto_active && !h.retry_pending));
    pass();
    mock::with(|s| assert!(s.master.is_some()));
}
#[test]
fn scan_change_and_reconnect_backoff_have_independent_deadlines() {
    let _guard = setup();
    list(&[false]);
    mock::with(|s| s.connect_status = 6);
    pass();
    let deadline = with_host(|h| h.retry_deadline);
    mock::with(|s| {
        s.connect_status = 0;
        s.now += 17;
    });
    with_host(|h| h.scan_id = 21);
    pass();
    with_host(|h| h.scan_id = 34);
    mock::with(|s| s.stop_status = 15);
    pass();
    with_host(|h| {
        assert!(h.running_scan == 21 && h.retry_deadline == deadline && h.radio_delay == 250)
    });
    list(&[]);
    with_host(|h| assert!(!h.retry_pending && h.radio_delay == 250));
    mock::with(|s| s.stop_status = 0);
    pass();
    with_host(|h| assert!(h.running_scan == 34 && h.radio_delay == 0));
}
#[test]
fn refused_operations_retry_and_reset_stops_all_timers() {
    let _guard = setup();
    with_host(|h| h.scan_id = 1);
    mock::with(|s| s.scan_status = 15);
    for delay in [250, 500, 1000, 2000, 4000, 4000] {
        pass();
        with_host(|h| assert_eq!(h.radio_delay, delay));
    }
    mock::with(|s| s.scan_status = 0);
    pass();
    with_host(|h| {
        assert_eq!(h.radio_delay, 0);
        h.scan_id = 0;
    });
    pass();
    list(&[true]);
    mock::with(|s| s.whitelist_status = 6);
    pass();
    backoff(250);
    mock::with(|s| s.whitelist_status = 0);
    expire_retry();
    with_host(|h| assert!(h.auto_active && h.auto_interval == 12));
    with_host(|h| h.scan_id = 2);
    mock::with(|s| s.cancel_status = 15);
    pass();
    with_host(|h| assert!(h.auto_active && !h.auto_cancel && h.radio_delay == 250));
    mock::with(|s| s.master = None);
    unsafe { reset(0x600) };
    with_host(|h| {
        assert!(
            !h.synced
                && !h.retry_pending
                && !h.create_waiting
                && h.radio_delay == 0
                && h.reconnect_count == 0
        )
    });
    mock::with(|s| assert!(s.timers.values().all(|t| !t.0)));
    unsafe { synced() };
    with_host(|h| assert!(h.synced));
}
#[test]
fn peer_timing_requests_preserve_current_interval_and_reject_overbudget() {
    let _guard = setup();
    resident(0, 10, 6, true);
    resident(1, 11, 12, false);
    for kind in [
        sys::BLE_GAP_EVENT_CONN_UPDATE_REQ,
        sys::BLE_GAP_EVENT_L2CAP_UPDATE_REQ,
    ] {
        for (minimum, maximum, expected) in [(6, 24, 12), (6, 6, 0), (24, 24, 24), (7, 11, 0)] {
            let mut requested = sys::ble_gap_upd_params {
                itvl_min: minimum,
                itvl_max: maximum,
                ..Default::default()
            };
            let mut reply = requested;
            let mut e = sys::ble_gap_event {
                type_: kind as u8,
                ..Default::default()
            };
            e.__bindgen_anon_1.conn_update_req = sys::ble_gap_event__bindgen_ty_1__bindgen_ty_7 {
                conn_handle: 11,
                peer_params: &mut requested,
                self_params: if kind == sys::BLE_GAP_EVENT_CONN_UPDATE_REQ {
                    &mut reply
                } else {
                    ptr::null_mut()
                },
            };
            let status = unsafe { gap(&mut e, ptr::null_mut()) };
            assert_eq!(status, if expected == 0 { 0x3b } else { 0 });
            if expected != 0 {
                assert_eq!(
                    if kind == sys::BLE_GAP_EVENT_CONN_UPDATE_REQ {
                        reply.itvl_min
                    } else {
                        requested.itvl_min
                    },
                    expected
                );
            }
        }
    }
}
#[test]
fn gatt_callbacks_bound_reads_and_ignore_completed_requests() {
    let _guard = setup();
    resident(0, 7, 12, false);
    #[repr(C)]
    struct Packet {
        mbuf: sys::os_mbuf,
        header: sys::os_mbuf_pkthdr,
    }
    let mut bytes = [42u8; 512];
    let mut packet = Packet {
        mbuf: sys::os_mbuf {
            om_data: bytes.as_mut_ptr(),
            om_len: 512,
            ..Default::default()
        },
        header: sys::os_mbuf_pkthdr {
            omp_len: 512,
            ..Default::default()
        },
    };
    let mut attr = sys::ble_gatt_attr {
        handle: 2,
        offset: 0,
        om: &mut packet.mbuf,
    };
    let mut error = sys::ble_gatt_error::default();
    with_host(|h| h.links[0].read.start(9));
    for offset in [0, 512, 1024, 1536] {
        attr.offset = offset;
        assert_eq!(
            unsafe { read_callback(7, &error, &mut attr, 9usize as *mut c_void) },
            0
        );
    }
    error.status = 0x10b;
    assert_eq!(
        unsafe { read_callback(7, &error, ptr::null_mut(), 9usize as *mut c_void) },
        0
    );
    mock::with(|s| {
        assert_eq!(
            s.events
                .iter()
                .filter(|e| matches!(e, Message::Profile(Event::Data { .. })))
                .count(),
            4
        );
        assert!(matches!(
            s.events.last(),
            Some(Message::Profile(Event::Complete { result: Ok(()), .. }))
        ));
    });
    let count = mock::with(|s| s.events.len());
    error.status = 0;
    unsafe { read_callback(7, &error, &mut attr, 9usize as *mut c_void) };
    mock::with(|s| assert_eq!(s.events.len(), count));
    with_host(|h| h.links[0].read.start(10));
    unsafe {
        uuid_callback(7, &error, &mut attr, 10usize as *mut c_void);
        uuid_callback(7, &error, &mut attr, 10usize as *mut c_void);
    }
    mock::with(|s| assert_eq!(s.events.len(), count + 1));
    error.status = 0x106;
    unsafe { uuid_callback(7, &error, ptr::null_mut(), 10usize as *mut c_void) };
    mock::with(|s| {
        assert!(matches!(
            s.events.last(),
            Some(Message::Profile(Event::Complete {
                result: Err(ErrorCode::UnsupportedHid),
                att_error: true,
                ..
            }))
        ));
    });
    with_host(|h| h.links[0].read.start(11));
    error.status = 0;
    packet.header.omp_len = 513;
    attr.om = &mut packet.mbuf;
    assert_eq!(
        unsafe { read_callback(7, &error, &mut attr, 11usize as *mut c_void) },
        4
    );
    with_host(|h| assert_eq!(h.links[0].read.request, 0));
}

#[test]
fn numeric_comparison_displays_six_digits() {
    let _guard = setup();
    resident(0, 10, radio::SLOW, false);
    with_host(|h| h.links[0].pairing = true);
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_PASSKEY_ACTION as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.passkey.conn_handle = 10;
    event.__bindgen_anon_1.passkey.params.action = sys::BLE_SM_IOACT_NUMCMP as u8;
    for (number, expected) in [(8, "000008"), (999_999, "999999")] {
        event.__bindgen_anon_1.passkey.params.numcmp = number;
        unsafe { gap(&mut event, ptr::null_mut()) };
        mock::with(|s| {
            assert!(matches!(
                s.events.pop(), Some(Message::Profile(Event::Prompt {
                    token: 20, method: PromptMethod::ConfirmPasskey, value: Some(value)
                })) if value.as_ref() == expected
            ))
        });
    }
}

#[test]
fn synchronous_security_events_release_the_host_borrow_and_bound_sdk_nesting() {
    let _guard = setup();
    resident(0, 10, radio::SLOW, false);
    with_host(|h| h.links[0].pairing = true);
    mock::with(|s| {
        s.on_security = Some(|handle| {
            let mut event = sys::ble_gap_event {
                type_: sys::BLE_GAP_EVENT_PASSKEY_ACTION as u8,
                ..Default::default()
            };
            event.__bindgen_anon_1.passkey.conn_handle = handle;
            event.__bindgen_anon_1.passkey.params.action = sys::BLE_SM_IOACT_DISP as u8;
            unsafe {
                gap(&mut event, ptr::null_mut());
            }
        });
        s.on_reply = Some(|handle| {
            let mut event = sys::ble_gap_event {
                type_: sys::BLE_GAP_EVENT_ENC_CHANGE as u8,
                ..Default::default()
            };
            event.__bindgen_anon_1.enc_change.conn_handle = handle;
            event.__bindgen_anon_1.enc_change.status = 0x405;
            unsafe {
                gap(&mut event, ptr::null_mut());
            }
        });
    });
    with_host(|h| h.connected(0));
    with_host(|h| {
        assert!(h.links[0].closing);
        assert_eq!(h.links[0].error, Error::Auth);
        assert!(h.security.iter().all(Option::is_none));
    });
    mock::with(|s| {
        assert_eq!(s.replies, 1);
        assert_eq!(s.terminates, vec![10]);
        assert!(!s.in_security);
    });
    assert!(!SECURITY_RUNNING.get());
}

fn record() -> [u8; 145] {
    let mut bytes = [0; 145];
    bytes[8] = 2;
    bytes[9] = 1;
    bytes[10..16].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
    bytes[16] = 1;
    bytes[81] = 47;
    bytes[82] = 16;
    bytes[83..85].copy_from_slice(&0x1234u16.to_le_bytes());
    bytes[85..93].copy_from_slice(&0x0102030405060708u64.to_be_bytes());
    for (i, byte) in bytes[93..141].iter_mut().enumerate() {
        *byte = i as u8 + 1;
    }
    bytes[141..145].copy_from_slice(&0x10203040u32.to_le_bytes());
    bytes
}
fn import_command(record: &Record) -> Command {
    cmd(0, 91, Operation::Import(Box::new(*record)))
}
fn result_code(request: u32) -> Result<(), ErrorCode> {
    mock::with(|s| {
        s.events
            .iter()
            .rev()
            .find_map(|event| match event {
                Message::Profile(Event::Complete {
                    request: id,
                    result,
                    ..
                })
                | Message::Forgotten(id, result)
                    if *id == request =>
                {
                    Some(*result)
                }
                Message::BondResult(id, result) if *id == request => {
                    Some(result.as_ref().map(|_| ()).map_err(|e| *e))
                }
                _ => None,
            })
            .unwrap()
    })
}
#[test]
fn bond_callbacks_convert_portable_keys_and_preserve_peer_only_inventory() {
    let _guard = setup();
    let bytes = record();
    assert_eq!(submit(import_command(&bytes)), Ok(()));
    pass();
    assert_eq!(result_code(91), Ok(()));
    let addr = cordial_esp_platform::bonds::record_address(&bytes);
    let key = sys::ble_store_key {
        sec: sys::ble_store_key_sec {
            peer_addr: bonds::native(addr),
            idx: 0,
        },
    };
    let mut value = sys::ble_store_value::default();
    assert_eq!(
        unsafe {
            bonds::cordial_bonds_read(sys::BLE_STORE_OBJ_TYPE_OUR_SEC as i32, &key, &mut value)
        },
        sys::BLE_HS_ENOENT as i32
    );
    assert_eq!(
        unsafe {
            bonds::cordial_bonds_read(sys::BLE_STORE_OBJ_TYPE_PEER_SEC as i32, &key, &mut value)
        },
        0
    );
    let sec = unsafe { value.sec };
    assert_eq!(sec.peer_addr.val, [6, 5, 4, 3, 2, 1]);
    assert_eq!(sec.peer_addr.type_, 1);
    assert_eq!(
        (
            sec.ltk_present(),
            sec.irk_present(),
            sec.csrk_present(),
            sec.authenticated(),
            sec.sc()
        ),
        (1, 1, 1, 1, 1)
    );
    assert_eq!(
        (sec.key_size, sec.ediv, sec.rand_num, sec.sign_counter),
        (16, 0x1234, 0x0102030405060708, 0x10203040)
    );
    assert_eq!(sec.ltk, std::array::from_fn(|i| 16 - i as u8));
    assert_eq!(sec.irk, std::array::from_fn(|i| 32 - i as u8));
    assert_eq!(sec.csrk, std::array::from_fn(|i| 48 - i as u8));
    bonds::with_mut(|b| b.clear());
    assert_eq!(
        unsafe { bonds::cordial_bonds_write(sys::BLE_STORE_OBJ_TYPE_PEER_SEC as i32, &value) },
        0
    );
    let export = cmd(0, 92, Operation::Export(peer(bonds::native(addr))));
    assert_eq!(submit(export.clone()), Ok(()));
    pass();
    mock::with(|s| {
        assert_eq!(
            s.events
                .iter()
                .rev()
                .find_map(|e| if let Message::BondResult(92, Ok(bytes)) = e {
                    Some(bytes.as_slice())
                } else {
                    None
                }),
            Some(&bytes[..])
        );
        assert_eq!(s.privacy_installs.len(), 1);
        let v = s.privacy_installs[0];
        assert_eq!(
            (v.peer_addr.type_, v.peer_addr.val, v.irk),
            (1, [6, 5, 4, 3, 2, 1], sec.irk)
        );
    });
    // Each flag is independent in both directions.
    for flags in [1u8, 2, 4, 9, 33, 47] {
        let mut v = sec;
        v.set_ltk_present(flags & 1);
        v.set_irk_present((flags >> 1) & 1);
        v.set_csrk_present((flags >> 2) & 1);
        v.set_authenticated(u32::from((flags >> 3) & 1));
        v.set_sc((flags >> 5) & 1);
        assert_eq!(
            unsafe {
                bonds::cordial_bonds_write(
                    sys::BLE_STORE_OBJ_TYPE_PEER_SEC as i32,
                    &sys::ble_store_value { sec: v },
                )
            },
            0
        );
        assert_eq!(
            unsafe {
                bonds::cordial_bonds_read(sys::BLE_STORE_OBJ_TYPE_PEER_SEC as i32, &key, &mut value)
            },
            0
        );
        let out = unsafe { value.sec };
        assert_eq!(
            out.ltk_present()
                | out.irk_present() << 1
                | out.csrk_present() << 2
                | (out.authenticated() as u8) << 3
                | out.sc() << 5,
            flags
        );
    }
    for (flag, expected) in [
        (1, (1, 0, 0, 0, 0)),
        (2, (0, 1, 0, 0, 0)),
        (4, (0, 0, 1, 0, 0)),
        (9, (1, 0, 0, 1, 0)),
        (33, (1, 0, 0, 0, 1)),
    ] {
        let mut single = bytes;
        single[81] = flag;
        bonds::with_mut(|b| b.import(&single).unwrap());
        assert_eq!(
            unsafe {
                bonds::cordial_bonds_read(sys::BLE_STORE_OBJ_TYPE_PEER_SEC as i32, &key, &mut value)
            },
            0
        );
        let out = unsafe { value.sec };
        assert_eq!(
            (
                out.ltk_present(),
                out.irk_present(),
                out.csrk_present(),
                out.authenticated(),
                out.sc()
            ),
            expected
        );
    }
    // Authentication flags without a key do not create an SDK security record.
    for flag in [8, 32] {
        let mut single = bytes;
        single[81] = flag;
        bonds::with_mut(|b| b.import(&single).unwrap());
        assert_eq!(
            unsafe {
                bonds::cordial_bonds_read(sys::BLE_STORE_OBJ_TYPE_PEER_SEC as i32, &key, &mut value)
            },
            sys::BLE_HS_ENOENT as i32
        );
    }
    bonds::with_mut(|b| b.import(&bytes).unwrap());
    let mut local = sec;
    local.ediv = 0x5678;
    local.rand_num = 0x8070605040302010;
    assert_eq!(
        unsafe {
            bonds::cordial_bonds_write(
                sys::BLE_STORE_OBJ_TYPE_OUR_SEC as i32,
                &sys::ble_store_value { sec: local },
            )
        },
        0
    );
    assert_eq!(
        unsafe {
            bonds::cordial_bonds_read(sys::BLE_STORE_OBJ_TYPE_OUR_SEC as i32, &key, &mut value)
        },
        0
    );
    assert_eq!(unsafe { value.sec.ediv }, 0x5678);
    submit(export).unwrap();
    pass();
    mock::with(|s| {
        let data = s
            .events
            .iter()
            .rev()
            .find_map(|e| match e {
                Message::BondResult(92, Ok(data)) => Some(data),
                _ => None,
            })
            .unwrap();
        assert_eq!(&data[19..21], &0x5678u16.to_le_bytes());
        assert_eq!(&data[21..29], &0x8070605040302010u64.to_be_bytes());
        assert_eq!(&data[81..145], &bytes[81..145]);
    });
    assert_eq!(
        unsafe { bonds::cordial_bonds_delete(sys::BLE_STORE_OBJ_TYPE_OUR_SEC as i32, &key) },
        0
    );
    bonds::with(|b| assert_eq!(b.peers().count(), 1));
    assert_eq!(
        unsafe { bonds::cordial_bonds_delete(sys::BLE_STORE_OBJ_TYPE_PEER_SEC as i32, &key) },
        0
    );
    assert_eq!(
        unsafe {
            bonds::cordial_bonds_read(sys::BLE_STORE_OBJ_TYPE_PEER_SEC as i32, &key, &mut value)
        },
        sys::BLE_HS_ENOENT as i32
    );
    bonds::with(|b| assert_eq!(b.peers().count(), 0));
}
#[test]
fn privacy_wiring_maps_failures_and_allows_synchronous_discovery_preemption() {
    let _guard = setup();
    let bytes = record();
    let addr = cordial_esp_platform::bonds::record_address(&bytes);
    mock::with(|s| s.preempt_install = true);
    submit(import_command(&bytes)).unwrap();
    pass();
    assert_eq!(result_code(91), Ok(()));
    let forget = cmd(0, 93, Operation::Forget(peer(bonds::native(addr))));
    for (status, code) in [
        (0x20c, Error::Busy),
        (0x208, Error::Timeout),
        (0x207, Error::Capacity),
        (0x212, Error::Radio),
    ] {
        mock::with(|s| s.remove_status = status);
        submit(forget.clone()).unwrap();
        pass();
        assert_eq!(result_code(93), result(code));
        bonds::with(|b| assert_eq!(b.peers().count(), 1));
    }
    mock::with(|s| {
        assert!(
            s.privacy_removes
                .iter()
                .all(|p| *p == (1, [6, 5, 4, 3, 2, 1]))
        );
        s.remove_status = 0;
    });
    submit(forget.clone()).unwrap();
    pass();
    assert_eq!(result_code(93), Ok(()));
    for (status, code) in [
        (0x207, Error::Capacity),
        (0x20c, Error::Busy),
        (0x208, Error::Timeout),
        (28, Error::Storage),
        (0x212, Error::Radio),
    ] {
        mock::with(|s| s.install_status = status);
        submit(import_command(&bytes)).unwrap();
        pass();
        assert_eq!(result_code(91), result(code));
        bonds::with(|b| assert_eq!(b.peers().count(), 0));
    }
}
#[test]
fn privacy_gate_preserves_forget_connect_import_order_and_reports_cancel_failure() {
    let _guard = setup();
    let bytes = record();
    let addr = cordial_esp_platform::bonds::record_address(&bytes);
    bonds::with_mut(|b| b.import(&bytes).unwrap());
    list(&[false]);
    pass();
    let forget = cmd(0, 92, Operation::Forget(peer(bonds::native(addr))));
    submit(forget.clone()).unwrap();
    submit(connect(7, false, false)).unwrap();
    mock::with(|s| {
        s.on_install = Some(|| {
            HOST.with_borrow(|h| assert!(h.as_ref().unwrap().by_token(7).is_some()));
            assert_eq!(result_code(92), Ok(()));
        })
    });
    submit(import_command(&bytes)).unwrap();
    pass();
    assert_eq!(COMMANDS.lock().unwrap().len(), 3);
    finish_create(sys::BLE_HS_EPREEMPTED as i32);
    pass();
    mock::with(|s| {
        assert!(COMMANDS.lock().unwrap().is_empty());
        let results: Vec<_> = s
            .events
            .iter()
            .filter_map(|e| match e {
                Message::Forgotten(id, _) | Message::BondResult(id, _) => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(results, [92, 91]);
    });
    with_host(|h| assert!(h.links[h.by_token(7).unwrap()].started));
    assert_eq!(result_code(92), Ok(()));
    assert_eq!(result_code(91), Ok(()));
    mock::with(|s| s.on_install = None);
    // A direct initiation cannot be cancelled by a privacy command.
    submit(forget.clone()).unwrap();
    pass();
    assert_eq!(result_code(92), result(Error::Busy));
    let mut changed = bytes;
    changed[109] ^= 1;
    submit(import_command(&changed)).unwrap();
    pass();
    assert_eq!(result_code(91), result(Error::Busy));
    finish_create(sys::BLE_HS_EPREEMPTED as i32);
    with_host(|h| {
        h.links = std::array::from_fn(|_| Link::default());
    });
    pass();
    mock::with(|s| s.cancel_status = 0x212);
    submit(forget.clone()).unwrap();
    pass();
    assert_eq!(result_code(92), result(Error::Radio));
    assert!(COMMANDS.lock().unwrap().is_empty());
}
#[test]
fn import_uses_live_link_when_controller_finishes_before_cancel_and_recovers_lost_create() {
    let _guard = setup();
    let bytes = record();
    list(&[false]);
    pass();
    mock::with(|s| {
        s.on_cancel = Some(|| {
            hci_complete(42, 12);
            mock::with(|s| {
                s.connections[0].desc.peer_id_addr =
                    bonds::native(cordial_esp_platform::bonds::record_address(&record()));
            });
        })
    });
    submit(import_command(&bytes)).unwrap();
    submit(cmd(
        0,
        92,
        Operation::Forget(peer(bonds::native(
            cordial_esp_platform::bonds::record_address(&bytes),
        ))),
    ))
    .unwrap();
    pass();
    mock::with(|s| {
        assert_eq!(s.cancels, 1);
        assert_eq!(COMMANDS.lock().unwrap().len(), 2);
        assert!(!s.events.iter().any(|e| matches!(
            e,
            Message::Forgotten(91 | 92, _) | Message::BondResult(91 | 92, _)
        )));
        assert!(s.privacy_installs.is_empty() && s.privacy_removes.is_empty());
    });
    with_host(|h| assert!(h.auto_cancel));
    connected_event(42);
    pass();
    assert_eq!(result_code(91), Ok(()));
    assert_eq!(result_code(92), result(Error::Busy));
    mock::with(|s| assert!(s.privacy_installs.is_empty() && s.privacy_removes.is_empty()));
    bonds::with(|b| assert!(b.dirty(cordial_esp_platform::bonds::record_address(&bytes))));
    drop_handle(42, 0);
    pass();
    submit(import_command(&bytes)).unwrap();
    pass();
    mock::with(|s| {
        assert!(s.cancelling);
        s.master = None;
        s.cancelling = false;
        s.now += 2000;
    });
    unsafe { create_expired(ptr::null_mut()) };
    pass();
    assert_eq!(result_code(91), Ok(()));
    mock::with(|s| assert!(COMMANDS.lock().unwrap().is_empty() && s.privacy_installs.len() == 1));
}
#[test]
fn scan_reports_leave_room_for_a_disconnect() {
    use cordial_ble_hid::native::Host as _;
    let _guard = setup();
    let mut native = native::tests::owner();
    with_host(|h| h.scan_id = 17);
    pass();
    let data = [4, 9, b'H', b'I', b'D'];
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_DISC as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.disc = sys::ble_gap_disc_desc {
        data: data.as_ptr(),
        length_data: data.len() as u8,
        ..Default::default()
    };
    for _ in 0..=cordial_core::devices::SCAN_CANDIDATES {
        unsafe { gap(&mut event, ptr::null_mut()) };
    }
    emit(|| Event::Disconnected {
        token: 17,
        error: None,
    });
    for _ in 0..cordial_core::devices::SCAN_CANDIDATES {
        assert!(matches!(native.next_event(), Some(Event::Found { .. })));
    }
    assert!(matches!(
        native.next_event(),
        Some(Event::Disconnected { token: 17, .. })
    ));
    assert!(native.next_event().is_none());
}

#[test]
fn discovery_reports_preserve_air_address_identity_appearance_and_scan_lifetime() {
    let _guard = setup();
    let mut bytes = record();
    bytes[109..125].copy_from_slice(&[
        0xec, 0x02, 0x34, 0xa3, 0x57, 0xc8, 0xad, 0x05, 0x34, 0x10, 0x10, 0xa6, 0x0a, 0x39, 0x7d,
        0x9b,
    ]);
    bonds::with_mut(|b| b.import(&bytes).unwrap());
    with_host(|h| h.scan_id = 17);
    pass();
    let data = [4, 9, b'H', b'I', b'D', 3, 0x19, 0xc1, 3];
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_DISC as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.disc = sys::ble_gap_disc_desc {
        event_type: 0,
        addr: sys::ble_addr_t {
            type_: 1,
            val: [0xaa, 0xfb, 0x0d, 0x94, 0x81, 0x70],
        },
        rssi: -37,
        data: data.as_ptr(),
        length_data: data.len() as u8,
        ..Default::default()
    };
    let target = mock::with(|s| s.scan_target);
    for (report, connectable) in [(0, 1), (1, 1), (2, 0), (3, 0), (4, 0)] {
        event.__bindgen_anon_1.disc.event_type = report;
        unsafe { target.callback.unwrap()(&mut event, target.arg) };
        mock::with(|s| {
            let Some(Message::Profile(Event::Found {
                scan,
                kind,
                peer,
                address: Some(address),
                rssi,
                name,
                connectable: flag,
            })) = s.events.last()
            else {
                panic!("missing discovery result")
            };
            assert_eq!(
                (*scan, *kind, *rssi, *flag),
                (
                    17,
                    discovery_kind(Transport::Ble, 0x3c1),
                    -37,
                    connectable != 0
                )
            );
            assert_eq!(peer.address, [1, 2, 3, 4, 5, 6]);
            assert!(peer.random);
            assert_eq!(address.address, [0x70, 0x81, 0x94, 0x0d, 0xfb, 0xaa]);
            assert_eq!(name.as_ref(), "HID");
        });
    }
    let count = mock::with(|s| s.events.len());
    for kind in [2, 3] {
        event.__bindgen_anon_1.disc.addr.type_ = kind;
        unsafe { target.callback.unwrap()(&mut event, target.arg) };
    }
    with_host(|h| h.scan_id = 0);
    pass();
    event.__bindgen_anon_1.disc.addr.type_ = 1;
    unsafe { target.callback.unwrap()(&mut event, target.arg) };
    mock::with(|s| {
        assert_eq!(s.events.len(), count);
        assert!(s.resolving);
    });
}
#[test]
fn repeat_pairing_and_encryption_events_update_keys_and_security() {
    let _guard = setup();
    let bytes = record();
    let addr = cordial_esp_platform::bonds::record_address(&bytes);
    bonds::with_mut(|b| b.import(&bytes).unwrap());
    resident(0, 7, 12, false);
    with_host(|h| {
        h.links[0].pairing = true;
        h.links[0].mtu_done = true;
    });
    mock::with(|s| s.connections[0].desc.peer_id_addr = bonds::native(addr));
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_REPEAT_PAIRING as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.repeat_pairing.conn_handle = 7;
    assert_eq!(
        unsafe { gap(&mut event, ptr::null_mut()) },
        sys::BLE_GAP_REPEAT_PAIRING_RETRY as i32
    );
    bonds::with(|b| {
        assert!(b.dirty(addr));
        assert_eq!(b.peers().count(), 0);
    });
    mock::with(|s| assert_eq!(s.deletes, 1));
    event.type_ = sys::BLE_GAP_EVENT_ENC_CHANGE as u8;
    event.__bindgen_anon_1.enc_change.conn_handle = 7;
    event.__bindgen_anon_1.enc_change.status = 0;
    mock::with(|s| s.connections[0].desc.sec_state._bitfield_1.set(0, 3, 7));
    unsafe { gap(&mut event, ptr::null_mut()) };
    with_host(|h| assert!(h.links[0].secure));
    mock::with(|s| {
        assert!(s.events.iter().any(|e| matches!(
            e,
            Message::Profile(Event::Security {
                security: ConnectionSecurity {
                    encrypted: Some(true),
                    bonded: Some(true),
                    ..
                },
                ..
            })
        )))
    });
    with_host(|h| {
        h.links[0].secure = false;
        h.links[0].reported = false;
    });
    mock::with(|s| s.connections[0].desc.sec_state._bitfield_1.set(0, 3, 1));
    unsafe { gap(&mut event, ptr::null_mut()) };
    with_host(|h| {
        assert!(!h.links[0].secure);
        assert_eq!(h.links[0].error, Error::Auth);
        h.links[0].closing = false;
    });
    mock::with(|s| s.connections.clear());
    unsafe { gap(&mut event, ptr::null_mut()) };
    with_host(|h| assert_eq!(h.links[0].error, Error::Connection));
}
#[test]
fn completion_callbacks_distinguish_peer_errors_from_host_failures() {
    let _guard = setup();
    resident(0, 7, 12, false);
    for status in [10, 0x10a, 0x1ff] {
        complete(9, status, false);
        mock::with(|s| {
            assert!(matches!(
                s.events.last(),
                Some(Message::Profile(Event::Complete {
                    result: Err(ErrorCode::ConnectionFailed),
                    att_error: true,
                    ..
                }))
            ));
        });
    }
    for status in [13, 7, 6, 8, 4, 0x208] {
        let before = mock::with(|s| s.events.len());
        with_host(|h| h.links[0].read.start(9));
        let error = sys::ble_gatt_error {
            status: status as u16,
            ..Default::default()
        };
        unsafe { uuid_callback(7, &error, ptr::null_mut(), 9usize as *mut c_void) };
        mock::with(|s| {
            assert_eq!(s.events.len(), before + 1);
            assert!(
                matches!(s.events.last(), Some(Message::Profile(Event::Complete {
                    result: Err(e), att_error: false, ..
                })) if *e != ErrorCode::UnsupportedHid)
            );
        });
    }
    for status in [10, 0x10a, 0x102, 0x108, 0x106, 0x10d, 0x1ff] {
        let before = mock::with(|s| s.events.len());
        with_host(|h| h.links[0].read.start(9));
        unsafe {
            uuid_callback(
                7,
                &sys::ble_gatt_error {
                    status,
                    ..Default::default()
                },
                ptr::null_mut(),
                9usize as *mut c_void,
            )
        };
        mock::with(|s| {
            assert_eq!(s.events.len(), before + 1);
            assert!(matches!(
                s.events.last(),
                Some(Message::Profile(Event::Complete {
                    result: Err(ErrorCode::UnsupportedHid),
                    att_error: true,
                    ..
                }))
            ));
        });
    }
}
#[test]
fn database_out_of_sync_is_distinct_from_host_and_other_att_errors() {
    let _guard = setup();
    resident(0, 7, 12, false);
    for status in [0x112, 0x12, 0x10a, 0x212] {
        let error = sys::ble_gatt_error {
            status,
            ..Default::default()
        };
        let before = mock::with(|s| s.events.len());
        with_host(|h| h.links[0].read.start(13));
        unsafe {
            uuid_callback(7, &error, ptr::null_mut(), 13usize as *mut c_void);
            write_callback(7, &error, ptr::null_mut(), 14usize as *mut c_void);
        }
        mock::with(|s| {
            let completions = &s.events[before..];
            assert_eq!(completions.len(), 2);
            for (request, message) in (13..=14).zip(completions) {
                assert!(match message {
                    Message::Profile(Event::DatabaseOutOfSync { request: id }) =>
                        status == 0x112 && *id == request,
                    Message::Profile(Event::Complete { request: id, .. }) =>
                        status != 0x112 && *id == request,
                    _ => false,
                });
            }
        });
    }
}

#[test]
fn an_encrypted_key_report_reaches_the_admitted_link_before_mtu_completion() {
    let _guard = setup();
    resident(0, 7, 12, false);
    let mut report = [0, 0, 4, 0, 0, 0, 0, 0];
    notify(7, 11, &mut report);
    mock::with(|s| assert!(s.events.is_empty()));

    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_ENC_CHANGE as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.enc_change.conn_handle = 7;
    mock::with(|s| s.connections[0].desc.sec_state._bitfield_1.set(0, 3, 7));
    unsafe { gap(&mut event, ptr::null_mut()) };
    notify(7, 11, &mut report);
    mock::with(|s| {
        assert!(
            matches!(s.events.as_slice(), [Message::Profile(Event::Notification {
                token: 20, handle: 11, data, ..
            })] if data.bytes() == report)
        );
    });

    unsafe {
        mtu_callback(
            7,
            &sys::ble_gatt_error::default(),
            47,
            20usize as *mut c_void,
        )
    };
    mock::with(|s| {
        assert!(matches!(
            s.events.as_slice(),
            [
                _,
                Message::Bonds(_),
                Message::Profile(Event::Connected { max_output: 44, .. }),
                Message::Profile(Event::Security { .. })
            ]
        ));
    });

    with_host(|h| h.links[0].closing = true);
    notify(7, 11, &mut report);
    notify(7, 3, &mut [1, 0, 0xff, 0xff]);
    mock::with(|s| {
        assert!(matches!(
            &s.events[4..],
            [Message::Profile(Event::CacheCandidate {
                handle: Some(3),
                ..
            })]
        ));
    });
}

#[test]
fn an_incoming_bonded_change_is_a_cold_hint_even_if_the_offer_is_rejected() {
    let _guard = setup();
    resident(0, 7, 12, false);
    with_host(|h| {
        h.links[0] = Link::default();
        h.incoming.attempt = 9;
        h.incoming.handle = 7;
    });
    let identity = Peer {
        address: [1, 2, 3, 4, 5, 6],
        random: true,
        transport: Transport::Ble,
    };
    mock::with(|s| {
        s.connections[0].desc.sec_state._bitfield_1.set(0, 3, 7);
        s.connections[0].desc.peer_id_addr = address(identity);
    });
    notify(7, 11, &mut [0, 0, 4, 0, 0, 0, 0, 0]);
    notify(7, 3, &mut [1, 0, 0xff, 0xff]);
    mock::with(|s| {
        assert!(
            matches!(s.events.as_slice(), [Message::Profile(Event::CacheCandidate {
                peer, handle: Some(3)
            })] if *peer == identity)
        );
    });
    with_host(|h| h.command(&cmd(0, 0, Operation::Accept(9))));
    mock::with(|s| assert_eq!(s.events.len(), 1));
}

#[test]
fn a_secure_token_keeps_a_pre_mtu_cache_hint_and_the_original_input_until_disconnect() {
    let _guard = setup();
    resident(0, 7, 12, false);
    let identity = Peer {
        address: [1, 2, 3, 4, 5, 6],
        random: true,
        transport: Transport::Ble,
    };
    mock::with(|s| {
        s.connections[0].desc.sec_state._bitfield_1.set(0, 3, 7);
        s.connections[0].desc.peer_id_addr = address(identity);
    });
    with_host(|h| h.links[0].secure = true);

    let mut report = [1, 0, 4, 0];
    notify(7, 11, &mut report);
    drop_handle(7, 0x213);
    mock::with(|s| {
        assert!(matches!(s.events.as_slice(), [
                Message::Profile(Event::CacheCandidate { peer, handle: Some(11) }),
                Message::Profile(Event::Notification { token: 20, handle: 11, data, .. }),
                Message::Bonds(_),
                Message::Profile(Event::Disconnected { token: 20, .. }),
            ] if *peer == identity && data.bytes() == report));
    });
}

fn finish_long_write(status: u16) {
    let (conn, cb, arg) = mock::with(|s| s.long_write.take().unwrap());
    let error = sys::ble_gatt_error {
        status,
        ..Default::default()
    };
    unsafe { cb.unwrap()(conn, &error, ptr::null_mut(), arg) };
}

#[test]
fn prepare_write_failure_closes_only_the_writing_link() {
    let _guard = setup();
    resident(0, 7, 12, false);
    resident(1, 8, 12, false);
    let write = Operation::Gatt(Gatt::Write {
        handle: 13,
        data: Box::new([4; 21]),
        response: true,
    });
    submit(cmd(20, 1, write.clone())).unwrap();
    pass();
    finish_long_write((sys::BLE_HS_ERR_ATT_BASE + sys::BLE_ATT_ERR_INVALID_ATTR_VALUE_LEN) as u16);
    assert_eq!(result_code(1), Err(ErrorCode::HidReportTooLarge));
    mock::with(|s| assert_eq!(s.terminates, [7]));

    submit(cmd(20, 2, write.clone())).unwrap();
    submit(cmd(21, 3, write)).unwrap();
    pass();
    finish_long_write(0);
    assert_eq!(result_code(2), Err(ErrorCode::ConnectionFailed));
    assert_eq!(result_code(3), Ok(()));
    mock::with(|s| assert_eq!(s.gatt_writes, [(7, 13, vec![4; 21]), (8, 13, vec![4; 21])]));
}

#[test]
fn a_service_change_callback_retires_only_old_commands_waiting_on_the_host_task() {
    let _guard = setup();
    resident(0, 7, 12, false);
    resident(1, 8, 12, false);
    with_host(|h| {
        for link in &mut h.links[..2] {
            link.secure = true;
            link.reported = true;
        }
    });
    mock::with(|s| s.connections[0].desc.sec_state._bitfield_1.set(0, 3, 7));
    watch_change(20, Some(3));
    watch_change(21, Some(3));
    let cccd = cmd(
        20,
        1,
        Operation::Gatt(Gatt::Subscribe {
            cccd: 12,
            indications: false,
        }),
    );
    submit(cccd.clone()).unwrap();
    submit(cmd(
        21,
        2,
        Operation::Gatt(Gatt::Write {
            handle: 13,
            data: Box::new([4; 21]),
            response: true,
        }),
    ))
    .unwrap();
    notify(7, 3, &mut [1, 0, 0xff, 0xff]);
    mock::with(|s| {
        assert!(matches!(
            s.events[0],
            Message::Profile(Event::CacheChanged {
                token: 20,
                revision: 1,
                ..
            })
        ));
    });
    // An acknowledgment cannot resurrect a command stamped before the notice.
    acknowledge_change(20, 1);
    pass();
    mock::with(|s| {
        assert_eq!(s.gatt_writes, [(8, 13, vec![4; 21])]);
        assert!(matches!(
            s.events[1],
            Message::Profile(Event::Complete {
                request: 1,
                result: Err(ErrorCode::ConnectionFailed),
                ..
            })
        ));
    });
    finish_long_write(0);
    assert_eq!(result_code(2), Ok(()));
    assert_eq!(
        submit(Command {
            revision: revision(20),
            request: 3,
            ..cccd
        }),
        Ok(())
    );
    pass();
    mock::with(|s| assert_eq!(s.gatt_writes.last(), Some(&(7, 12, vec![1, 0]))));
}

#[test]
fn sdk_timers_use_converted_ticks() {
    let _guard = setup();
    mock::with(|s| {
        s.tick_divisor = 10;
        s.now = 40;
    });
    with_host(|h| {
        h.reconnect_count = 1;
        h.delay_auto();
        assert_eq!(h.retry_deadline, 65);
        assert!(h.retry.active());
    });
    mock::with(|s| assert!(s.timers.values().any(|t| *t == (true, 65))));
    list(&[false]);
    expire_retry();
    // The controller create watchdog uses one second in converted ticks.
    with_host(|h| {
        mock::with(|s| {
            assert_eq!(
                s.timers[&(&*h.create_timeout.0 as *const _ as usize)],
                (true, 165)
            );
        })
    });
    hci_complete(42, 12);
    pass();
    with_host(|h| {
        assert_eq!(h.create_deadline, 565);
        mock::with(|s| {
            assert_eq!(
                s.timers[&(&*h.create_timeout.0 as *const _ as usize)],
                (true, 565)
            )
        });
    });
    connected_event(42);
    with_host(|h| {
        mock::with(|s| {
            assert_eq!(
                s.timers[&(&*h.incoming_timeout.0 as *const _ as usize)],
                (true, 565)
            );
        })
    });
    drop_handle(42, 0);
    resident(0, 10, 6, false);
    with_host(|h| {
        h.links[0].create_interval = 6;
        h.settle(0, &connection(10).unwrap());
        assert_eq!(h.lengthening_deadline, 265);
        mock::with(|s| {
            assert_eq!(
                s.timers[&(&*h.lengthening.0 as *const _ as usize)],
                (true, 265)
            )
        });
    });
}

#[test]
fn notification_and_reads_copy_only_fragmented_mbufs_and_reject_truncation() {
    let _guard = setup();
    resident(0, 7, 12, false);
    mock::with(|s| s.connections[0].desc.sec_state._bitfield_1.set(0, 3, 7));
    with_host(|h| h.links[0].secure = true);
    #[repr(C)]
    struct Packet {
        mbuf: sys::os_mbuf,
        header: sys::os_mbuf_pkthdr,
    }
    let mut bytes = [1, 2, 3, 4];
    let mut tail = sys::os_mbuf {
        om_data: unsafe { bytes.as_mut_ptr().add(2) },
        om_len: 2,
        ..Default::default()
    };
    let mut packet = Packet {
        mbuf: sys::os_mbuf {
            om_data: bytes.as_mut_ptr(),
            om_len: 4,
            ..Default::default()
        },
        header: sys::os_mbuf_pkthdr {
            omp_len: 4,
            ..Default::default()
        },
    };
    let mut event = sys::ble_gap_event {
        type_: sys::BLE_GAP_EVENT_NOTIFY_RX as u8,
        ..Default::default()
    };
    event.__bindgen_anon_1.notify_rx.conn_handle = 7;
    event.__bindgen_anon_1.notify_rx.attr_handle = 3;
    event.__bindgen_anon_1.notify_rx.om = &mut packet.mbuf;
    let mut attr = sys::ble_gatt_attr {
        handle: 3,
        offset: 0,
        om: &mut packet.mbuf,
    };
    for (secure, closing, handle) in [(false, false, 7), (true, true, 7), (true, false, 8)] {
        with_host(|h| {
            h.links[0].secure = secure;
            h.links[0].closing = closing;
        });
        mock::with(|s| {
            s.connections[0]
                .desc
                .sec_state
                ._bitfield_1
                .set(0, 3, if secure { 7 } else { 0 })
        });
        event.__bindgen_anon_1.notify_rx.conn_handle = handle;
        let before = mock::with(|s| s.events.len());
        unsafe { gap(&mut event, ptr::null_mut()) };
        mock::with(|s| assert_eq!(s.events.len(), before + usize::from(closing)));
    }
    event.__bindgen_anon_1.notify_rx.conn_handle = 7;
    with_host(|h| {
        h.links[0].secure = true;
        h.links[0].closing = false;
        h.links[0].mtu_done = true;
        h.links[0].reported = true;
    });
    let before = mock::with(|s| s.mbuf_copies);
    for fragmented in [false, true] {
        if fragmented {
            packet.mbuf.om_len = 2;
            packet.mbuf.om_next.sle_next = &mut tail;
        }
        event.__bindgen_anon_1.notify_rx.om = &mut packet.mbuf;
        attr.om = &mut packet.mbuf;
        unsafe { gap(&mut event, ptr::null_mut()) };
        with_host(|h| h.links[0].read.start(9));
        unsafe {
            read_callback(
                7,
                &sys::ble_gatt_error::default(),
                &mut attr,
                9usize as *mut c_void,
            )
        };
        with_host(|h| h.links[0].read.start(9));
        unsafe {
            uuid_callback(
                7,
                &sys::ble_gatt_error::default(),
                &mut attr,
                9usize as *mut c_void,
            )
        };
        mock::with(|s| {
            assert_eq!(s.mbuf_copies, before + if fragmented { 3 } else { 0 });
            for event in s.events.iter().rev().take(3) {
                assert!(matches!(event,
                        Message::Profile(Event::Data { data, .. } | Event::Notification { data, .. })
                        if data.bytes() == [1, 2, 3, 4]));
            }
        });
    }
    let mut oversized = [0u8; 513];
    packet.mbuf.om_next.sle_next = ptr::null_mut();
    packet.mbuf.om_data = oversized.as_mut_ptr();
    packet.mbuf.om_len = 513;
    packet.header.omp_len = 513;
    let before = mock::with(|s| (s.events.len(), s.mbuf_copies));
    assert_eq!(
        unsafe { emit_mbuf(&packet.mbuf, |_| panic!("oversize input")) },
        sys::BLE_HS_EMSGSIZE as i32
    );
    mock::with(|s| assert_eq!((s.events.len(), s.mbuf_copies), before));
    packet.mbuf.om_data = bytes.as_mut_ptr();
    packet.mbuf.om_len = 2;
    packet.header.omp_len = 4;
    packet.mbuf.om_next.sle_next = ptr::null_mut();
    event.__bindgen_anon_1.notify_rx.om = &mut packet.mbuf;
    attr.om = &mut packet.mbuf;
    unsafe { gap(&mut event, ptr::null_mut()) };
    with_host(|h| assert_eq!(h.links[0].error, Error::Overflow));
    with_host(|h| h.links[0].read.start(10));
    assert_eq!(
        unsafe {
            read_callback(
                7,
                &sys::ble_gatt_error::default(),
                &mut attr,
                10usize as *mut c_void,
            )
        },
        sys::BLE_HS_EMSGSIZE as i32
    );
    assert_eq!(result_code(10), result(Error::ReportSize));
}

#[test]
fn sdk_callback_arguments_identify_direct_and_accept_list_attempts() {
    let _guard = setup();
    submit(connect(17, false, false)).unwrap();
    pass();
    mock::with(|s| assert_eq!(s.master.unwrap().arg as usize, 17));
    finish_create(sys::BLE_HS_ENOTCONN as i32);
    list(&[false]);
    pass();
    let attempt = with_host(|h| h.auto_attempt);
    mock::with(|s| assert_eq!(s.master.unwrap().arg as usize, attempt as usize));
}

#[test]
fn bond_commands_keep_primary_failures_and_retry_scan_and_privacy_cleanup() {
    let _guard = setup();
    let mut bytes = record();
    let addr = cordial_esp_platform::bonds::record_address(&bytes);
    with_host(|h| h.scan_id = 1);
    pass();
    submit(import_command(&bytes)).unwrap();
    pass();
    let installed = mock::with(|s| s.privacy_installs.len());
    submit(import_command(&bytes)).unwrap();
    pass();
    mock::with(|s| assert_eq!(s.privacy_installs.len(), installed));
    bytes[109] ^= 1;
    mock::with(|s| s.stop_status = sys::BLE_HS_EBUSY as i32);
    submit(import_command(&bytes)).unwrap();
    pass();
    assert_eq!(result_code(91), result(Error::Busy));
    bonds::with(|b| assert!(!b.same_privacy(&bytes)));
    mock::with(|s| {
        assert_eq!(s.privacy_installs.len(), installed);
        assert!(s.scanning);
        s.stop_status = 0;
        s.install_status = 0x212;
        s.cleanup_status = 0x20c;
        s.scan_status = sys::BLE_HS_ENOMEM as i32;
    });
    submit(import_command(&bytes)).unwrap();
    pass();
    assert_eq!(result_code(91), result(Error::Radio));
    bonds::with(|b| {
        assert!(b.same_privacy(&bytes));
        assert!(b.dirty(addr));
    });
    with_host(|h| assert_eq!(h.scan_id, 1));
    let starts = mock::with(|s| {
        assert!(!s.scanning);
        s.scan_starts
    });
    pass();
    mock::with(|s| {
        assert_eq!(s.scan_starts, starts + 1);
        s.remove_status = 0;
        s.install_status = 0;
        s.cleanup_status = 0;
        s.scan_status = 0;
    });
    submit(import_command(&bytes)).unwrap();
    pass();
    assert_eq!(result_code(91), Ok(()));
    bonds::with(|b| assert!(!b.dirty(addr)));
    mock::with(|s| assert!(s.scanning));
    let forget = cmd(0, 92, Operation::Forget(peer(bonds::native(addr))));
    mock::with(|s| s.scan_status = sys::BLE_HS_ENOMEM as i32);
    submit(forget.clone()).unwrap();
    pass();
    assert_eq!(result_code(92), Ok(()));
    bonds::with(|b| assert_eq!(b.peers().count(), 0));
    with_host(|h| assert_eq!(h.scan_id, 1));
    // Both queued bond operations finish before one restart attempt.
    let starts = mock::with(|s| s.scan_starts);
    submit(import_command(&bytes)).unwrap();
    submit(forget.clone()).unwrap();
    pass();
    assert_eq!(result_code(91), Ok(()));
    assert_eq!(result_code(92), Ok(()));
    mock::with(|s| {
        assert_eq!(s.scan_starts, starts + 1);
        assert!(COMMANDS.lock().unwrap().is_empty());
        s.scan_status = 0;
    });
    pass();
    mock::with(|s| assert!(s.scanning));
}

#[test]
fn full_security_queue_fails_the_link_without_losing_pending_actions() {
    let _guard = setup();
    resident(0, 7, 12, false);
    HOST.with_borrow_mut(|host| {
        let h = host.as_mut().unwrap();
        for index in 0..CONNECTIONS {
            h.queue_security(SecurityAction::Start {
                token: 100 + index as u32,
                handle: 30 + index as u16,
            });
        }
        h.queue_security(SecurityAction::Start {
            token: 20,
            handle: 7,
        });
        assert!(h.links[0].closing);
        assert_eq!(h.links[0].error, Error::Capacity);
        for index in 0..CONNECTIONS {
            assert!(
                matches!(h.pop_security(), Some(SecurityAction::Start { token, handle })
                if token == 100 + index as u32 && handle == 30 + index as u16)
            );
        }
        assert!(h.pop_security().is_none());
    });
    mock::with(|s| assert_eq!(s.terminates, [7]));
}

#[test]
fn intentional_accept_list_cancellation_does_not_back_off() {
    let _guard = setup();
    for status in [sys::BLE_HS_EAPP, sys::BLE_HS_EPREEMPTED] {
        list(&[false]);
        pass();
        finish_create(status as i32);
        with_host(|h| assert!(!h.retry_pending));
        pass();
        with_host(|h| assert!(h.auto_active));
        finish_create(status as i32);
    }
}
