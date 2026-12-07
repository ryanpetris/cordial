use super::*;
use alloc::vec;
use cordial_core::{
    bluetooth::{Descriptor, Event as AppEvent, InputReport, Layout, ReportMap, ReportType},
    devices::{ACTIVE_CONNECTIONS, CLASSIC_CONNECTIONS},
    link::{LinkId, ServiceId, WriteId},
};

const QUEUE: usize = 8;
const DESCRIPTOR_BYTES: usize = cordial_core::hid::DESCRIPTOR_BYTES;

pub(super) struct Classic {
    pub(super) links: [Option<Connection>; CLASSIC_CONNECTIONS + 1],
    pub(super) events: VecDeque<AppEvent>,
    pub(super) enabled: bool,
    scanning: bool,
    inquiry: bool,
    pub(super) direct: Option<usize>,
    page_live: Option<[u8; 6]>,
    page_cancel: bool,
    pin: [u8; 17],
    pin_pending: bool,
}
pub(super) struct Connection {
    pub(super) id: Option<LinkId>,
    pub(super) peer: Peer,
    attempt: Option<u32>,
    pub(super) cid: u16,
    handle: u16,
    pub(super) pairing: bool,
    pub(super) adopted: bool,
    bonded: bool,
    authenticated: bool,
    profile: bool,
    ready: bool,
    pub(super) started: bool,
    pub(super) acknowledged: bool,
    pub(super) closing: Option<u64>,
    pub(super) ended: bool,
    published: bool,
    pub(super) abandoned: bool,
    error: Option<Error>,
    deadline: u64,
    supervision: u32,
    remote_io: u8,
    prompt: Option<PromptMethod>,
    security_pending: bool,
    numbered: bool,
    sdp: bool,
    cached: Option<Layout>,
    layout: Option<Layout>,
    descriptors: Vec<Descriptor>,
    early: VecDeque<u8>,
    operation: Option<Control>,
    read_abandoned: bool,
}
struct Control {
    id: WriteId,
    kind: ReportType,
    report: Option<u8>,
    bytes: Box<[u8]>,
    read: Option<u64>,
}
impl Classic {
    pub(super) fn new() -> Self {
        Self {
            links: core::array::from_fn(|_| None),
            events: VecDeque::with_capacity(QUEUE),
            enabled: false,
            scanning: false,
            inquiry: false,
            direct: None,
            page_live: None,
            page_cancel: false,
            pin: [0; 17],
            pin_pending: false,
        }
    }
    pub(super) fn slot(&self, id: LinkId) -> Result<usize, Error> {
        self.links
            .iter()
            .position(|l| l.as_ref().is_some_and(|l| l.id == Some(id)))
            .ok_or(Error::NotConnected)
    }
    fn by_peer(&self, peer: Peer) -> Option<usize> {
        self.links
            .iter()
            .position(|l| l.as_ref().is_some_and(|l| l.peer == peer))
    }
    fn by_handle(&self, handle: u16) -> Option<usize> {
        self.links
            .iter()
            .position(|l| l.as_ref().is_some_and(|l| l.handle == handle && !l.ended))
    }
    pub(super) fn page_outstanding(&self) -> bool {
        self.direct
            .is_some_and(|i| self.links[i].as_ref().is_some_and(|l| l.started))
    }
    pub(super) fn unacknowledged(&self) -> bool {
        self.direct.is_some_and(|i| {
            self.links[i]
                .as_ref()
                .is_some_and(|l| l.started && !l.acknowledged)
        })
    }
    pub(super) fn pairing(&self) -> bool {
        self.links.iter().flatten().any(|l| l.pairing && !l.adopted)
    }
    fn count(&self) -> usize {
        self.links
            .iter()
            .flatten()
            .filter(|l| l.id.is_some() && !l.pairing)
            .count()
    }
    // Unowned ACLs reserve normal capacity until admission or physical teardown.
    fn pending(&self, peer: Peer) -> usize {
        let mut count = 0;
        unsafe {
            let mut it = core::mem::zeroed::<sys::btstack_linked_list_iterator_t>();
            sys::hci_connections_get_iterator(&mut it);
            while sys::btstack_linked_list_iterator_has_next(&mut it) {
                let c = &*sys::btstack_linked_list_iterator_next(&mut it)
                    .cast::<sys::hci_connection_t>();
                if c.address_type != sys::BD_ADDR_TYPE_ACL {
                    continue;
                }
                let pending = classic_peer(c.address);
                if pending != peer
                    && !self
                        .links
                        .iter()
                        .flatten()
                        .any(|l| l.peer == pending && l.id.is_some())
                {
                    count += 1;
                }
            }
        }
        count
    }
    pub(super) fn pop(&mut self) -> Option<AppEvent> {
        let event = self.events.pop_front()?;
        if let AppEvent::Disconnected { link, .. } = &event
            && let Ok(i) = self.slot(*link)
        {
            self.links[i] = None;
        }
        Some(event)
    }
    fn emit(&mut self, event: AppEvent, core: &Core) -> bool {
        if self.events.len() >= QUEUE {
            return false;
        }
        self.events.push_back(event);
        core.changed.signal(());
        true
    }
    fn event(&mut self, i: usize, event: AppEvent, core: &Core) {
        if !self.emit(event, core) {
            self.fail(i, Error::InputOverflow, core);
        }
    }
    pub(super) fn connect(
        &mut self,
        id: LinkId,
        peer: Peer,
        pairing: bool,
        layout: Option<&Layout>,
        core: &Core,
    ) -> Result<(), Error> {
        if !self.enabled {
            return Err(Error::UnsupportedTransport);
        }
        if peer.random || peer.transport != Transport::Classic {
            return Err(Error::InvalidArgs);
        }
        if self.direct.is_some() || self.by_peer(peer).is_some() || self.slot(id).is_ok() {
            return Err(Error::Busy);
        }
        if has_key(peer) == pairing {
            return Err(Error::AuthenticationFailed);
        }
        if pairing && bonds()?.len() >= crate::bond_db::capacity(1) {
            return Err(Error::Capacity);
        }
        let i = self.allocate(Some(id), peer, pairing, layout, core)?;
        self.direct = Some(i);
        if pairing {
            unsafe {
                sys::gap_set_bondable_mode(1);
            }
        }
        Ok(())
    }
    fn allocate(
        &mut self,
        id: Option<LinkId>,
        peer: Peer,
        pairing: bool,
        layout: Option<&Layout>,
        core: &Core,
    ) -> Result<usize, Error> {
        if id.is_some_and(|id| id.generation == 0 || usize::from(id.slot) >= ACTIVE_CONNECTIONS) {
            return Err(Error::InvalidArgs);
        }
        if pairing && self.links.iter().flatten().any(|l| l.pairing) {
            return Err(Error::Capacity);
        }
        if self.count() + self.pending(peer) >= CLASSIC_CONNECTIONS + usize::from(pairing) {
            return Err(Error::Capacity);
        }
        let i = self
            .links
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        let mut cached = None;
        let mut descriptors = Vec::new();
        let mut numbered = false;
        if let Some(l) = layout.filter(|l| !pairing && l.valid(Transport::Classic)) {
            let data = &l.maps[0].0;
            match Descriptor::from_slice(ServiceId(0), data) {
                Ok(descriptor) => {
                    let mut saved = saved_layout(data)?;
                    saved.hash = l.hash;
                    cached = Some(saved);
                    descriptors = one(descriptor)?;
                    numbered = self::numbered(data);
                }
                Err(Error::UnsupportedHid) => {}
                Err(error) => return Err(error),
            }
        }
        self.links[i] = Some(Connection {
            id,
            peer,
            attempt: None,
            cid: 0,
            handle: INVALID,
            pairing,
            adopted: !pairing,
            bonded: false,
            authenticated: false,
            profile: false,
            ready: false,
            started: false,
            acknowledged: false,
            closing: None,
            ended: false,
            published: false,
            abandoned: false,
            error: None,
            deadline: (core.now)() + if pairing { 180_000 } else { 30_000 },
            supervision: 0,
            remote_io: sys::SSP_IO_CAPABILITY_UNKNOWN as u8,
            prompt: None,
            security_pending: false,
            numbered,
            sdp: false,
            cached,
            layout: None,
            descriptors,
            early: VecDeque::new(),
            operation: None,
            read_abandoned: false,
        });
        Ok(i)
    }
    pub(super) fn incoming(
        &mut self,
        attempt: u32,
        accept: Option<LinkId>,
        layout: Option<&Layout>,
        core: &Core,
    ) -> Result<(), Error> {
        let i = self
            .links
            .iter()
            .position(|l| {
                l.as_ref().is_some_and(|l| {
                    l.attempt == Some(attempt) && l.id.is_none() && l.closing.is_none()
                })
            })
            .ok_or(Error::ConnectionFailed)?;
        let old = self.links[i].take().unwrap();
        let Some(id) = accept.filter(|_| self.enabled && has_key(old.peer)) else {
            unsafe {
                sys::hid_host_decline_connection(old.cid);
                sys::gap_disconnect(old.handle);
            }
            return if accept.is_none() {
                Ok(())
            } else {
                Err(Error::ConnectionFailed)
            };
        };
        let allocated = self.allocate(Some(id), old.peer, false, layout, core);
        let j = match allocated {
            Ok(j) => j,
            Err(error) => {
                unsafe {
                    sys::hid_host_decline_connection(old.cid);
                    sys::gap_disconnect(old.handle);
                }
                return Err(error);
            }
        };
        let l = self.links[j].as_mut().unwrap();
        l.cid = old.cid;
        l.handle = old.handle;
        l.supervision = old.supervision;
        if unsafe { sys::hid_host_accept_connection(l.cid, sys::HID_PROTOCOL_MODE_REPORT) } != 0 {
            self.fail(j, Error::ConnectionFailed, core);
            return Err(Error::ConnectionFailed);
        }
        Ok(())
    }
    pub(super) fn close(&mut self, i: usize, core: &Core) {
        let Some(l) = &mut self.links[i] else {
            return;
        };
        if l.ended {
            return;
        }
        l.closing.get_or_insert_with(|| {
            (core.now)()
                + if l.handle == INVALID {
                    10_000
                } else {
                    u64::from(if l.supervision == 0 {
                        20_000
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
        if l.id.is_none() {
            unsafe {
                sys::hid_host_decline_connection(l.cid);
            }
        }
        if l.handle != INVALID {
            if unsafe { sys::gap_disconnect(l.handle) }
                == sys::ERROR_CODE_UNKNOWN_CONNECTION_IDENTIFIER as u8
            {
                self.finish(i, core);
            }
        } else if l.cid != 0 {
            // The HID host cannot cancel a page. Wait for its command acknowledgement before cancelling it at HCI.
            if self.direct == Some(i) && l.started {
                self.page_cancel = true;
            }
            unsafe {
                sys::hid_host_disconnect(l.cid);
            }
        } else {
            self.finish(i, core);
        }
    }
    fn clear_pin(&mut self, core: &Core) {
        if core.pin_copied.replace(false) {
            self.pin_pending = false;
        }
        if !self.pin_pending {
            self.pin.fill(0);
        }
    }
    fn finish(&mut self, i: usize, core: &Core) {
        self.clear_pin(core);
        let l = self.links[i].as_mut().unwrap();
        if l.ended {
            return;
        }
        l.ended = true;
        l.closing.get_or_insert(0);
        l.early.clear();
        if self.direct == Some(i) {
            self.direct = None;
        }
        if l.pairing {
            unsafe {
                sys::gap_set_bondable_mode(0);
            }
            // Explicit pairing rejects saved peers before opening, so only this attempt owns its new key.
            if !l.adopted && forget(l.peer).is_err() {
                l.error = Some(Error::StorageFailed);
            }
        }
    }
    pub(super) fn fail(&mut self, i: usize, error: Error, core: &Core) {
        if let Some(l) = &mut self.links[i]
            && !l.ended
        {
            l.error = Some(error);
            self.close(i, core);
        }
    }
    pub(super) fn stop(&mut self, core: &Core, abandoned: bool) {
        self.scanning = false;
        if self.inquiry {
            unsafe {
                sys::gap_inquiry_stop();
            }
            self.inquiry = false;
        }
        self.page_cancel = false;
        self.page_live = None;
        for i in 0..self.links.len() {
            self.close(i, core);
            if abandoned && let Some(l) = &mut self.links[i] {
                l.abandoned = true;
            }
        }
    }
    pub(super) fn set_enabled(&mut self, enabled: bool, core: &Core) {
        self.enabled = enabled;
        unsafe {
            sys::gap_connectable_control(u8::from(enabled));
        }
        if !enabled {
            self.scan(false);
            for i in 0..self.links.len() {
                self.close(i, core);
            }
        }
    }
    pub(super) fn scan(&mut self, enabled: bool) {
        if !enabled && self.inquiry {
            unsafe {
                sys::gap_inquiry_stop();
            }
            self.inquiry = false;
        }
        self.scanning = enabled;
    }
    fn security(&mut self, i: usize, core: &Core) {
        let l = self.links[i].as_ref().unwrap();
        let Some(link) = l.id else {
            return;
        };
        let handle = l.handle;
        let key_size = unsafe { sys::gap_encryption_key_size(handle) };
        let valid = unsafe { sys::gap_get_connection_type(handle) } != sys::GAP_CONNECTION_INVALID;
        // Classic Encryption Change v1 precedes the key-size query; zero is still unknown.
        let security = ConnectionSecurity {
            encrypted: (valid && key_size != 0).then_some(true),
            authenticated: (valid && key_size != 0)
                .then(|| unsafe { sys::gap_authenticated(handle) }),
            secure_connections: (valid && key_size != 0)
                .then(|| unsafe { sys::gap_secure_connection(handle) }),
            bonded: valid.then(|| unsafe { sys::gap_bonded(handle) }),
            key_size: (7..=16).contains(&key_size).then_some(key_size),
        };
        let accepted =
            self.events.len() < QUEUE - 1 && self.emit(AppEvent::Security { link, security }, core);
        self.links[i].as_mut().unwrap().security_pending = !accepted;
    }
    fn ready(&mut self, i: usize, core: &Core) {
        let l = self.links[i].as_ref().unwrap();
        if l.ready || l.closing.is_some() || !l.authenticated || !l.profile || !l.adopted {
            return;
        }
        self.security(i, core);
        let l = self.links[i].as_mut().unwrap();
        l.ready = true;
        l.deadline = 0;
        let event = AppEvent::Connected {
            link: l.id.unwrap(),
            descriptors: core::mem::take(&mut l.descriptors),
            max_output: 512,
            layout: l.layout.take(),
        };
        self.event(i, event, core);
        self.flush(i, core);
    }
    fn bonded(&mut self, i: usize, core: &Core) {
        let l = self.links[i].as_mut().unwrap();
        if !l.pairing || l.bonded || l.closing.is_some() {
            return;
        }
        if !has_key(l.peer) {
            self.fail(i, Error::AuthenticationFailed, core);
            return;
        }
        l.bonded = true;
        let event = AppEvent::Bonded {
            link: l.id.unwrap(),
            identity: l.peer,
        };
        self.event(i, event, core);
    }
    pub(super) fn adopt(&mut self, id: LinkId, core: &Core) -> Result<(), Error> {
        let i = self.slot(id)?;
        let l = self.links[i].as_mut().unwrap();
        if !l.bonded || l.closing.is_some() || l.ended || !has_key(l.peer) {
            return Err(Error::ConnectionFailed);
        }
        l.adopted = true;
        l.deadline = (core.now)() + 30_000;
        unsafe {
            sys::gap_set_bondable_mode(0);
        }
        self.ready(i, core);
        Ok(())
    }
    fn prompt(&mut self, i: usize, method: PromptMethod, number: u32, core: &Core) {
        let l = self.links[i].as_mut().unwrap();
        if !l.pairing || l.adopted || l.closing.is_some() {
            return;
        }
        l.prompt = Some(method);
        let value = if matches!(
            method,
            PromptMethod::ConfirmPasskey | PromptMethod::DisplayPasskey
        ) {
            match prompt_number(number) {
                Ok(value) => Some(value),
                Err(error) => {
                    self.fail(i, error, core);
                    return;
                }
            }
        } else {
            None
        };
        let event = AppEvent::Prompt {
            link: l.id.unwrap(),
            method,
            value,
        };
        self.event(i, event, core);
    }
    pub(super) fn reply(
        &mut self,
        id: LinkId,
        method: PromptMethod,
        accept: bool,
        value: Option<&str>,
        core: &Core,
    ) -> Result<(), Error> {
        self.clear_pin(core);
        let i = self.slot(id)?;
        let l = self.links[i].as_mut().unwrap();
        if !l.pairing || l.adopted || l.closing.is_some() || l.prompt != Some(method) {
            return Err(Error::AuthenticationFailed);
        }
        let address = l.peer.address.as_mut_ptr();
        unsafe {
            match method {
                PromptMethod::EnterPin => {
                    if accept {
                        let v = value
                            .filter(|v| {
                                !v.is_empty() && v.len() <= 16 && !v.as_bytes().contains(&0)
                            })
                            .ok_or(Error::InvalidArgs)?;
                        if self.pin_pending {
                            self.fail(i, Error::ConnectionFailed, core);
                            return Err(Error::ConnectionFailed);
                        }
                        self.pin.fill(0);
                        self.pin[..v.len()].copy_from_slice(v.as_bytes());
                        let status = sys::gap_pin_code_response(address, self.pin.as_ptr().cast());
                        if status != 0 {
                            self.pin.fill(0);
                            let error = gap::security_error(status as u8);
                            self.fail(i, error, core);
                            return Err(error);
                        }
                        self.pin_pending = true;
                    } else {
                        sys::gap_pin_code_negative(address);
                    }
                }
                PromptMethod::EnterPasskey => {
                    if accept {
                        let v = value
                            .filter(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_digit()))
                            .ok_or(Error::InvalidArgs)?;
                        sys::gap_ssp_passkey_response(
                            address,
                            v.parse().map_err(|_| Error::InvalidArgs)?,
                        );
                    } else {
                        sys::gap_ssp_passkey_negative(address);
                    }
                }
                PromptMethod::ConfirmPasskey => {
                    if accept {
                        sys::gap_ssp_confirmation_response(address);
                    } else {
                        sys::gap_ssp_confirmation_negative(address);
                    }
                }
                _ => return Err(Error::StalePrompt),
            }
        }
        l.prompt = None;
        Ok(())
    }
    pub(super) fn can_write(&self, id: LinkId) -> bool {
        self.slot(id).ok().is_some_and(|i| {
            let l = self.links[i].as_ref().unwrap();
            l.ready && l.authenticated && l.closing.is_none() && !l.sdp && l.operation.is_none()
        })
    }
    pub(super) fn control(
        &mut self,
        id: WriteId,
        service: ServiceId,
        kind: ReportType,
        report: Option<u8>,
        payload: Option<&[u8]>,
        core: &Core,
    ) -> Result<(), Error> {
        if !self.can_write(id.link) {
            return Err(Error::Busy);
        }
        let i = self.slot(id.link)?;
        let l = self.links[i].as_mut().unwrap();
        if service.0 != 0
            || (payload.is_some() && kind == ReportType::Input)
            || (payload.is_none() && l.read_abandoned)
        {
            return Err(Error::UnsupportedHid);
        }
        if payload.is_some_and(|p| p.len() > 512) {
            return Err(Error::HidReportTooLarge);
        }
        let operation = Control {
            id,
            kind,
            report,
            bytes: copy_bytes(payload.unwrap_or_default())?.into_boxed_slice(),
            read: payload.is_none().then(|| (core.now)() + 10_000),
        };
        let report_id = report.map_or(0xffff, u16::from);
        let report_type = match kind {
            ReportType::Input => sys::HID_REPORT_TYPE_INPUT,
            ReportType::Output => sys::HID_REPORT_TYPE_OUTPUT,
            ReportType::Feature => sys::HID_REPORT_TYPE_FEATURE,
        };
        unsafe {
            if payload.is_some() {
                let c = sys::hid_host_get_connection_for_hid_cid(l.cid).as_mut();
                let remote = c.as_ref().map_or(0, |c| {
                    sys::l2cap_get_remote_mtu_for_local_cid(c.control_cid)
                });
                set_report(
                    c,
                    report_type,
                    report,
                    &operation.bytes,
                    remote,
                    sys::l2cap_max_mtu(),
                    |cid| {
                        sys::l2cap_request_can_send_now_event(cid);
                    },
                )?;
            } else if sys::hid_host_send_get_report(l.cid, report_type, report_id) != 0 {
                return Err(Error::ConnectionFailed);
            }
        }
        l.operation = Some(operation);
        Ok(())
    }
    fn control_done(&mut self, i: usize, result: Result<&[u8], Error>, core: &Core) {
        let l = self.links[i].as_mut().unwrap();
        let Some(op) = l.operation.take() else {
            return;
        };
        let event = if op.read.is_some() {
            AppEvent::Read {
                id: op.id,
                report_type: op.kind,
                result: result.and_then(|bytes| {
                    InputReport::new(op.id.link, ServiceId(0), op.report.unwrap_or(0), bytes)
                }),
            }
        } else {
            AppEvent::Written {
                id: op.id,
                result: result.map(|_| ()),
            }
        };
        self.event(i, event, core);
    }
    pub(super) fn hold_input(&mut self, handle: u16, core: &Core) {
        if let Some(i) = self.by_handle(handle)
            && let Some(l) = &mut self.links[i]
        {
            l.authenticated = false;
            if l.ready {
                // Input stays held until the refreshed key is validated. A link whose
                // validation never arrives closes instead of staying connected and silent.
                l.deadline = (core.now)() + 30_000;
            }
        }
    }
    fn flush(&mut self, i: usize, core: &Core) {
        loop {
            let l = self.links[i].as_mut().unwrap();
            if !l.ready
                || !l.authenticated
                || l.closing.is_some()
                || l.early.is_empty()
                || self.events.len() >= QUEUE
            {
                return;
            }
            l.early.drain(..2);
            let size = usize::from(l.early.pop_front().unwrap());
            let mut bytes = [0; 64];
            for byte in &mut bytes[..size] {
                *byte = l.early.pop_front().unwrap();
            }
            self.input(i, &bytes[..size], core);
        }
    }
    fn input(&mut self, i: usize, mut bytes: &[u8], core: &Core) {
        let l = self.links[i].as_ref().unwrap();
        let mut report = 0;
        if l.numbered {
            let Some((&id, rest)) = bytes.split_first() else {
                return;
            };
            report = id;
            bytes = rest;
        }
        match InputReport::new(l.id.unwrap(), ServiceId(0), report, bytes) {
            Ok(input) => self.event(i, AppEvent::Input(input), core),
            Err(_) => self.fail(i, Error::InputOverflow, core),
        }
    }
    fn descriptor(&mut self, i: usize, core: &Core) {
        let l = self.links[i].as_ref().unwrap();
        let data = match descriptor_data(l.cid) {
            Ok(data) => data,
            Err(error) => {
                self.fail(i, error, core);
                return;
            }
        };
        if l.cached
            .as_ref()
            .is_some_and(|layout| layout.maps[0].0 == data)
        {
            let l = self.links[i].as_mut().unwrap();
            l.cached = None;
            l.numbered = numbered(data);
            return;
        }
        if l.cached.is_some() && self.events.len() >= QUEUE {
            return;
        }
        let layout = match saved_layout(data) {
            Ok(layout) => layout,
            Err(error) => {
                self.fail(i, error, core);
                return;
            }
        };
        let descriptor = match Descriptor::from_slice(ServiceId(0), data) {
            Ok(d) => d,
            Err(error) => {
                self.fail(i, error, core);
                return;
            }
        };
        let descriptors = match one(descriptor) {
            Ok(descriptors) => descriptors,
            Err(error) => {
                self.fail(i, error, core);
                return;
            }
        };
        let l = self.links[i].as_mut().unwrap();
        if l.cached.is_some() {
            l.cached = None;
            l.numbered = numbered(data);
            let event = AppEvent::Layout {
                link: l.id.unwrap(),
                descriptors,
                layout,
            };
            self.event(i, event, core);
        } else {
            l.numbered = numbered(data);
            l.layout = Some(layout);
            l.descriptors = descriptors;
            l.profile = true;
            self.ready(i, core);
        }
    }
}
fn one<T>(value: T) -> Result<Vec<T>, Error> {
    let mut values = Vec::new();
    values.try_reserve_exact(1).map_err(|_| Error::Capacity)?;
    values.push(value);
    Ok(values)
}
fn saved_layout(data: &[u8]) -> Result<Layout, Error> {
    Ok(Layout {
        maps: one(ReportMap(copy_bytes(data)?))?,
        ..Layout::default()
    })
}
fn descriptor_data(cid: u16) -> Result<&'static [u8], Error> {
    unsafe {
        let len = usize::from(sys::hid_descriptor_storage_get_descriptor_len(cid));
        let data = sys::hid_descriptor_storage_get_descriptor_data(cid);
        if data.is_null() || len == 0 || len > DESCRIPTOR_BYTES {
            return Err(Error::UnsupportedHid);
        }
        Ok(core::slice::from_raw_parts(data, len))
    }
}
fn set_report(
    connection: Option<&mut sys::hid_host_connection_t>,
    kind: sys::hid_report_type_t,
    report: Option<u8>,
    bytes: &[u8],
    remote: u16,
    local: u16,
    request_send: impl FnOnce(u16),
) -> Result<(), Error> {
    let c = connection
        .filter(|c| c.control_cid != 0)
        .ok_or(Error::ConnectionFailed)?;
    if c.state != sys::HID_HOST_CONNECTION_ESTABLISHED {
        return Err(Error::Busy);
    }
    // HIDP transactions must fit below the channel MTU; DATC segmentation is deprecated.
    report_size(bytes.len(), report.is_some(), remote, local)?;
    c.report_type = kind;
    c.report_id = report.map_or(0xffff, u16::from);
    c.report = bytes.as_ptr();
    c.report_len = bytes.len() as u16;
    c.state = sys::HID_HOST_W2_SEND_SET_REPORT;
    request_send(c.control_cid);
    Ok(())
}
fn report_size(length: usize, numbered: bool, remote: u16, local: u16) -> Result<(), Error> {
    let size = length + 1 + usize::from(numbered);
    if length > 512 || size >= usize::from(remote) || size > usize::from(local) {
        Err(Error::HidReportTooLarge)
    } else {
        Ok(())
    }
}
fn numbered(data: &[u8]) -> bool {
    unsafe { sys::btstack_hid_report_id_declared(data.as_ptr(), data.len() as u16) }
}
pub(super) fn classic_peer(address: [u8; 6]) -> Peer {
    Peer {
        address,
        random: false,
        transport: Transport::Classic,
    }
}
pub(super) fn has_key(mut peer: Peer) -> bool {
    let mut key = [0; 16];
    let mut kind = 0;
    unsafe {
        sys::gap_get_link_key_for_bd_addr(peer.address.as_mut_ptr(), key.as_mut_ptr(), &mut kind)
    }
}
pub(super) fn bonds() -> Result<Vec<Peer>, Error> {
    let mut peers = Vec::new();
    unsafe {
        let mut it = core::mem::zeroed::<sys::btstack_link_key_iterator_t>();
        if sys::gap_link_key_iterator_init(&mut it) == 0 {
            return Err(Error::StorageFailed);
        }
        let mut address = [0; 6];
        let mut key = [0; 16];
        let mut kind = 0;
        while sys::gap_link_key_iterator_get_next(
            &mut it,
            address.as_mut_ptr(),
            key.as_mut_ptr(),
            &mut kind,
        ) != 0
        {
            peers.push(classic_peer(address));
        }
        sys::gap_link_key_iterator_done(&mut it);
    }
    Ok(peers)
}
pub(super) fn forget(mut peer: Peer) -> Result<(), Error> {
    unsafe {
        sys::gap_drop_link_key_for_bd_addr(peer.address.as_mut_ptr());
    }
    if has_key(peer) {
        Err(Error::StorageFailed)
    } else {
        Ok(())
    }
}
fn handshake(code: u8) -> Result<(), Error> {
    match code as sys::hid_handshake_param_type_t {
        sys::HID_HANDSHAKE_PARAM_TYPE_SUCCESSFUL => Ok(()),
        sys::HID_HANDSHAKE_PARAM_TYPE_NOT_READY => Err(Error::Busy),
        sys::HID_HANDSHAKE_PARAM_TYPE_ERR_INVALID_REPORT_ID
        | sys::HID_HANDSHAKE_PARAM_TYPE_ERR_UNSUPPORTED_REQUEST
        | sys::HID_HANDSHAKE_PARAM_TYPE_ERR_INVALID_PARAMETER => Err(Error::UnsupportedHid),
        _ => Err(Error::ConnectionFailed),
    }
}
pub(super) unsafe fn initialize() {
    unsafe {
        sys::gap_ssp_set_io_capability(sys::SSP_IO_CAPABILITY_DISPLAY_YES_NO as i32);
        sys::gap_ssp_set_authentication_requirement(
            sys::SSP_IO_AUTHREQ_MITM_PROTECTION_REQUIRED_GENERAL_BONDING as i32,
        );
        sys::gap_ssp_set_auto_accept(0);
        sys::gap_set_security_level(sys::LEVEL_2);
        sys::gap_set_page_timeout(0x2000);
        sys::gap_set_local_name(c"Cordial".as_ptr());
        sys::gap_set_class_of_device(0x100);
        sys::gap_set_default_link_policy_settings(
            (sys::LM_LINK_POLICY_ENABLE_SNIFF_MODE | sys::LM_LINK_POLICY_ENABLE_ROLE_SWITCH) as u16,
        );
        sys::gap_discoverable_control(0);
        let descriptors =
            Box::leak(vec![0; (CLASSIC_CONNECTIONS + 1) * DESCRIPTOR_BYTES].into_boxed_slice());
        sys::hid_host_init(descriptors.as_mut_ptr(), descriptors.len() as u16);
        sys::hid_host_register_packet_handler(Some(gap::hci_callback));
        sys::gap_connectable_control(0);
        sys::gap_register_classic_connection_filter(Some(accept));
    }
}
unsafe extern "C" fn accept(address: *mut u8, kind: sys::hci_link_type_t) -> core::ffi::c_int {
    let core = unsafe { &*OWNER.load(Ordering::Acquire) };
    let Ok(r) = core.inner.try_borrow() else {
        return 0;
    };
    if !r.ready || !r.classic.enabled || kind != sys::HCI_LINK_TYPE_ACL {
        return 0;
    }
    let peer = classic_peer(
        unsafe { core::slice::from_raw_parts(address, 6) }
            .try_into()
            .unwrap(),
    );
    if let Some(i) = r.classic.by_peer(peer)
        && let Some(l) = &r.classic.links[i]
        && l.id.is_some()
    {
        return i32::from(l.closing.is_none() && !l.ended);
    }
    i32::from(has_key(peer) && r.classic.count() + r.classic.pending(peer) < CLASSIC_CONNECTIONS)
}
impl Radio {
    pub(super) fn classic_retire(&mut self, core: &Core) {
        for i in 0..self.classic.links.len() {
            if self.classic.links[i]
                .as_ref()
                .is_some_and(|l| l.abandoned && !l.ended)
            {
                self.classic.finish(i, core);
            }
        }
    }
    pub(super) fn le_outstanding(&self) -> bool {
        !matches!(self.auto, Initiation::Idle)
            || self
                .direct
                .is_some_and(|i| self.links[i].as_ref().is_some_and(|l| l.started))
    }
    fn le_unacknowledged(&self) -> bool {
        matches!(self.auto, Initiation::Queued)
            || self.direct.is_some_and(|i| {
                self.links[i]
                    .as_ref()
                    .is_some_and(|l| l.started && !l.acknowledged)
            })
    }
    pub(super) fn begin_classic(&mut self, core: &Core) {
        if !self.ready
            || !self.classic.enabled
            || self.le_unacknowledged()
            || (self.serialize_initiation && self.le_outstanding())
            || self
                .classic
                .links
                .iter()
                .flatten()
                .any(|l| l.id.is_none() && !l.ended)
        {
            return;
        }
        let Some(i) = self.classic.direct else {
            return;
        };
        let l = self.classic.links[i].as_mut().unwrap();
        if l.started || l.closing.is_some() {
            return;
        }
        if self.classic.inquiry {
            unsafe {
                sys::gap_inquiry_stop();
            }
            self.classic.inquiry = false;
        }
        l.started = true;
        l.acknowledged = false;
        if unsafe {
            sys::hid_host_connect(
                l.peer.address.as_mut_ptr(),
                sys::HID_PROTOCOL_MODE_REPORT,
                &mut l.cid,
            )
        } != 0
        {
            self.classic.fail(i, Error::ConnectionFailed, core);
        }
    }
    pub(super) fn classic_tick(&mut self, core: &Core) {
        self.classic.clear_pin(core);
        let now = (core.now)();
        if self.classic.page_cancel {
            if let Some(address) = self.classic.page_live {
                if unsafe { sys::hci_can_send_command_packet_now() } {
                    self.classic.page_cancel = false;
                    unsafe {
                        sys::hci_send_cmd(&sys::hci_create_connection_cancel, address.as_ptr());
                    }
                }
            } else if !self.classic.direct.is_some_and(|i| {
                self.classic.links[i]
                    .as_ref()
                    .is_some_and(|l| l.started && l.closing.is_some())
            }) {
                self.classic.page_cancel = false;
            }
        }
        if self.le_resync && unsafe { sys::hci_can_send_command_packet_now() } {
            self.le_resync = false;
            let direct = self
                .direct
                .is_some_and(|i| self.links[i].as_ref().is_some_and(|l| l.started));
            if matches!(self.auto, Initiation::Queued) {
                self.auto = Initiation::Idle;
            } else if !matches!(self.auto, Initiation::Idle) || direct {
                self.le_requeue = direct;
                self.resync_sent = true;
                if !matches!(self.auto, Initiation::Idle) {
                    self.auto = Initiation::Cancelling(now + 10_000);
                }
                unsafe {
                    sys::hci_send_cmd(&sys::hci_le_create_connection_cancel);
                }
            }
        }
        if self.ready
            && self.classic.scanning
            && self.classic.enabled
            && !self.classic.inquiry
            && self.classic.direct.is_none()
            && self.direct.is_none()
        {
            self.classic.inquiry = unsafe { sys::gap_inquiry_start(4) } == 0;
        }
        for i in 0..self.classic.links.len() {
            let Some(l) = &self.classic.links[i] else {
                continue;
            };
            if l.ended {
                if l.published {
                    continue;
                }
                if let Some(link) = l.id {
                    let event = AppEvent::Disconnected {
                        link,
                        error: l.error,
                    };
                    if self.classic.emit(event, core) {
                        self.classic.links[i].as_mut().unwrap().published = true;
                    }
                } else {
                    self.classic.links[i] = None;
                }
                continue;
            }
            if l.operation
                .as_ref()
                .is_some_and(|op| op.read.is_some_and(|until| now >= until))
            {
                // HIDP has no request token. A late reply must never satisfy a subsequent read.
                self.classic.links[i].as_mut().unwrap().read_abandoned = true;
                self.classic.control_done(i, Err(Error::Timeout), core);
            }
            let l = self.classic.links[i].as_ref().unwrap();
            if l.deadline != 0 && now >= l.deadline && l.closing.is_none() {
                self.classic.fail(i, Error::Timeout, core);
            }
            let l = self.classic.links[i].as_ref().unwrap();
            if l.closing.is_some_and(|until| now >= until) && !l.abandoned {
                self.classic.links[i].as_mut().unwrap().abandoned = true;
                self.restart(core, false);
                continue;
            }
            if l.closing.is_some() {
                self.classic.close(i, core);
                continue;
            }
            if l.security_pending {
                self.classic.security(i, core);
            }
            let l = self.classic.links[i].as_ref().unwrap();
            if l.ready && l.cached.is_some() && !l.sdp {
                self.classic.descriptor(i, core);
            }
            self.classic.flush(i, core);
        }
    }
    pub(super) fn classic_hci(&mut self, p: &[u8], core: &Core) {
        let event = u32::from(p[0]);
        match event {
            sys::HCI_EVENT_COMMAND_COMPLETE
                if p.len() >= 6
                    && word(p, 3) as sys::hci_opcode_t
                        == sys::HCI_OPCODE_HCI_PIN_CODE_REQUEST_REPLY =>
            {
                // BTstack copies the PIN into the command before its completion arrives.
                self.classic.clear_pin(core);
            }
            sys::BTSTACK_EVENT_STATE
                if p.len() >= 3 && p[2] == sys::HCI_STATE_WORKING as u8 && !self.stopping =>
            unsafe {
                sys::gap_connectable_control(u8::from(self.classic.enabled));
            },
            sys::HCI_EVENT_COMMAND_STATUS
                if p.len() >= 6
                    && word(p, 4) as sys::hci_opcode_t == sys::HCI_OPCODE_HCI_CREATE_CONNECTION =>
            {
                if p[2] == 0 {
                    if let Some(i) = self.classic.direct
                        && let Some(l) = &mut self.classic.links[i]
                        && l.started
                    {
                        l.acknowledged = true;
                        self.classic.page_live = Some(l.peer.address);
                    }
                } else if self.le_outstanding() {
                    self.le_resync = true;
                }
            }
            sys::HCI_EVENT_COMMAND_COMPLETE
                if p.len() >= 6
                    && word(p, 3) as sys::hci_opcode_t
                        == sys::HCI_OPCODE_HCI_LE_CREATE_CONNECTION_CANCEL
                    && self.resync_sent =>
            {
                self.resync_sent = false;
                if p[5] != 0 {
                    self.auto = Initiation::Idle;
                    self.le_requeue = false;
                    if let Some(i) = self.direct
                        && let Some(l) = &mut self.links[i]
                    {
                        l.started = false;
                        if l.closing.is_none() {
                            l.error = Some(Error::ConnectionFailed);
                        }
                    }
                    self.restart(core, false);
                }
            }
            sys::HCI_EVENT_LE_META
                if p.len() >= 4
                    && matches!(
                        u32::from(p[2]),
                        sys::HCI_SUBEVENT_LE_CONNECTION_COMPLETE
                            | sys::HCI_SUBEVENT_LE_ENHANCED_CONNECTION_COMPLETE_V1
                            | sys::HCI_SUBEVENT_LE_ENHANCED_CONNECTION_COMPLETE_V2
                    )
                    && matches!(
                        u32::from(p[3]),
                        0 | sys::ERROR_CODE_UNKNOWN_CONNECTION_IDENTIFIER
                    ) =>
            {
                self.resync_sent = false;
            }
            sys::GAP_EVENT_INQUIRY_COMPLETE => self.classic.inquiry = false,
            sys::GAP_EVENT_INQUIRY_RESULT
                if p.len() >= 27 && self.classic.scanning && self.classic.enabled =>
            {
                let mut address = [0; 6];
                unsafe {
                    sys::gap_event_inquiry_result_get_bd_addr(p.as_ptr(), address.as_mut_ptr());
                }
                let name =
                    if unsafe { sys::gap_event_inquiry_result_get_name_available(p.as_ptr()) } != 0
                    {
                        let length =
                            unsafe { sys::gap_event_inquiry_result_get_name_len(p.as_ptr()) }
                                as usize;
                        let ptr = unsafe { sys::gap_event_inquiry_result_get_name(p.as_ptr()) };
                        let offset = ptr as usize - p.as_ptr() as usize;
                        let Some(name) = p.get(offset..offset + length) else {
                            return;
                        };
                        name
                    } else {
                        &[]
                    };
                let peer = classic_peer(address);
                let rssi = unsafe { sys::gap_event_inquiry_result_get_rssi(p.as_ptr()) };
                self.classic.emit(
                    AppEvent::Found {
                        scan: self.scan,
                        address: Some(peer),
                        peer,
                        connectable: true,
                        kind: cordial_core::bluetooth::discovery_kind(Transport::Classic, unsafe {
                            sys::gap_event_inquiry_result_get_class_of_device(p.as_ptr())
                        }),
                        name: display_name(name).unwrap_or_default(),
                        rssi: (unsafe {
                            sys::gap_event_inquiry_result_get_rssi_available(p.as_ptr())
                        } != 0
                            && rssi != 127)
                            .then_some(i16::from(rssi)),
                    },
                    core,
                );
            }
            sys::HCI_EVENT_CONNECTION_COMPLETE if p.len() >= 13 => {
                let mut address: [u8; 6] = p[5..11].try_into().unwrap();
                address.reverse();
                if self.classic.page_live == Some(address) {
                    self.classic.page_live = None;
                }
                if let Some(i) = self.classic.by_peer(classic_peer(address)) {
                    if self.classic.direct == Some(i)
                        && self.classic.links[i].as_ref().unwrap().started
                    {
                        self.classic.direct = None;
                    }
                    if p[2] == 0 {
                        let l = self.classic.links[i].as_mut().unwrap();
                        l.handle = word(p, 3);
                        if l.closing.is_some() {
                            l.closing = None;
                            self.classic.close(i, core);
                        }
                    }
                }
            }
            sys::HCI_EVENT_DISCONNECTION_COMPLETE if p.len() >= 6 => {
                if let Some(i) = self.classic.by_handle(word(p, 3)) {
                    self.classic.finish(i, core);
                }
            }
            sys::HCI_EVENT_IO_CAPABILITY_RESPONSE if p.len() >= 11 => {
                let mut address: [u8; 6] = p[2..8].try_into().unwrap();
                address.reverse();
                if let Some(i) = self.classic.by_peer(classic_peer(address)) {
                    self.classic.links[i].as_mut().unwrap().remote_io = p[8];
                }
            }
            sys::HCI_EVENT_PIN_CODE_REQUEST
            | sys::HCI_EVENT_USER_PASSKEY_REQUEST
            | sys::HCI_EVENT_USER_CONFIRMATION_REQUEST
            | sys::HCI_EVENT_USER_PASSKEY_NOTIFICATION
                if p.len() >= 8 =>
            {
                if matches!(
                    event,
                    sys::HCI_EVENT_USER_CONFIRMATION_REQUEST
                        | sys::HCI_EVENT_USER_PASSKEY_NOTIFICATION
                ) && p.len() < 12
                {
                    return;
                }
                let mut address: [u8; 6] = p[2..8].try_into().unwrap();
                address.reverse();
                let i = self.classic.by_peer(classic_peer(address));
                let pairing = i.is_some_and(|i| {
                    self.classic.links[i]
                        .as_ref()
                        .is_some_and(|l| l.pairing && !l.adopted && l.closing.is_none())
                });
                if !pairing {
                    unsafe {
                        match event {
                            sys::HCI_EVENT_PIN_CODE_REQUEST => {
                                sys::gap_pin_code_negative(address.as_mut_ptr())
                            }
                            sys::HCI_EVENT_USER_PASSKEY_REQUEST => {
                                sys::gap_ssp_passkey_negative(address.as_ptr())
                            }
                            sys::HCI_EVENT_USER_CONFIRMATION_REQUEST => {
                                sys::gap_ssp_confirmation_negative(address.as_ptr())
                            }
                            _ => 0,
                        };
                    }
                    return;
                }
                let i = i.unwrap();
                if event == sys::HCI_EVENT_USER_CONFIRMATION_REQUEST
                    && self.classic.links[i].as_ref().unwrap().remote_io
                        != sys::SSP_IO_CAPABILITY_DISPLAY_YES_NO as u8
                {
                    unsafe {
                        sys::gap_ssp_confirmation_response(address.as_ptr());
                    }
                    return;
                }
                let method = match event {
                    sys::HCI_EVENT_PIN_CODE_REQUEST => PromptMethod::EnterPin,
                    sys::HCI_EVENT_USER_PASSKEY_REQUEST => PromptMethod::EnterPasskey,
                    sys::HCI_EVENT_USER_CONFIRMATION_REQUEST => PromptMethod::ConfirmPasskey,
                    _ => PromptMethod::DisplayPasskey,
                };
                let number = if p.len() >= 12 {
                    u32::from_le_bytes(p[8..12].try_into().unwrap())
                } else {
                    0
                };
                self.classic.prompt(i, method, number, core);
            }
            sys::HCI_EVENT_LINK_SUPERVISION_TIMEOUT_CHANGED if p.len() >= 6 => {
                if let Some(i) = self.classic.by_handle(word(p, 2)) {
                    self.classic.links[i].as_mut().unwrap().supervision =
                        u32::from(word(p, 4)) * 5 / 8;
                }
            }
            sys::HCI_EVENT_AUTHENTICATION_COMPLETE if p.len() >= 5 => {
                if let Some(i) = self.classic.by_handle(word(p, 3)) {
                    if p[2] != 0 {
                        self.classic.fail(i, gap::security_error(p[2]), core);
                    } else {
                        self.classic.bonded(i, core);
                    }
                }
            }
            sys::HCI_EVENT_ENCRYPTION_CHANGE
            | sys::HCI_EVENT_ENCRYPTION_CHANGE_V2
            | sys::HCI_EVENT_ENCRYPTION_KEY_REFRESH_COMPLETE
                if p.len() >= 5 =>
            {
                if let Some(i) = self.classic.by_handle(word(p, 3)) {
                    let l = self.classic.links[i].as_ref().unwrap();
                    if l.closing.is_some() {
                        return;
                    }
                    if l.ready {
                        self.classic.security(i, core);
                    }
                    if p[2] != 0 {
                        self.classic.fail(i, gap::security_error(p[2]), core);
                        return;
                    }
                    if matches!(
                        event,
                        sys::HCI_EVENT_ENCRYPTION_CHANGE | sys::HCI_EVENT_ENCRYPTION_CHANGE_V2
                    ) && p.len() >= 6
                    {
                        if p[5] == 0 {
                            self.classic.fail(i, Error::AuthenticationFailed, core);
                            return;
                        }
                        self.classic.links[i].as_mut().unwrap().authenticated = unsafe {
                            sys::gap_security_level(self.classic.links[i].as_ref().unwrap().handle)
                        } >= sys::LEVEL_2;
                        let l = self.classic.links[i].as_ref().unwrap();
                        if l.ready && !l.authenticated {
                            self.classic.fail(i, Error::AuthenticationFailed, core);
                            return;
                        }
                        self.classic.bonded(i, core);
                        self.classic.ready(i, core);
                    }
                }
            }
            sys::GAP_EVENT_SECURITY_LEVEL if p.len() >= 6 => {
                if let Some(i) = self.classic.by_handle(word(p, 2)) {
                    let l = self.classic.links[i].as_mut().unwrap();
                    if l.closing.is_some() {
                        return;
                    }
                    l.authenticated =
                        p[4] >= 2 && unsafe { sys::gap_security_level(l.handle) } >= sys::LEVEL_2;
                    if !l.authenticated {
                        self.classic.fail(i, Error::AuthenticationFailed, core);
                    } else if l.ready {
                        l.deadline = 0;
                        self.classic.security(i, core);
                        self.classic.flush(i, core);
                    } else {
                        self.classic.bonded(i, core);
                        self.classic.ready(i, core);
                    }
                }
            }
            sys::HCI_EVENT_HID_META => self.classic_event(p, core),
            _ => {}
        }
    }
    fn classic_event(&mut self, p: &[u8], core: &Core) {
        if p.len() < 5 {
            return;
        }
        let event = u32::from(p[2]);
        let cid = word(p, 3);
        if event == sys::HID_SUBEVENT_INCOMING_CONNECTION {
            if p.len() < 14
                || unsafe { sys::hid_subevent_incoming_connection_get_status(p.as_ptr()) } != 0
            {
                return;
            }
            let mut address = [0; 6];
            unsafe {
                sys::hid_subevent_incoming_connection_get_address(p.as_ptr(), address.as_mut_ptr());
            }
            let peer = classic_peer(address);
            if !self.ready
                || !self.classic.enabled
                || !has_key(peer)
                || self.classic.by_peer(peer).is_some()
            {
                unsafe {
                    sys::hid_host_decline_connection(cid);
                }
                return;
            }
            let i = match self.classic.allocate(None, peer, false, None, core) {
                Ok(i) => i,
                Err(_) => {
                    unsafe {
                        sys::hid_host_decline_connection(cid);
                    }
                    return;
                }
            };
            self.next_attempt = self.next_attempt.wrapping_add(1).max(1);
            let l = self.classic.links[i].as_mut().unwrap();
            l.attempt = Some(self.next_attempt);
            l.cid = cid;
            l.handle = unsafe { sys::hid_subevent_incoming_connection_get_handle(p.as_ptr()) };
            l.deadline = (core.now)() + 5000;
            if !self.classic.emit(
                AppEvent::Incoming {
                    attempt: self.next_attempt,
                    peer,
                },
                core,
            ) {
                self.classic.close(i, core);
            }
            return;
        }
        let Some(i) = self
            .classic
            .links
            .iter()
            .position(|l| l.as_ref().is_some_and(|l| l.cid == cid && !l.ended))
        else {
            if event == sys::HID_SUBEVENT_CONNECTION_OPENED
                && p.len() >= 15
                && unsafe { sys::hid_subevent_connection_opened_get_status(p.as_ptr()) } == 0
            {
                unsafe {
                    sys::hid_host_disconnect(cid);
                }
            }
            return;
        };
        let l = self.classic.links[i].as_ref().unwrap();
        if l.closing.is_some()
            && !matches!(
                event,
                sys::HID_SUBEVENT_CONNECTION_OPENED | sys::HID_SUBEVENT_CONNECTION_CLOSED
            )
        {
            return;
        }
        match event {
            sys::HID_SUBEVENT_CONNECTION_OPENED => {
                let code = if p.len() >= 15 {
                    unsafe { sys::hid_subevent_connection_opened_get_status(p.as_ptr()) }
                } else {
                    sys::ERROR_CODE_UNSPECIFIED_ERROR as u8
                };
                if code != 0
                    && self.classic.direct == Some(i)
                    && l.closing.is_none()
                    && !self.serialize_initiation
                    && !l.acknowledged
                    && concurrency_refused(code)
                    && self.le_outstanding()
                {
                    self.serialize_initiation = true;
                    let l = self.classic.links[i].as_mut().unwrap();
                    l.cid = 0;
                    l.started = false;
                    return;
                }
                if self.classic.direct == Some(i) {
                    self.classic.direct = None;
                }
                if code != 0 {
                    let l = self.classic.links[i].as_mut().unwrap();
                    l.cid = 0;
                    if l.closing.is_none() {
                        l.error = Some(Error::ConnectionFailed);
                    }
                    self.classic.close(i, core);
                    return;
                }
                let l = self.classic.links[i].as_mut().unwrap();
                l.handle =
                    unsafe { sys::hid_subevent_connection_opened_get_con_handle(p.as_ptr()) };
                if l.closing.is_some() {
                    l.closing = None;
                    self.classic.close(i, core);
                    return;
                }
                unsafe {
                    sys::gap_request_security_level(l.handle, sys::LEVEL_2);
                }
                l.authenticated = unsafe { sys::gap_security_level(l.handle) } >= sys::LEVEL_2;
                if l.cached.is_some() {
                    l.profile = true;
                    l.sdp = true;
                }
                if l.authenticated {
                    self.classic.bonded(i, core);
                }
                self.classic.ready(i, core);
            }
            sys::HID_SUBEVENT_DESCRIPTOR_AVAILABLE => {
                let code = p.get(5).copied().unwrap_or(0xff);
                if code != 0 {
                    self.classic.fail(
                        i,
                        if u32::from(code) == sys::ERROR_CODE_MEMORY_CAPACITY_EXCEEDED {
                            Error::Capacity
                        } else {
                            Error::UnsupportedHid
                        },
                        core,
                    );
                    return;
                }
                if descriptor_data(cid).is_err() {
                    self.classic.fail(i, Error::UnsupportedHid, core);
                    return;
                }
                let l = self.classic.links[i].as_mut().unwrap();
                l.sdp = false;
                if l.cached.is_none() {
                    self.classic.descriptor(i, core);
                }
            }
            sys::HID_SUBEVENT_REPORT if p.len() >= 8 => {
                let length = usize::from(word(p, 5));
                let Some(bytes) = p.get(7..7 + length).and_then(|b| b.strip_prefix(&[0xa1])) else {
                    return;
                };
                let l = self.classic.links[i].as_mut().unwrap();
                if l.id.is_none() {
                    return;
                }
                if !l.ready || !l.authenticated || !l.early.is_empty() {
                    if bytes.len() > 64 || l.handle == INVALID {
                        return;
                    }
                    while l.early.len() + bytes.len() + 3 > 256 {
                        l.early.drain(..2);
                        let size = usize::from(l.early.pop_front().unwrap());
                        l.early.drain(..size);
                    }
                    if l.early.try_reserve(bytes.len() + 3).is_err() {
                        self.classic.fail(i, Error::Capacity, core);
                        return;
                    }
                    l.early.extend([0, 0, bytes.len() as u8]);
                    l.early.extend(bytes);
                } else {
                    self.classic.input(i, bytes, core);
                }
            }
            sys::HID_SUBEVENT_SET_REPORT_RESPONSE if p.len() >= 6 => {
                if l.operation.as_ref().is_some_and(|op| op.read.is_none()) {
                    self.classic
                        .control_done(i, handshake(p[5]).map(|_| &[][..]), core);
                }
            }
            sys::HID_SUBEVENT_GET_REPORT_RESPONSE if p.len() >= 8 => {
                let Some(op) = l.operation.as_ref().filter(|op| op.read.is_some()) else {
                    return;
                };
                let result = handshake(p[5]).and_then(|_| {
                    let mut bytes = p
                        .get(8..8 + usize::from(word(p, 6)))
                        .ok_or(Error::ConnectionFailed)?;
                    if l.numbered {
                        let (first, rest) = bytes.split_first().ok_or(Error::ConnectionFailed)?;
                        if Some(*first) != op.report {
                            return Err(Error::ConnectionFailed);
                        }
                        bytes = rest;
                    }
                    if bytes.len() > 512 {
                        return Err(Error::HidReportTooLarge);
                    }
                    Ok(bytes)
                });
                self.classic.control_done(i, result, core);
            }
            sys::HID_SUBEVENT_CONNECTION_CLOSED => {
                if l.handle == INVALID {
                    self.classic.finish(i, core);
                } else {
                    self.classic.close(i, core);
                }
            }
            sys::HID_SUBEVENT_VIRTUAL_CABLE_UNPLUG => {
                self.classic.fail(i, Error::AuthenticationFailed, core)
            }
            _ => {}
        }
        if self.classic.links[i].as_ref().is_some_and(|l| l.ready) {
            self.restart_delay = 0;
        }
    }
}
pub(super) fn concurrency_refused(code: u8) -> bool {
    matches!(
        u32::from(code),
        sys::ERROR_CODE_COMMAND_DISALLOWED
            | sys::ERROR_CODE_CONTROLLER_BUSY
            | sys::ERROR_CODE_CONNECTION_REJECTED_DUE_TO_LIMITED_RESOURCES
    )
}

#[cfg(test)]
#[path = "classic_tests.rs"]
mod tests;
