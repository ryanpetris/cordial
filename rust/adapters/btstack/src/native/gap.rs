use super::*;

const REJECT_RETRY_MS: u64 = 5000;

pub(super) unsafe fn initialize() {
    unsafe {
        sys::l2cap_init();
        // Bound callback expansion to 61 descriptor rows per ATT response.
        sys::l2cap_set_max_le_mtu(247);
        sys::sm_init();
        sys::gatt_client_init();
        sys::gatt_client_mtu_enable_auto_negotiation(0);
        sys::att_server_init(
            include_bytes!(concat!(env!("OUT_DIR"), "/host.bin")).as_ptr(),
            None,
            None,
        );
        sys::sm_set_secure_connections_only_mode(false);
        sys::sm_set_io_capabilities(sys::IO_CAPABILITY_KEYBOARD_DISPLAY);
        sys::sm_set_authentication_requirements(
            (sys::SM_AUTHREQ_BONDING
                | sys::SM_AUTHREQ_SECURE_CONNECTION
                | sys::SM_AUTHREQ_MITM_PROTECTION) as u8,
        );
        sys::sm_set_encryption_key_size_range(7, 16);
        sys::gap_set_bondable_mode(0);
        sys::gap_set_scan_parameters(1, 0x60, 0x30);
        // HID links use 7.5 ms intervals, no peripheral latency, and 2.56 s supervision.
        sys::gap_set_connection_parameters(0x10, 0x10, 6, 6, 0, 0x100, 0, 0);
        sys::gap_set_scan_duplicate_filter(true);
        sys::hci_set_hardware_error_callback(Some(hardware_error));
        for (callback, register) in [
            (
                early_callback as unsafe extern "C" fn(u8, u16, *mut u8, u16),
                sys::hci_add_event_handler_for_security_manager
                    as unsafe extern "C" fn(*mut sys::btstack_packet_callback_registration_t),
            ),
            (hci_callback, sys::hci_add_event_handler),
            (sm_callback, sys::sm_add_event_handler),
            (l2cap_callback, sys::l2cap_add_event_handler),
        ] {
            // BTstack retains registration nodes until power-off and across restarts.
            let node = Box::leak(Box::new(sys::btstack_packet_callback_registration_t {
                item: sys::btstack_linked_item_t {
                    next: ptr::null_mut(),
                },
                callback: Some(callback),
            }));
            register(node);
        }
        let listener = Box::leak(Box::new(
            core::mem::zeroed::<sys::gatt_client_notification_t>(),
        ));
        sys::gatt_client_listen_for_characteristic_value_updates(
            listener,
            Some(gatt_callback),
            sys::GATT_CLIENT_ANY_CONNECTION as u16,
            ptr::null_mut(),
        );
    }
}
// The owner pointer refers to pinned state and callbacks run only on its task.
unsafe fn owner() -> &'static Core {
    unsafe { &*OWNER.load(Ordering::Acquire) }
}
unsafe extern "C" fn hardware_error(_: u8) {
    unsafe { owner() }.hardware_error.set(true);
}
pub(super) unsafe extern "C" fn hci_callback(kind: u8, _: u16, p: *mut u8, len: u16) {
    if u32::from(kind) == sys::HCI_EVENT_PACKET {
        unsafe {
            enqueue(Kind::Hci, p, len);
        }
    }
}
pub(super) unsafe extern "C" fn gatt_callback(kind: u8, _: u16, p: *mut u8, len: u16) {
    if u32::from(kind) == sys::HCI_EVENT_PACKET {
        unsafe {
            enqueue(Kind::Gatt, p, len);
        }
    }
}
#[unsafe(no_mangle)]
extern "C" fn cordial_btstack_gatt_stale(handle: u16) -> bool {
    let owner = OWNER.load(Ordering::Acquire);
    let Some(core) = (unsafe { owner.as_ref() }) else {
        return false;
    };
    core.bindings.iter().enumerate().any(|(i, b)| {
        let b = b.get();
        b.handle == handle
            && b.request.is_some()
            && core.request_revisions[i].get() != core.fences[i].get().observed
    })
}

pub(super) fn change_candidate(bytes: &[u8]) -> Option<u16> {
    (bytes.len() >= 16
        && matches!(
            u32::from(bytes[0]),
            sys::GATT_EVENT_NOTIFICATION | sys::GATT_EVENT_INDICATION
        )
        && word(bytes, 10) == 4
        && word(bytes, 8) != 0
        && cordial_ble_hid::native::service_changed(&bytes[12..16]))
    .then(|| word(bytes, 8))
}

unsafe fn enqueue(kind: Kind, pointer: *mut u8, len: u16) {
    let core = unsafe { owner() };
    let bytes = unsafe { core::slice::from_raw_parts(pointer, usize::from(len)) };
    if bytes.len() < 2 {
        return;
    }
    // BTstack expands scan batches before delivering the original HCI event.
    // Scan rows may be dropped and never consume the control reserve.
    #[cfg(feature = "classic")]
    let inquiry = u32::from(bytes[0]) == sys::GAP_EVENT_INQUIRY_RESULT;
    #[cfg(not(feature = "classic"))]
    let inquiry = false;
    let scan = matches!(kind, Kind::Hci)
        && (u32::from(bytes[0]) == sys::GAP_EVENT_ADVERTISING_REPORT || inquiry);
    if matches!(kind, Kind::Hci)
        && bytes.len() >= 3
        && u32::from(bytes[0]) == sys::HCI_EVENT_LE_META
        && u32::from(bytes[2]) == sys::HCI_SUBEVENT_LE_ADVERTISING_REPORT
    {
        return;
    }
    let handle = match kind {
        Kind::Gatt | Kind::Sm if bytes.len() >= 4 => word(bytes, 2),
        Kind::Hci
            if bytes.len() >= 5 && u32::from(bytes[0]) == sys::HCI_EVENT_DISCONNECTION_COMPLETE =>
        {
            word(bytes, 3)
        }
        _ => INVALID,
    };
    let slot = core
        .bindings
        .iter()
        .position(|b| handle != INVALID && b.get().handle == handle);
    let binding = slot.map_or(Binding::EMPTY, |i| core.bindings[i].get());
    let secure = matches!(kind, Kind::Gatt)
        && handle != INVALID
        && unsafe { sys::gap_bonded(handle) && sys::gap_encryption_key_size(handle) >= 7 };
    let mut change_revision = 0;
    let mut change_control = false;
    if secure && let Some((i, changed)) = slot.zip(change_candidate(bytes)) {
        let mut fence = core.fences[i].get();
        if let Some(revision) = fence.observe(changed) {
            change_revision = revision;
            core.fences[i].set(fence);
        }
        change_control = change_revision != 0 || !fence.watched();
    }
    // HCI and SM callbacks carry ownership and security transitions. They drain
    // after each native dispatch and never compete with GATT data for space.
    if matches!(kind, Kind::Gatt)
        && !change_control
        && u32::from(bytes[0]) != sys::GATT_EVENT_QUERY_COMPLETE
        && let Some(i) = slot
    {
        let packets = core.packets.borrow();
        let mut count = 0;
        let mut size = bytes.len();
        for packet in packets
            .iter()
            .filter(|p| matches!(p.kind, Kind::Gatt) && p.binding.handle == handle)
        {
            count += 1;
            size += packet.bytes.len();
        }
        // One negotiated ATT response fits even when every row has its own callback.
        if count >= 64 || size > 4096 {
            core.overflow[i].set(true);
            return;
        }
    }
    #[cfg(feature = "classic")]
    if matches!(kind, Kind::Hci)
        && bytes.len() > CONTROL_BYTES
        && u32::from(bytes[0]) == sys::HCI_EVENT_HID_META
    {
        let cid = word(bytes, 3);
        let packets = core.packets.borrow();
        let mut count = 0;
        let mut size = bytes.len();
        for p in packets.iter().filter(|p| {
            matches!(p.kind, Kind::Hci) && p.bytes.len() > CONTROL_BYTES && word(&p.bytes, 3) == cid
        }) {
            count += 1;
            size += p.bytes.len();
        }
        if count >= 8 || size > 4096 {
            packet_overflow(core, kind, slot, bytes);
            return;
        }
    }
    let control = !scan
        && (change_control
            || !matches!(kind, Kind::Gatt)
            || u32::from(bytes[0]) == sys::GATT_EVENT_QUERY_COMPLETE)
        && bytes.len() <= CONTROL_BYTES;
    #[cfg(feature = "classic")]
    let refresh_pending = matches!(kind, Kind::Hci)
        && bytes.len() >= 5
        && u32::from(bytes[0]) == sys::HCI_EVENT_ENCRYPTION_KEY_REFRESH_COMPLETE
        && bytes[2] == 0
        && unsafe { sys::hci_connection_for_handle(word(bytes, 3)).as_ref() }
            .is_some_and(|c| c.bonding_flags & sys::BONDING_SEND_READ_ENCRYPTION_KEY_SIZE != 0);
    let mut packets = core.packets.borrow_mut();
    if scan
        && packets
            .iter()
            .filter(|p| matches!(p.kind, Kind::Scan))
            .count()
            >= EVENTS
    {
        return;
    }
    let data = if control {
        // Native control callbacks drain after each dispatch. Each live link can
        // contribute security and teardown, with four radio-wide transitions.
        let Some(mut data) = core.controls.borrow_mut().pop() else {
            if change_control && let Some(i) = slot {
                let candidate = change_candidate(bytes);
                let lost = &core.lost_changes[i];
                let handle = match lost.get() {
                    Some((_, previous)) if previous != candidate => None,
                    _ => candidate,
                };
                lost.set(Some((binding, handle)));
            }
            core.hardware_error.set(true);
            core.changed.signal(());
            return;
        };
        data.extend_from_slice(bytes);
        data
    } else {
        let data = if bytes.len() <= 1032
            && packets.len() < CONTROL_PACKETS + DATA_PACKETS
            && reserve_rows(&mut packets, CONTROL_PACKETS).is_ok()
        {
            copy_bytes(bytes).ok()
        } else {
            None
        };
        let Some(data) = data else {
            if scan {
                return;
            }
            packet_overflow(core, kind, slot, bytes);
            return;
        };
        data
    };
    #[cfg(feature = "classic")]
    let kind = if refresh_pending { Kind::Refresh } else { kind };
    let kind = if scan { Kind::Scan } else { kind };
    packets.push_back(Packet {
        kind,
        bytes: data,
        control,
        binding,
        slot: slot.map(|i| i as u8),
        secure,
        att_response: core.receiving_att.get(),
        change_revision,
    });
    core.changed.signal(());
}
fn packet_overflow(core: &Core, kind: Kind, slot: Option<usize>, bytes: &[u8]) {
    if let Some(i) = slot {
        core.overflow[i].set(true);
        return;
    }
    #[cfg(feature = "classic")]
    if matches!(kind, Kind::Hci)
        && bytes.len() >= 5
        && u32::from(bytes[0]) == sys::HCI_EVENT_HID_META
        && word(bytes, 3) != 0
        && let Some(entry) = core
            .classic_overflow
            .iter()
            .find(|entry| entry.get() == 0 || entry.get() == word(bytes, 3))
    {
        entry.set(word(bytes, 3));
        return;
    }
    #[cfg(not(feature = "classic"))]
    let _ = bytes;
    if !matches!(kind, Kind::Gatt) {
        core.hardware_error.set(true);
        core.changed.signal(());
    }
}
unsafe extern "C" fn early_callback(kind: u8, _: u16, p: *mut u8, len: u16) {
    if u32::from(kind) != sys::HCI_EVENT_PACKET {
        return;
    }
    let bytes = unsafe { core::slice::from_raw_parts(p, usize::from(len)) };
    if bytes.len() < 3 {
        return;
    }
    if u32::from(bytes[0]) == sys::HCI_EVENT_META_GAP
        && u32::from(bytes[2]) == sys::GAP_SUBEVENT_LE_CONNECTION_COMPLETE
        && bytes.len() >= 36
    {
        if unsafe { sys::gap_subevent_le_connection_complete_get_status(p) } != 0
            || unsafe { sys::gap_subevent_le_connection_complete_get_role(p) }
                != sys::HCI_ROLE_MASTER as u8
        {
            return;
        }
        let handle = unsafe { sys::gap_subevent_le_connection_complete_get_connection_handle(p) };
        let core = unsafe { owner() };
        if core.pending_pair.get() {
            core.pair_handle.set(handle);
        }
        let mut it = unsafe { core::mem::zeroed::<sys::btstack_linked_list_iterator_t>() };
        unsafe {
            sys::hci_connections_get_iterator(&mut it);
        }
        while unsafe { sys::btstack_linked_list_iterator_has_next(&mut it) } {
            let connection = unsafe {
                &*sys::btstack_linked_list_iterator_next(&mut it).cast::<sys::hci_connection_t>()
            };
            if connection.con_handle == handle
                || connection.state != sys::OPEN
                || !unsafe { sys::hci_is_le_connection_type(connection.address_type) }
            {
                continue;
            }
            if let Some(wait) = core.waits.iter().find(|w| w.get().handle == INVALID) {
                // Giving an existing LE link 300 ms avoids concurrent controller security failures.
                wait.set(SecurityWait {
                    handle,
                    until: (core.now)() + 300,
                    reencrypt: false,
                });
            }
            break;
        }
    } else if bytes.len() >= 13
        && u32::from(bytes[0]) == sys::HCI_EVENT_LE_META
        && u32::from(bytes[2]) == sys::HCI_SUBEVENT_LE_REMOTE_CONNECTION_PARAMETER_REQUEST
    {
        unsafe {
            prefer_fast(word(bytes, 3), sys::CON_PARAMETER_UPDATE_REPLY);
        }
    }
}
unsafe extern "C" fn l2cap_callback(kind: u8, _: u16, p: *mut u8, len: u16) {
    if u32::from(kind) != sys::HCI_EVENT_PACKET || len < 12 {
        return;
    }
    let bytes = unsafe { core::slice::from_raw_parts(p, usize::from(len)) };
    if u32::from(bytes[0]) == sys::L2CAP_EVENT_CONNECTION_PARAMETER_UPDATE_REQUEST {
        unsafe {
            prefer_fast(word(bytes, 2), sys::CON_PARAMETER_UPDATE_SEND_RESPONSE);
        }
    }
}
unsafe fn prefer_fast(handle: u16, state: sys::le_con_parameter_update_state_t) {
    // BTstack stages a validated reply first. Some controllers refuse a single
    // interval, so retain the peer's two shortest values.
    if let Some(native) = unsafe { sys::hci_connection_for_handle(handle).as_mut() }
        && native.le_con_parameter_update_state == state
        && native.le_conn_interval_max > native.le_conn_interval_min
    {
        native.le_conn_interval_max = native.le_conn_interval_min + 1;
    }
}
unsafe extern "C" fn sm_callback(kind: u8, _: u16, p: *mut u8, len: u16) {
    if u32::from(kind) != sys::HCI_EVENT_PACKET || len < 4 {
        return;
    }
    let bytes = unsafe { core::slice::from_raw_parts(p, usize::from(len)) };
    let core = unsafe { owner() };
    let handle = word(bytes, 2);
    if u32::from(bytes[0]) == sys::SM_EVENT_IDENTITY_RESOLVING_SUCCEEDED {
        let wait = core.waits.iter().find(|w| w.get().handle == handle);
        if let Some(native) = unsafe { sys::hci_connection_for_handle(handle).as_mut() } {
            // SM queues proactive encryption before identity listeners run.
            if (wait.is_some() || native.state != sys::OPEN || core.pair_handle.get() == handle)
                && native.sm_connection.sm_engine_state == sys::SM_INITIATOR_PH4_HAS_LTK
            {
                native.sm_connection.sm_engine_state = sys::SM_INITIATOR_CONNECTED;
                if let Some(wait) = wait {
                    let mut value = wait.get();
                    value.reencrypt = true;
                    wait.set(value);
                }
            }
        }
    }
    unsafe {
        enqueue(Kind::Sm, p, len);
    }
}
pub(super) fn backoff(delay: &mut u32, floor: u32) -> u64 {
    let wait = (*delay).max(floor);
    *delay = if wait == 0 { 250 } else { (wait * 2).min(4000) };
    u64::from(wait)
}
fn disconnect_handle(handle: u16, core: &Core) -> u32 {
    for wait in &core.waits {
        if wait.get().handle == handle {
            wait.set(SecurityWait::EMPTY);
        }
    }
    u32::from(unsafe { sys::gap_disconnect(handle) })
}
pub(super) fn security_error(status: u8) -> Error {
    match u32::from(status) {
        sys::ERROR_CODE_AUTHENTICATION_FAILURE
        | sys::ERROR_CODE_PIN_OR_KEY_MISSING
        | sys::ERROR_CODE_PAIRING_NOT_ALLOWED
        | sys::ERROR_CODE_PAIRING_WITH_UNIT_KEY_NOT_SUPPORTED
        | sys::ERROR_CODE_INSUFFICIENT_SECURITY
        | sys::ERROR_CODE_CONNECTION_TERMINATED_DUE_TO_MIC_FAILURE => Error::AuthenticationFailed,
        // Transport failures leave saved keys available for the next attempt.
        _ => Error::ConnectionFailed,
    }
}
impl Radio {
    pub(super) fn start(&mut self, core: &Core) -> Result<(), Error> {
        let now = (core.now)();
        core.filter_command.set(None);
        core.auto_ack.set(None);
        self.restarting = false;
        if unsafe { sys::hci_power_control(sys::HCI_POWER_ON) } == 0 {
            self.startup_until = Some(now + HCI_TIMEOUT_MS);
            return Ok(());
        }
        self.startup_until = None;
        self.restarting = true;
        self.restart_at = now + backoff(&mut self.restart_delay, 250);
        Err(Error::RadioUnavailable)
    }
    pub(super) fn fail(&mut self, i: usize, error: Error, core: &Core) {
        if let Some(l) = &mut self.links[i]
            && !l.ended
        {
            l.error = Some(error);
            self.close(i, core);
        }
    }
    pub(super) fn close(&mut self, i: usize, core: &Core) {
        let Some(l) = &mut self.links[i] else {
            return;
        };
        if l.ended {
            return;
        }
        let now = (core.now)();
        if l.token.is_none() {
            // An unadmitted link has no profile state to recover by restarting.
            if l.closing.is_none_or(|until| now >= until) {
                l.closing = Some(now + REJECT_RETRY_MS);
                if disconnect_handle(l.handle, core)
                    == sys::ERROR_CODE_UNKNOWN_CONNECTION_IDENTIFIER
                {
                    self.finish(i, core);
                }
            }
            return;
        }
        l.closing.get_or_insert_with(|| {
            now + if l.handle == INVALID {
                10_000
            } else {
                u64::from(if l.supervision == 0 {
                    32_000
                } else {
                    l.supervision
                }) + 2000
            }
        });
        if l.pairing {
            unsafe {
                sys::gap_set_bondable_mode(0);
            }
        }
        if l.handle != INVALID {
            if disconnect_handle(l.handle, core) == sys::ERROR_CODE_UNKNOWN_CONNECTION_IDENTIFIER {
                self.finish(i, core);
            }
        } else if l.started {
            if l.acknowledged {
                unsafe {
                    sys::gap_connect_cancel();
                }
            }
        } else {
            self.finish(i, core);
        }
    }
    fn finish(&mut self, i: usize, core: &Core) {
        let Some(l) = &mut self.links[i] else {
            return;
        };
        if l.ended {
            return;
        }
        if l.pairing {
            unsafe {
                sys::gap_set_bondable_mode(0);
            }
            core.pending_pair.set(false);
        }
        if core.pair_handle.get() == l.handle {
            core.pair_handle.set(INVALID);
        }
        for wait in &core.waits {
            if wait.get().handle == l.handle {
                wait.set(SecurityWait::EMPTY);
            }
        }
        l.ended = true;
        if self.direct == Some(i) {
            self.direct = None;
        }
        if l.token.is_none() {
            self.consumed = false;
        }
        self.complete(i, Err(Error::ConnectionFailed), false, core);
        self.binding(i, core);
    }
    pub(super) fn restart(&mut self, core: &Core, abandoned: bool) {
        if !self.restarting && !self.failed {
            self.restarting = true;
            self.restart_notice = true;
            self.stopping = true;
            self.stop_deadline = (core.now)() + 34_000;
            self.restart_at = (core.now)() + backoff(&mut self.restart_delay, 0);
            self.ready = false;
            self.startup_until = None;
            self.states = None;
            self.scan_and_connect = false;
            self.scanning = false;
            self.reconnect.clear();
            self.filter_repairs.clear();
            core.filter_command.set(None);
            core.filter_reply.set(None);
            core.auto_ack.set(None);
            self.consumed = false;
            self.reports.clear();
            self.rpa_read = None;
            #[cfg(feature = "classic")]
            {
                self.le_resync = false;
                self.le_requeue = false;
                self.resync_sent = false;
                self.classic.stop(core, abandoned);
            }
            unsafe {
                sys::gap_stop_scan();
                sys::gap_set_bondable_mode(0);
            }
            for i in 0..self.links.len() {
                self.close(i, core);
            }
        }
        if abandoned || self.failed {
            #[cfg(feature = "classic")]
            self.classic.stop(core, true);
            self.auto = Initiation::Idle;
            for l in self.links.iter_mut().flatten() {
                l.abandoned = true;
            }
        }
    }
    pub(super) fn failure(&mut self, error: Error, core: &Core) {
        if self.failed {
            return;
        }
        self.restart(core, error != Error::StorageFailed);
        self.failed = true;
        self.restarting = false;
        self.restart_notice = false;
        self.events.push_back(Event::Failed(error));
        core.changed.signal(());
    }
    fn publish_security(&mut self, i: usize, core: &Core) {
        let l = self.links[i].as_mut().unwrap();
        if !l.reported {
            if !l.secured || l.closing.is_some() {
                return;
            }
            let mut mtu = 23;
            if !l.mtu_started {
                if unsafe { sys::gatt_client_get_mtu(l.handle, &mut mtu) } != 0 {
                    return;
                }
                l.mtu_started = true;
                unsafe {
                    sys::gatt_client_send_mtu_negotiation(Some(gatt_callback), l.handle);
                }
            }
            if unsafe { sys::gatt_client_get_mtu(l.handle, &mut mtu) } != 0 {
                return;
            }
            l.reported = true;
            if let Some(token) = l.token {
                let max_output =
                    usize::from(mtu.saturating_sub(3)).min(cordial_core::hid::REPORT_BYTES) as u16;
                self.emit(Some(i), Event::Connected { token, max_output }, core);
            }
        }
        let l = self.links[i].as_ref().unwrap();
        let Some(token) = l.token else {
            return;
        };
        let handle = l.handle;
        let key_size = unsafe { sys::gap_encryption_key_size(handle) };
        let security = ConnectionSecurity {
            encrypted: Some(key_size != 0),
            bonded: Some(unsafe { sys::gap_bonded(handle) }),
            authenticated: (key_size != 0).then(|| unsafe { sys::gap_authenticated(handle) }),
            secure_connections: (key_size != 0)
                .then(|| unsafe { sys::gap_secure_connection(handle) }),
            key_size: (7..=16).contains(&key_size).then_some(key_size),
        };
        self.emit(
            Some(i),
            Event::Security {
                token,
                identity: l.peer,
                security,
            },
            core,
        );
    }
    pub(super) fn security(&mut self, i: usize, core: &Core) {
        let l = self.links[i].as_mut().unwrap();
        if l.ended
            || l.closing.is_some()
            || l.handle == INVALID
            || core.waits.iter().any(|w| w.get().handle == l.handle)
        {
            return;
        }
        let resolution = unsafe { sys::sm_identity_resolving_state(l.handle) };
        if resolution != sys::IRK_LOOKUP_SUCCEEDED && resolution != sys::IRK_LOOKUP_FAILED {
            return;
        }
        if l.pairing && !l.adopted {
            if l.security_requested {
                return;
            }
            let index = unsafe { sys::sm_le_device_index(l.handle) };
            // Explicit pairing replaces active native keys; committed keys stay in application storage.
            if identity(index).is_some_and(has_key) {
                unsafe {
                    sys::le_device_db_remove(index);
                }
            }
            unsafe {
                if let Some(native) = sys::hci_connection_for_handle(l.handle).as_mut()
                    && native.sm_connection.sm_engine_state == sys::SM_INITIATOR_PH4_HAS_LTK
                {
                    native.sm_connection.sm_engine_state = sys::SM_INITIATOR_CONNECTED;
                }
            }
            l.security_requested = true;
            unsafe {
                sys::sm_request_pairing(l.handle);
            }
        } else if resolution == sys::IRK_LOOKUP_FAILED {
            self.fail(i, Error::AuthenticationFailed, core);
        } else if unsafe {
            sys::gap_bonded(l.handle) && sys::gap_encryption_key_size(l.handle) >= 7
        } && !l.secured
        {
            if let Some(identity) = identity(unsafe { sys::sm_le_device_index(l.handle) }) {
                l.peer = identity;
            }
            l.secured = true;
            self.restart_delay = 0;
            self.publish_security(i, core);
        }
    }
    fn offer(&mut self, i: usize, core: &Core) {
        let l = self.links[i].as_mut().unwrap();
        if l.token.is_some() || l.attempt.is_none() || l.offered || l.closing.is_some() || l.ended {
            return;
        }
        if l.peer.random && l.peer.address[0] & 0xc0 == 0x40 {
            match unsafe { sys::sm_identity_resolving_state(l.handle) } {
                sys::IRK_LOOKUP_FAILED => {
                    self.close(i, core);
                    return;
                }
                sys::IRK_LOOKUP_SUCCEEDED => {
                    if let Some(identity) = identity(unsafe { sys::sm_le_device_index(l.handle) }) {
                        l.peer = identity;
                    } else {
                        self.close(i, core);
                        return;
                    }
                }
                _ => return,
            }
        }
        l.offered = true;
        let event = Event::Incoming {
            attempt: l.attempt.unwrap(),
            peer: l.peer,
        };
        self.emit(Some(i), event, core);
    }
    pub(super) fn tick(&mut self, core: &Core) {
        let now = (core.now)();
        if self.startup_until.is_some_and(|until| now >= until)
            || self.ready
                && matches!(core.auto_ack.get(), Some(AutoAck::Waiting(_, until)) if now >= until)
        {
            self.restart(core, true);
        }
        if self.states == Some(false) && unsafe { sys::hci_can_send_command_packet_now() } {
            let command = sys::hci_cmd_t {
                opcode: sys::HCI_OPCODE_HCI_LE_READ_SUPPORTED_STATES as u16,
                format: c"".as_ptr(),
            };
            self.states = Some(true);
            if unsafe { sys::hci_send_cmd(&command) } != 0 {
                self.states = Some(false);
            }
        }
        if self.stopping && now >= self.stop_deadline {
            self.restart(core, true);
        }
        if matches!(self.auto, Initiation::Cancelling(until) if now >= until) {
            self.auto = Initiation::Idle;
            self.restart(core, true);
        }
        #[cfg(feature = "classic")]
        self.classic_tick(core);
        self.resume(core);
        if self.ready
            && self.rpa_read.is_none()
            && !self.reports.is_empty()
            && unsafe { sys::hci_can_send_command_packet_now() }
        {
            let report = self.reports.remove(0);
            let command = sys::hci_cmd_t {
                opcode: sys::HCI_OPCODE_HCI_LE_READ_PEER_RESOLVABLE_ADDRESS as u16,
                format: c"1B".as_ptr(),
            };
            let status = unsafe {
                sys::hci_send_cmd(
                    &command,
                    i32::from(report.peer.random),
                    report.peer.address.as_ptr(),
                )
            };
            if status == 0 {
                self.rpa_read = Some(report);
            }
        }
        for wait in &core.waits {
            let w = wait.get();
            if w.handle == INVALID || now < w.until {
                continue;
            }
            // The native security engine finishes its current operation before resuming the LTK.
            unsafe {
                if let Some(native) = sys::hci_connection_for_handle(w.handle).as_mut() {
                    if native.state == sys::OPEN
                        && native.sm_connection.sm_engine_state != sys::SM_INITIATOR_CONNECTED
                    {
                        continue;
                    }
                    if native.state == sys::OPEN
                        && w.reencrypt
                        && core.pair_handle.get() != w.handle
                    {
                        native.sm_connection.sm_engine_state = sys::SM_INITIATOR_PH4_HAS_LTK;
                        sys::sm_request_pairing(w.handle);
                    }
                }
            }
            wait.set(SecurityWait::EMPTY);
        }
        for i in 0..self.links.len() {
            let Some(l) = &self.links[i] else {
                continue;
            };
            if l.ended {
                if !l.published {
                    if let Some(token) = l.token {
                        self.events.push_back(Event::Disconnected {
                            token,
                            error: l.error,
                        });
                        self.links[i].as_mut().unwrap().published = true;
                        core.changed.signal(());
                    } else {
                        self.links[i] = None;
                        self.binding(i, core);
                    }
                }
                continue;
            }
            if l.token.is_some() && l.closing.is_some_and(|until| now >= until) && !l.abandoned {
                self.links[i].as_mut().unwrap().abandoned = true;
                self.restart(core, false);
                continue;
            }
            if l.closing.is_some() {
                self.close(i, core);
                continue;
            }
            if l.token.is_none() && l.attempt.is_some() {
                if now >= l.offer_deadline {
                    self.close(i, core);
                } else {
                    self.offer(i, core);
                }
            } else {
                self.security(i, core);
                if self.links[i]
                    .as_ref()
                    .is_some_and(|l| l.secured && !l.reported && l.closing.is_none())
                {
                    self.publish_security(i, core);
                }
                if self.links[i]
                    .as_ref()
                    .is_some_and(|l| l.secured && l.reported)
                {
                    self.flush_input(i, core);
                }
                self.drive_gatt(i, core);
            }
        }
        if self.restart_notice {
            self.events
                .push_back(Event::Restarting(Error::RadioUnavailable));
            self.restart_notice = false;
            core.changed.signal(());
        }
        if self.stopping
            && matches!(self.auto, Initiation::Idle)
            && self.links.iter().flatten().all(|l| l.ended || l.abandoned)
            && self.classic_drained()
        {
            // Drain with HCI working: its halting path can stall on a pending initiator at the list head.
            self.stopping = false;
            unsafe {
                sys::hci_power_control(sys::HCI_POWER_OFF);
            }
        }
        if unsafe { sys::hci_get_state() } == sys::HCI_STATE_OFF {
            #[cfg(feature = "classic")]
            self.classic_retire(core);
            for i in 0..self.links.len() {
                if self.links[i]
                    .as_ref()
                    .is_some_and(|l| l.abandoned && !l.ended)
                {
                    self.finish(i, core);
                }
            }
            if self.restarting && now >= self.restart_at && !self.stopping {
                let _ = self.start(core);
            }
        }
    }
    fn classic_drained(&self) -> bool {
        #[cfg(feature = "classic")]
        {
            self.classic
                .links
                .iter()
                .flatten()
                .all(|l| l.ended || l.abandoned)
        }
        #[cfg(not(feature = "classic"))]
        {
            true
        }
    }
    fn resume(&mut self, core: &Core) {
        #[cfg(feature = "classic")]
        self.begin_classic(core);
        let exclusive = self.classic_exclusive();
        let can_auto = !exclusive
            && self.can_begin_le()
            && self.links.iter().flatten().count() < BLE_CONNECTIONS;
        let unadmitted = self
            .links
            .iter()
            .flatten()
            .any(|l| l.token.is_none() && !l.ended);
        let allow_repair = can_auto
            && !unadmitted
            && self.direct.is_none()
            && (!self.scanning || self.scan_and_connect)
            && !self.consumed;
        let now = (core.now)();
        let pause = exclusive
            || !self.ready
            || (self.scanning && !self.scan_and_connect)
            || self.direct.is_some()
            || self.dirty
            || self.reconnect.is_empty()
            || self.filter_repair_due(now, allow_repair)
            || self.consumed;
        if !matches!(self.auto, Initiation::Idle) {
            if self.ready && self.scanning && self.scan_and_connect {
                unsafe {
                    sys::gap_start_scan();
                }
            }
            // Cancelling before Command Status can consume a queued request without a GAP completion.
            if pause && matches!(self.auto, Initiation::Active) {
                self.auto = Initiation::Cancelling(now + HCI_TIMEOUT_MS);
                unsafe {
                    sys::gap_connect_cancel();
                }
            }
            return;
        }
        if !self.ready {
            return;
        }
        let repair_pending = self.repair_filter(core, now, allow_repair);
        if unadmitted {
            return;
        }
        if let Some(i) = self.direct {
            if !self.can_begin_le() {
                return;
            }
            let l = self.links[i].as_mut().unwrap();
            if self.scanning && self.scan_and_connect {
                unsafe {
                    sys::gap_start_scan();
                }
            } else {
                unsafe {
                    sys::gap_stop_scan();
                }
            }
            if l.started || l.closing.is_some() {
                return;
            }
            l.started = true;
            core.pending_pair.set(l.pairing);
            let status = unsafe {
                sys::gap_connect(l.peer.address.as_ptr(), u8::from(l.peer.random).into())
            };
            if status != 0 {
                self.links[i].as_mut().unwrap().started = false;
                self.fail(i, Error::ConnectionFailed, core);
            }
            return;
        }
        if self.scanning {
            unsafe {
                sys::gap_start_scan();
            }
            if !self.scan_and_connect {
                return;
            }
        }
        if !can_auto || self.reconnect.is_empty() || self.consumed {
            return;
        }
        if repair_pending || now < self.retry_at {
            return;
        }
        if !self.scanning {
            unsafe {
                sys::gap_stop_scan();
            }
        }
        if self.dirty {
            if unsafe { sys::gap_whitelist_clear() } != 0 {
                self.restart(core, false);
                return;
            }
            self.dirty = false;
        }
        let mut has_target = false;
        for peer in &self.reconnect {
            if self.repairing_filter(*peer) {
                continue;
            }
            has_target = true;
            let status = unsafe {
                sys::gap_whitelist_add(u8::from(peer.random).into(), peer.address.as_ptr())
            };
            if u32::from(status) == sys::BTSTACK_MEMORY_ALLOC_FAILED {
                return;
            }
            if status != 0 && u32::from(status) != sys::ERROR_CODE_COMMAND_DISALLOWED {
                self.restart(core, false);
                return;
            }
        }
        if !has_target {
            return;
        }
        if unsafe { sys::gap_connect_with_whitelist() } != 0 {
            self.restart(core, false);
            return;
        }
        self.auto = Initiation::Queued;
    }
    fn classic_exclusive(&self) -> bool {
        #[cfg(feature = "classic")]
        {
            self.serialize_initiation && self.classic.direct.is_some()
        }
        #[cfg(not(feature = "classic"))]
        {
            false
        }
    }
    fn can_begin_le(&self) -> bool {
        #[cfg(feature = "classic")]
        {
            !self.classic.unacknowledged()
                && !(self.serialize_initiation && self.classic.page_outstanding())
        }
        #[cfg(not(feature = "classic"))]
        {
            true
        }
    }
    fn readiness(&mut self, concurrent: bool, core: &Core) {
        self.states = None;
        self.startup_until = None;
        if self.stopping || self.failed {
            return;
        }
        self.ready = true;
        self.scan_and_connect = concurrent;
        self.events.push_back(Event::Ready);
        core.changed.signal(());
    }
    pub(super) fn hci(&mut self, p: &[u8], core: &Core) {
        if p.len() < 2 {
            return;
        }
        #[cfg(feature = "classic")]
        self.classic_hci(p, core);
        match u32::from(p[0]) {
            sys::BTSTACK_EVENT_STATE if p.len() >= 3 => {
                if p[2] == sys::HCI_STATE_WORKING as u8 && !self.stopping && !self.failed {
                    self.states = Some(false);
                    self.scan_and_connect = false;
                    self.reports.clear();
                    self.rpa_read = None;
                    unsafe {
                        sys::gap_load_resolving_list_from_le_device_db();
                    }
                }
            }
            sys::GAP_EVENT_ADVERTISING_REPORT if p.len() >= 12 && self.scanning => {
                self.advertisement(p, core)
            }
            sys::HCI_EVENT_COMMAND_COMPLETE if p.len() >= 6 => {
                let opcode = word(p, 3) as sys::hci_opcode_t;
                if self.states == Some(true)
                    && opcode == sys::HCI_OPCODE_HCI_LE_READ_SUPPORTED_STATES
                {
                    // Supported States bit 23 permits active scanning while initiating.
                    self.readiness(p.len() >= 14 && p[5] == 0 && p[8] & 0x80 != 0, core);
                }
                if opcode == sys::HCI_OPCODE_HCI_LE_READ_PEER_RESOLVABLE_ADDRESS
                    && let Some(report) = self.rpa_read.take()
                    && self.ready
                    && self.scanning
                    && report.scan == self.scan
                    && p.len() >= 12
                    && p[5] == 0
                {
                    let mut address: [u8; 6] = p[6..12].try_into().unwrap();
                    address.reverse();
                    // Zero means no known RPA. An identity is never a direct connection offer.
                    if address[0] & 0xc0 == 0x40 {
                        self.found(report, peer(address, true), core);
                    }
                }
            }
            sys::HCI_EVENT_COMMAND_STATUS if p.len() >= 6 => {
                let opcode = word(p, 4) as sys::hci_opcode_t;
                let code = p[2];
                if self.states == Some(true)
                    && opcode == sys::HCI_OPCODE_HCI_LE_READ_SUPPORTED_STATES
                    && code != 0
                {
                    self.readiness(false, core);
                }
                if !matches!(
                    opcode,
                    sys::HCI_OPCODE_HCI_LE_CREATE_CONNECTION
                        | sys::HCI_OPCODE_HCI_LE_EXTENDED_CREATE_CONNECTION
                ) {
                    return;
                }
                if !matches!(self.auto, Initiation::Idle) {
                    if code == 0 {
                        self.auto = Initiation::Active;
                    } else {
                        self.auto = Initiation::Idle;
                        #[cfg(feature = "classic")]
                        if !self.serialize_initiation
                            && self.classic.page_outstanding()
                            && classic::concurrency_refused(code)
                        {
                            self.serialize_initiation = true;
                            return;
                        }
                        self.retry_at = (core.now)()
                            + if u32::from(code) == sys::ERROR_CODE_CONNECTION_LIMIT_EXCEEDED {
                                3000
                            } else {
                                backoff(&mut self.retry_delay, 250)
                            };
                    }
                } else if let Some(i) = self.direct {
                    let l = self.links[i].as_mut().unwrap();
                    if !l.started {
                        return;
                    }
                    if code == 0 {
                        l.acknowledged = true;
                    } else {
                        #[cfg(feature = "classic")]
                        if !self.serialize_initiation
                            && l.closing.is_none()
                            && self.classic.page_outstanding()
                            && classic::concurrency_refused(code)
                        {
                            self.serialize_initiation = true;
                            l.started = false;
                            return;
                        }
                        l.error = Some(
                            if u32::from(code) == sys::ERROR_CODE_CONNECTION_LIMIT_EXCEEDED {
                                Error::Capacity
                            } else {
                                Error::ConnectionFailed
                            },
                        );
                        self.finish(i, core);
                    }
                }
            }
            sys::HCI_EVENT_DISCONNECTION_COMPLETE if p.len() >= 6 && p[2] == 0 => {
                let handle = word(p, 3);
                self.retry_at = 0;
                self.consumed = false;
                if let Some(i) = self.handle_slot(handle) {
                    self.finish(i, core);
                }
            }
            sys::HCI_EVENT_LE_META if p.len() >= 4 => {
                let subevent = u32::from(p[2]);
                if subevent == sys::HCI_SUBEVENT_LE_CONNECTION_UPDATE_COMPLETE
                    && p.len() >= 12
                    && p[3] == 0
                    && let Some(i) = self.handle_slot(word(p, 4))
                {
                    self.links[i].as_mut().unwrap().supervision = u32::from(word(p, 10)) * 10;
                }
                if matches!(
                    subevent,
                    sys::HCI_SUBEVENT_LE_CONNECTION_COMPLETE
                        | sys::HCI_SUBEVENT_LE_ENHANCED_CONNECTION_COMPLETE_V1
                        | sys::HCI_SUBEVENT_LE_ENHANCED_CONNECTION_COMPLETE_V2
                ) && u32::from(p[3]) == sys::ERROR_CODE_UNKNOWN_CONNECTION_IDENTIFIER
                    && !matches!(self.auto, Initiation::Idle)
                {
                    // Privacy-list updates hide the GAP cancel event. A new status acknowledges the restarted Create.
                    if !matches!(self.auto, Initiation::Cancelling(_)) {
                        self.auto = Initiation::Queued;
                    }
                }
            }
            sys::HCI_EVENT_META_GAP
                if p.len() >= 36 && u32::from(p[2]) == sys::GAP_SUBEVENT_LE_CONNECTION_COMPLETE =>
            {
                self.connection(p, core)
            }
            sys::HCI_EVENT_ENCRYPTION_CHANGE
            | sys::HCI_EVENT_ENCRYPTION_CHANGE_V2
            | sys::HCI_EVENT_ENCRYPTION_KEY_REFRESH_COMPLETE
                if p.len() >= 5 =>
            {
                if let Some(i) = self.handle_slot(word(p, 3))
                    && self.links[i].as_ref().unwrap().secured
                    && self.links[i].as_ref().unwrap().closing.is_none()
                {
                    self.publish_security(i, core);
                }
            }
            sys::GAP_EVENT_SECURITY_LEVEL if p.len() >= 6 => {
                if let Some(i) = self.handle_slot(word(p, 2))
                    && self.links[i].as_ref().unwrap().secured
                {
                    self.publish_security(i, core);
                }
            }
            _ => {}
        }
    }
    fn connection(&mut self, p: &[u8], core: &Core) {
        let status = unsafe { sys::gap_subevent_le_connection_complete_get_status(p.as_ptr()) };
        let handle =
            unsafe { sys::gap_subevent_le_connection_complete_get_connection_handle(p.as_ptr()) };
        let incoming = !matches!(self.auto, Initiation::Idle);
        if incoming {
            self.auto = Initiation::Idle;
        }
        #[cfg(feature = "classic")]
        {
            if !incoming
                && self.le_requeue
                && u32::from(status) == sys::ERROR_CODE_UNKNOWN_CONNECTION_IDENTIFIER
                && let Some(i) = self.direct
                && let Some(l) = &mut self.links[i]
                && l.started
                && l.closing.is_none()
            {
                self.le_requeue = false;
                l.started = false;
                l.acknowledged = false;
                return;
            }
            self.le_requeue = false;
        }
        let direct = if incoming { None } else { self.direct.take() };
        if status != 0 {
            if let Some(i) = direct {
                if self.links[i].as_ref().unwrap().closing.is_none() {
                    self.links[i].as_mut().unwrap().error = Some(Error::ConnectionFailed);
                }
                self.finish(i, core);
            }
            if u32::from(status) != sys::ERROR_CODE_UNKNOWN_CONNECTION_IDENTIFIER
                && (incoming || direct.is_some())
            {
                // A non-cancel completion leaves native initiation state occupied until power cycling.
                self.restart(core, false);
            }
            return;
        }
        let master = unsafe { sys::gap_subevent_le_connection_complete_get_role(p.as_ptr()) }
            == sys::HCI_ROLE_MASTER as u8;
        if !master {
            if let Some(i) = direct {
                self.links[i].as_mut().unwrap().error = Some(Error::ConnectionFailed);
                self.finish(i, core);
            }
            disconnect_handle(handle, core);
            return;
        }
        let slot = if incoming && self.ready && master {
            self.retry_delay = 0;
            let slot = self.links.iter().position(Option::is_none);
            if let Some(i) = slot {
                self.consumed = true;
                let attempt = self.next_attempt.wrapping_add(1).max(1);
                let mut address = [0; 6];
                unsafe {
                    sys::gap_subevent_le_connection_complete_get_peer_address(
                        p.as_ptr(),
                        address.as_mut_ptr(),
                    );
                }
                let random = unsafe {
                    sys::gap_subevent_le_connection_complete_get_peer_address_type(p.as_ptr())
                } & 1
                    != 0;
                self.next_attempt = attempt;
                let mut link = Link::new(None, peer(address, random), false);
                link.attempt = Some(attempt);
                link.offer_deadline = (core.now)() + 5000;
                self.links[i] = Some(link);
                Some(i)
            } else {
                None
            }
        } else {
            direct.filter(|_| master)
        };
        let Some(i) = slot else {
            disconnect_handle(handle, core);
            return;
        };
        let l = self.links[i].as_mut().unwrap();
        l.handle = handle;
        l.supervision = u32::from(unsafe {
            sys::gap_subevent_le_connection_complete_get_supervision_timeout(p.as_ptr())
        }) * 10;
        let closing = l.closing.is_some();
        if closing {
            l.closing = Some((core.now)() + u64::from(l.supervision) + 2000);
        }
        self.binding(i, core);
        if closing {
            self.close(i, core);
        } else if incoming {
            self.offer(i, core);
        } else {
            core.pending_pair.set(false);
            self.security(i, core);
        }
    }
    fn advertisement(&mut self, p: &[u8], core: &Core) {
        let length = usize::from(p[11]);
        if length > p.len() - 12 {
            return;
        }
        let mut appearance = 0;
        let mut name: &[u8] = &[];
        let mut complete_name = false;
        let mut data = &p[12..12 + length];
        while let Some((&size, rest)) = data.split_first() {
            let size = usize::from(size);
            if size == 0 || size > rest.len() {
                break;
            }
            let field = &rest[..size];
            match field[0] {
                0x19 if size == 3 => appearance = word(field, 1),
                0x09 => {
                    name = &field[1..];
                    complete_name = true;
                }
                0x08 if !complete_name => name = &field[1..],
                _ => {}
            }
            data = &rest[size..];
        }
        let kind = p[3];
        let mut address: [u8; 6] = p[4..10].try_into().unwrap();
        address.reverse();
        let peer = peer(address, kind & 1 != 0);
        let report = Advertisement {
            peer,
            scan: self.scan,
            connectable: p[2] <= 1,
            rssi: i16::from(p[10] as i8),
            appearance,
            name: display_name(name).unwrap_or_default(),
        };
        if kind <= 1 {
            self.found(report, peer, core);
        } else if kind <= 3 {
            self.emit(
                None,
                Event::Found {
                    scan: self.scan,
                    address: None,
                    peer,
                    connectable: report.connectable,
                    kind: cordial_core::bluetooth::discovery_kind(Transport::Ble, 0),
                    name: "".into(),
                    rssi: report.rssi,
                },
                core,
            );
            let existing = self
                .rpa_read
                .as_mut()
                .filter(|r| r.peer == peer && r.scan == self.scan)
                .or_else(|| self.reports.iter_mut().find(|r| r.peer == peer));
            if let Some(existing) = existing {
                existing.rssi = report.rssi;
                existing.connectable = report.connectable;
                if !report.name.is_empty() {
                    existing.name = report.name;
                }
                if report.appearance != 0 {
                    existing.appearance = report.appearance;
                }
            } else if self.reports.len() < BLE_DEVICES + 1 {
                self.reports.push(report);
            }
        }
    }
    fn found(&mut self, report: Advertisement, address: Peer, core: &Core) {
        self.emit(
            None,
            Event::Found {
                scan: report.scan,
                address: Some(address),
                peer: report.peer,
                connectable: report.connectable,
                kind: cordial_core::bluetooth::discovery_kind(
                    Transport::Ble,
                    u32::from(report.appearance),
                ),
                name: report.name,
                rssi: report.rssi,
            },
            core,
        );
    }
    pub(super) fn sm(&mut self, p: &[u8], core: &Core) {
        if p.len() < 4 {
            return;
        }
        let handle = word(p, 2);
        let Some(i) = self.handle_slot(handle) else {
            return;
        };
        let event = u32::from(p[0]);
        let l = self.links[i].as_ref().unwrap();
        let pair = l.pairing && !l.adopted && l.closing.is_none();
        match event {
            sys::SM_EVENT_IDENTITY_CREATED
                if p.len() >= 20 && l.pairing && !l.adopted && l.security_requested =>
            {
                let mut address = [0; 6];
                unsafe {
                    sys::sm_event_identity_created_get_identity_address(
                        p.as_ptr(),
                        address.as_mut_ptr(),
                    );
                }
                let random =
                    unsafe { sys::sm_event_identity_created_get_identity_addr_type(p.as_ptr()) }
                        != 0;
                self.links[i].as_mut().unwrap().peer = peer(address, random);
            }
            sys::SM_EVENT_IDENTITY_RESOLVING_SUCCEEDED
            | sys::SM_EVENT_IDENTITY_RESOLVING_FAILED
            | sys::SM_EVENT_SECURITY_REQUEST => {
                if l.token.is_some() {
                    self.security(i, core);
                } else {
                    self.offer(i, core);
                }
            }
            sys::SM_EVENT_PAIRING_STARTED if !pair => {
                unsafe {
                    sys::sm_bonding_decline(handle);
                }
                if l.token.is_some() {
                    self.fail(i, Error::AuthenticationFailed, core);
                } else {
                    self.links[i].as_mut().unwrap().error = Some(Error::AuthenticationFailed);
                }
            }
            sys::SM_EVENT_JUST_WORKS_REQUEST => {
                if pair {
                    unsafe {
                        sys::sm_just_works_confirm(handle);
                    }
                } else {
                    unsafe {
                        sys::sm_bonding_decline(handle);
                    }
                    if l.token.is_some() {
                        self.fail(i, Error::AuthenticationFailed, core);
                    } else {
                        self.links[i].as_mut().unwrap().error = Some(Error::AuthenticationFailed);
                    }
                }
            }
            sys::SM_EVENT_PASSKEY_INPUT_NUMBER
            | sys::SM_EVENT_PASSKEY_DISPLAY_NUMBER
            | sys::SM_EVENT_NUMERIC_COMPARISON_REQUEST => {
                if !pair {
                    unsafe {
                        sys::sm_bonding_decline(handle);
                    }
                    return;
                }
                let method = match event {
                    sys::SM_EVENT_PASSKEY_INPUT_NUMBER => PromptMethod::EnterPasskey,
                    sys::SM_EVENT_PASSKEY_DISPLAY_NUMBER => PromptMethod::DisplayPasskey,
                    _ => PromptMethod::ConfirmPasskey,
                };
                let value = if method == PromptMethod::EnterPasskey {
                    None
                } else {
                    if p.len() < 16 {
                        return;
                    }
                    let number = unsafe {
                        if method == PromptMethod::DisplayPasskey {
                            sys::sm_event_passkey_display_number_get_passkey(p.as_ptr())
                        } else {
                            sys::sm_event_numeric_comparison_request_get_passkey(p.as_ptr())
                        }
                    };
                    match prompt_number(number) {
                        Ok(value) => Some(value),
                        Err(error) => {
                            self.fail(i, error, core);
                            return;
                        }
                    }
                };
                let l = self.links[i].as_mut().unwrap();
                l.prompt = Some(method);
                if let Some(token) = l.token {
                    self.emit(
                        Some(i),
                        Event::Prompt {
                            token,
                            method,
                            value,
                        },
                        core,
                    );
                }
            }
            sys::SM_EVENT_PAIRING_COMPLETE if p.len() >= 14 => {
                let status = unsafe { sys::sm_event_pairing_complete_get_status(p.as_ptr()) };
                if status != 0 {
                    self.fail(i, security_error(status), core);
                    return;
                }
                if !l.pairing || l.adopted || !l.security_requested {
                    self.fail(i, Error::AuthenticationFailed, core);
                    return;
                }
                let Some(identity) = identity(unsafe { sys::sm_le_device_index(handle) }) else {
                    self.fail(i, Error::StorageFailed, core);
                    return;
                };
                self.links[i].as_mut().unwrap().peer = identity;
                unsafe {
                    sys::gap_load_resolving_list_from_le_device_db();
                }
                if !pair
                    || !has_key(identity)
                    || unsafe { sys::gap_encryption_key_size(handle) } < 7
                {
                    self.fail(i, Error::AuthenticationFailed, core);
                    return;
                }
                self.links[i].as_mut().unwrap().secured = true;
                self.restart_delay = 0;
                self.publish_security(i, core);
            }
            sys::SM_EVENT_REENCRYPTION_COMPLETE if p.len() >= 12 && l.closing.is_none() => {
                let status = unsafe { sys::sm_event_reencryption_complete_get_status(p.as_ptr()) };
                let error = if status != 0 {
                    Some(security_error(status))
                } else if pair || unsafe { sys::gap_encryption_key_size(handle) } < 7 {
                    Some(Error::AuthenticationFailed)
                } else {
                    None
                };
                if let Some(error) = error {
                    if l.token.is_some() {
                        self.fail(i, error, core);
                    } else {
                        self.links[i].as_mut().unwrap().error = Some(error);
                    }
                } else if l.token.is_some() {
                    if let Some(identity) = identity(unsafe { sys::sm_le_device_index(handle) }) {
                        self.links[i].as_mut().unwrap().peer = identity;
                    }
                    self.links[i].as_mut().unwrap().secured = true;
                    self.restart_delay = 0;
                    self.publish_security(i, core);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
pub(super) mod tests;
