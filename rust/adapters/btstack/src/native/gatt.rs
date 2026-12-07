use super::*;
use cordial_ble_hid::native::ATT_DATABASE_OUT_OF_SYNC;
use cordial_core::gatt::{DATABASE_HASH, Uuid};

unsafe extern "C" {
    fn cordial_btstack_cancel_stale(handle: u16);
}

pub(super) struct Request {
    pub id: u32,
    operation: Operation,
    started: bool,
}
pub(super) enum Operation {
    Services,
    Includes(u16, u16),
    Characteristics(u16, u16),
    Descriptors(u16, u16),
    Read(u16),
    ReadUuid {
        uuid: u16,
        first: Option<u16>,
    },
    Write {
        handle: u16,
        bytes: Box<[u8]>,
        response: bool,
    },
}
impl<S: RecordStore> Host<S> {
    pub(super) fn update_change(&self, token: u32, update: impl FnOnce(&mut ChangeFence)) {
        let core = &self.state.core;
        if let Some(i) = core
            .bindings
            .iter()
            .position(|b| b.get().token == Some(token))
        {
            let mut fence = core.fences[i].get();
            update(&mut fence);
            core.fences[i].set(fence);
        }
    }
    pub(super) fn range(
        &self,
        token: u32,
        request: u32,
        start: u16,
        end: u16,
        operation: fn(u16, u16) -> Operation,
    ) -> Result<(), Error> {
        if start == 0 || end < start {
            return Err(Error::InvalidArgs);
        }
        self.request(token, request, operation(start, end))
    }
    pub(super) fn request(&self, token: u32, id: u32, operation: Operation) -> Result<(), Error> {
        self.checked()?;
        let core = &self.state.core;
        let mut r = core.inner.borrow_mut();
        let i = r.slot(token)?;
        let l = r.links[i].as_mut().unwrap();
        if l.closing.is_some() || !l.secured || !l.reported {
            return Err(Error::ConnectionFailed);
        }
        if l.request.is_some() {
            return Err(Error::Busy);
        }
        core.request_revisions[i].set(core.fences[i].get().acknowledged);
        l.request = Some(Request {
            id,
            operation,
            started: false,
        });
        r.binding(i, core);
        Ok(())
    }
}
impl Radio {
    pub(super) fn complete(
        &mut self,
        i: usize,
        result: Result<(), Error>,
        att_error: bool,
        core: &Core,
    ) {
        self.complete_event(i, core, |request| Event::Complete {
            request,
            result,
            att_error,
        });
    }
    fn complete_event(&mut self, i: usize, core: &Core, event: impl FnOnce(u32) -> Event) {
        let Some(l) = &mut self.links[i] else {
            return;
        };
        if let Some(request) = l.request.take() {
            // Each link reserves a completion and a terminal event beyond the data queue.
            self.events.push_back(event(request.id));
            self.binding(i, core);
            core.changed.signal(());
        }
    }
    pub(super) fn drive_gatt(&mut self, i: usize, core: &Core) {
        let Some(l) = self.links[i].as_mut() else {
            return;
        };
        if l.closing.is_some() || l.ended {
            return;
        }
        let Some(request) = &mut l.request else {
            return;
        };
        if request.started {
            return;
        }
        if core.request_revisions[i].get() != core.fences[i].get().observed {
            self.complete(i, Err(Error::ConnectionFailed), false, core);
            return;
        }
        let handle = l.handle;
        let callback = Some(gap::gatt_callback as unsafe extern "C" fn(u8, u16, *mut u8, u16));
        let mut command = false;
        // BTstack copies range descriptors synchronously. Write bytes stay pinned in the request.
        let code = unsafe {
            match &mut request.operation {
                Operation::Services => sys::gatt_client_discover_primary_services(callback, handle),
                Operation::Includes(start, end) => {
                    sys::gatt_client_read_value_of_characteristics_by_uuid16(
                        callback, handle, *start, *end, 0x2802,
                    )
                }
                Operation::Characteristics(start, end) => {
                    let mut service = sys::gatt_client_service_t {
                        start_group_handle: *start,
                        end_group_handle: *end,
                        uuid16: 0,
                        uuid128: [0; 16],
                    };
                    sys::gatt_client_discover_characteristics_for_service(
                        callback,
                        handle,
                        &mut service,
                    )
                }
                Operation::Descriptors(start, end) => {
                    let mut characteristic = sys::gatt_client_characteristic_t {
                        start_handle: 0,
                        value_handle: *start - 1,
                        end_handle: *end,
                        properties: 0,
                        uuid16: 0,
                        uuid128: [0; 16],
                    };
                    sys::gatt_client_discover_characteristic_descriptors(
                        callback,
                        handle,
                        &mut characteristic,
                    )
                }
                Operation::Read(value) => {
                    sys::gatt_client_read_long_value_of_characteristic_using_value_handle(
                        callback, handle, *value,
                    )
                }
                Operation::ReadUuid { uuid, .. } => {
                    sys::gatt_client_read_value_of_characteristics_by_uuid16(
                        callback, handle, 1, 0xffff, *uuid,
                    )
                }
                Operation::Write {
                    handle: value,
                    bytes,
                    response,
                } => {
                    if *response {
                        let mut mtu = 23;
                        sys::gatt_client_get_mtu(handle, &mut mtu);
                        if bytes.len() > usize::from(mtu.saturating_sub(3)) {
                            sys::gatt_client_write_long_value_of_characteristic(
                                callback,
                                handle,
                                *value,
                                bytes.len() as u16,
                                bytes.as_mut_ptr(),
                            )
                        } else {
                            sys::gatt_client_write_value_of_characteristic(
                                callback,
                                handle,
                                *value,
                                bytes.len() as u16,
                                bytes.as_mut_ptr(),
                            )
                        }
                    } else {
                        command = true;
                        sys::gatt_client_write_value_of_characteristic_without_response(
                            handle,
                            *value,
                            bytes.len() as u16,
                            bytes.as_mut_ptr(),
                        )
                    }
                }
            }
        };
        if code == 0 {
            request.started = true;
            if command {
                self.complete(i, Ok(()), false, core);
            }
        } else if matches!(
            u32::from(code),
            sys::ERROR_CODE_COMMAND_DISALLOWED
                | sys::BTSTACK_MEMORY_ALLOC_FAILED
                | sys::GATT_CLIENT_BUSY
                | sys::BTSTACK_ACL_BUFFERS_FULL
                | sys::BTSTACK_BUSY
        ) {
            // The per-link client or ATT send credit is temporarily occupied.
        } else {
            let result = if u32::from(code) == sys::GATT_CLIENT_VALUE_TOO_LONG {
                Err(Error::HidReportTooLarge)
            } else {
                status(code)
            };
            self.complete(i, result, false, core);
        }
    }
    fn buffer_input(&mut self, i: usize, packet: &Packet, core: &Core) {
        let p = &packet.bytes;
        let l = self.links[i].as_mut().unwrap();
        if !packet.secure
            || l.closing.is_some()
            || p.len() < 12
            || !matches!(
                u32::from(p[0]),
                sys::GATT_EVENT_NOTIFICATION | sys::GATT_EVENT_INDICATION
            )
        {
            return;
        }
        let length = usize::from(word(p, 10));
        if length > 64 || length > p.len() - 12 {
            return;
        }
        while l.early.len() + 3 + length > 256 {
            let length = usize::from(l.early[2]);
            l.early.drain(..3 + length);
        }
        if l.early.try_reserve(3 + length).is_err() {
            self.fail(i, Error::InputOverflow, core);
            return;
        }
        l.early.extend(&p[8..10]);
        l.early.push_back(length as u8);
        l.early.extend(&p[12..12 + length]);
    }
    pub(super) fn flush_input(&mut self, i: usize, core: &Core) {
        loop {
            let l = self.links[i].as_mut().unwrap();
            let Some(token) = l.token else {
                return;
            };
            if l.closing.is_some() {
                return;
            }
            if l.early.is_empty() {
                return;
            }
            let bytes = l.early.make_contiguous();
            let length = usize::from(bytes[2]);
            let event = Event::Notification {
                token,
                handle: word(bytes, 0),
                early: true,
                data: Data::new(&bytes[3..3 + length]).unwrap(),
            };
            if !self.events.accepts(Some(i), &event) {
                return;
            }
            l.early.drain(..3 + length);
            self.emit(Some(i), event, core);
        }
    }
    pub(super) fn gatt(&mut self, packet: &Packet, core: &Core) {
        let p = &packet.bytes;
        if p.len() < 4 {
            return;
        }
        let Some(i) = packet.slot.map(usize::from) else {
            return;
        };
        let Some(link) = self.links[i].as_ref().filter(|l| !l.ended) else {
            return;
        };
        if packet.binding.handle == INVALID || link.handle != packet.binding.handle {
            return;
        }
        if packet.binding.token.is_none() {
            if packet.binding.attempt.is_some() && packet.binding.attempt == link.attempt {
                if packet.secure
                    && let Some(handle) = gap::change_candidate(p)
                {
                    self.cold_candidate(i, Some(handle), core);
                }
                self.buffer_input(i, packet, core);
            }
            return;
        }
        let token = packet.binding.token.unwrap();
        if link.token != Some(token) {
            return;
        }
        let event = u32::from(p[0]);
        if event == sys::GATT_EVENT_MTU {
            return;
        }
        if matches!(
            event,
            sys::GATT_EVENT_NOTIFICATION | sys::GATT_EVENT_INDICATION
        ) {
            if !packet.secure {
                return;
            }
            if packet.change_revision != 0 {
                self.emit(
                    Some(i),
                    Event::CacheChanged {
                        token,
                        revision: packet.change_revision,
                        peer: link.peer,
                        handle: word(p, 8),
                    },
                    core,
                );
                unsafe { cordial_btstack_cancel_stale(packet.binding.handle) };
                return;
            }
            let closing = link.closing.is_some();
            let candidate = gap::change_candidate(p).filter(|_| !core.fences[i].get().watched());
            if !closing {
                self.flush_input(i, core);
                if !self.links[i].as_ref().unwrap().early.is_empty() {
                    if let Some(handle) = candidate {
                        self.cold_candidate(i, Some(handle), core);
                    }
                    self.fail(i, Error::InputOverflow, core);
                    return;
                }
            }
            if p.len() < 12 || usize::from(word(p, 10)) > p.len() - 12 {
                if !closing {
                    self.fail(i, Error::InputOverflow, core);
                }
                return;
            }
            let bytes = &p[12..12 + usize::from(word(p, 10))];
            if closing {
                if let Some(handle) = candidate {
                    self.cold_candidate(i, Some(handle), core);
                }
                return;
            }
            match Data::new(bytes) {
                Ok(data) => {
                    let event = Event::Notification {
                        token,
                        handle: word(p, 8),
                        early: false,
                        data,
                    };
                    let error = if !self.events.accepts(Some(i), &event) {
                        Some(Error::InputOverflow)
                    } else if !self.events.push(Some(i), event) {
                        Some(Error::Capacity)
                    } else {
                        None
                    };
                    if let Some(error) = error {
                        if let Some(handle) = candidate {
                            self.cold_candidate(i, Some(handle), core);
                        }
                        self.fail(i, error, core);
                    }
                    core.changed.signal(());
                }
                Err(error) => self.fail(i, error, core),
            }
            return;
        }
        let Some(request) = packet.binding.request else {
            return;
        };
        if self.links[i]
            .as_ref()
            .unwrap()
            .request
            .as_ref()
            .map(|r| r.id)
            != Some(request)
        {
            return;
        }
        let link = self.links[i].as_ref().unwrap();
        if event == sys::GATT_EVENT_QUERY_COMPLETE {
            let status = p.get(8).copied().map(u32::from);
            if packet.att_response && status == Some(ATT_DATABASE_OUT_OF_SYNC) {
                self.complete_event(i, core, |request| Event::DatabaseOutOfSync { request });
                return;
            }
            if link.closing.is_some() {
                self.complete(
                    i,
                    Err(link.error.unwrap_or(Error::ConnectionFailed)),
                    false,
                    core,
                );
                return;
            }
            let Some(status) = status else {
                self.complete(i, Err(Error::UnsupportedHid), true, core);
                return;
            };
            let operation = &self.links[i]
                .as_ref()
                .unwrap()
                .request
                .as_ref()
                .unwrap()
                .operation;
            if (status == 0 || packet.att_response)
                && let Operation::ReadUuid {
                    uuid,
                    first: Some(handle),
                } = operation
                && *uuid != DATABASE_HASH
            {
                let handle = *handle;
                let request = self.links[i].as_mut().unwrap().request.as_mut().unwrap();
                request.operation = Operation::Read(handle);
                request.started = false;
                return;
            }
            let empty_includes = matches!(operation, Operation::Includes(..))
                && status == sys::ATT_ERROR_ATTRIBUTE_NOT_FOUND;
            let result = if status == 0 || empty_includes {
                Ok(())
            } else {
                Err(match status {
                    _ if packet.att_response => Error::UnsupportedHid,
                    sys::ATT_ERROR_TIMEOUT => Error::Timeout,
                    sys::ATT_ERROR_HCI_DISCONNECT_RECEIVED => Error::ConnectionFailed,
                    sys::ATT_ERROR_BONDING_INFORMATION_MISSING => Error::AuthenticationFailed,
                    _ => Error::UnsupportedHid,
                })
            };
            let att_error = result.is_err() && packet.att_response;
            self.complete(i, result, att_error, core);
            return;
        }
        if link.closing.is_some() {
            return;
        }
        if matches!(
            event,
            sys::GATT_EVENT_CHARACTERISTIC_VALUE_QUERY_RESULT
                | sys::GATT_EVENT_LONG_CHARACTERISTIC_VALUE_QUERY_RESULT
        ) && matches!(
            self.links[i]
                .as_ref()
                .unwrap()
                .request
                .as_ref()
                .unwrap()
                .operation,
            Operation::Read(_)
        ) {
            let long = event == sys::GATT_EVENT_LONG_CHARACTERISTIC_VALUE_QUERY_RESULT;
            let header = if long { 14 } else { 12 };
            if p.len() >= header {
                let length = usize::from(word(p, header - 2));
                let offset = if long { word(p, 10) } else { 0 };
                if length > 512
                    && length <= p.len() - header
                    && usize::from(offset) + length <= usize::from(u16::MAX)
                {
                    for (part, bytes) in p[header..header + length].chunks(512).enumerate() {
                        self.emit(
                            Some(i),
                            Event::Data {
                                request,
                                offset: offset + (part * 512) as u16,
                                data: Data::new(bytes).unwrap(),
                            },
                            core,
                        );
                        if self.links[i].as_ref().unwrap().closing.is_some() {
                            break;
                        }
                    }
                    return;
                }
            }
        }
        let row = self.gatt_row(i, request, event, p);
        match row {
            Ok(Some(event)) => self.emit(Some(i), event, core),
            Ok(None) => {}
            Err(error) => {
                self.complete(
                    i,
                    Err(error),
                    error != Error::InputOverflow && error != Error::Capacity,
                    core,
                );
                self.fail(i, error, core);
            }
        }
    }
    pub(super) fn cold_candidate(&mut self, i: usize, handle: Option<u16>, core: &Core) {
        let link = self.links[i].as_ref().unwrap();
        let peer = identity(unsafe { sys::sm_le_device_index(link.handle) }).unwrap_or(link.peer);
        self.emit(Some(i), Event::CacheCandidate { peer, handle }, core);
    }
    fn gatt_row(
        &mut self,
        i: usize,
        request: u32,
        event: u32,
        p: &[u8],
    ) -> Result<Option<Event>, Error> {
        let malformed = Error::UnsupportedHid;
        Ok(Some(match event {
            sys::GATT_EVENT_SERVICE_QUERY_RESULT if p.len() >= 28 => {
                let mut s = sys::gatt_client_service_t {
                    start_group_handle: 0,
                    end_group_handle: 0,
                    uuid16: 0,
                    uuid128: [0; 16],
                };
                unsafe {
                    sys::gatt_event_service_query_result_get_service(p.as_ptr(), &mut s);
                }
                Event::Service {
                    request,
                    start: s.start_group_handle,
                    end: s.end_group_handle,
                    uuid: uuid(s.uuid16, s.uuid128),
                }
            }
            sys::GATT_EVENT_CHARACTERISTIC_QUERY_RESULT if p.len() >= 32 => {
                let mut c = sys::gatt_client_characteristic_t {
                    start_handle: 0,
                    value_handle: 0,
                    end_handle: 0,
                    properties: 0,
                    uuid16: 0,
                    uuid128: [0; 16],
                };
                unsafe {
                    sys::gatt_event_characteristic_query_result_get_characteristic(
                        p.as_ptr(),
                        &mut c,
                    );
                }
                Event::Characteristic {
                    request,
                    declaration: c.start_handle,
                    value: c.value_handle,
                    properties: c.properties as u8,
                    uuid: uuid(c.uuid16, c.uuid128),
                }
            }
            sys::GATT_EVENT_ALL_CHARACTERISTIC_DESCRIPTORS_QUERY_RESULT if p.len() >= 26 => {
                let mut d = sys::gatt_client_characteristic_descriptor_t {
                    handle: 0,
                    uuid16: 0,
                    uuid128: [0; 16],
                };
                unsafe {
                    sys::gatt_event_all_characteristic_descriptors_query_result_get_characteristic_descriptor(p.as_ptr(), &mut d);
                }
                Event::Descriptor {
                    request,
                    handle: d.handle,
                    uuid: uuid(d.uuid16, d.uuid128),
                }
            }
            sys::GATT_EVENT_CHARACTERISTIC_VALUE_QUERY_RESULT
            | sys::GATT_EVENT_LONG_CHARACTERISTIC_VALUE_QUERY_RESULT => {
                let long = event == sys::GATT_EVENT_LONG_CHARACTERISTIC_VALUE_QUERY_RESULT;
                let header = if long { 14 } else { 12 };
                if p.len() < header {
                    return Err(malformed);
                }
                let length = usize::from(word(p, header - 2));
                if length > p.len() - header {
                    return Err(malformed);
                }
                if matches!(
                    self.links[i]
                        .as_ref()
                        .unwrap()
                        .request
                        .as_ref()
                        .unwrap()
                        .operation,
                    Operation::Includes(..)
                ) {
                    let value = &p[header..header + length];
                    if !matches!(value.len(), 4 | 6) {
                        return Err(malformed);
                    }
                    return Ok(Some(Event::Include {
                        request,
                        handle: word(p, 8),
                        start: word(value, 0),
                        end: word(value, 2),
                        uuid: (value.len() == 6).then(|| word(value, 4)),
                    }));
                }
                if let Operation::ReadUuid { uuid, first } = &mut self.links[i]
                    .as_mut()
                    .unwrap()
                    .request
                    .as_mut()
                    .unwrap()
                    .operation
                {
                    // The Database Hash is a fixed-size Read By Type value. A
                    // subsequent handle read can address a changed attribute.
                    let already_found = first.is_some();
                    first.get_or_insert(word(p, 8));
                    if already_found || *uuid != DATABASE_HASH {
                        return Ok(None);
                    }
                }
                Event::Data {
                    request,
                    offset: if long { word(p, 10) } else { 0 },
                    data: Data::new(&p[header..header + length])?,
                }
            }
            _ => return Err(malformed),
        }))
    }
}
fn uuid(short: u16, mut full: [u8; 16]) -> Uuid {
    if short != 0 {
        short.into()
    } else {
        full.reverse();
        Uuid::from_wire(&full).unwrap()
    }
}
