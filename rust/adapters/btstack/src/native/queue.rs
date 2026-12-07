use super::*;
use cordial_core::gatt::Uuid;

// Rows keep their small fields; only actual value bytes occupy payload storage.
enum Stored {
    Ready,
    Failed(Error),
    Restarting(Error),
    Found {
        scan: u64,
        address: Option<Peer>,
        peer: Peer,
        connectable: bool,
        kind: cordial_core::bluetooth::DeviceKind,
        name: Box<str>,
        rssi: i16,
    },
    Incoming {
        attempt: u32,
        peer: Peer,
    },
    Connected {
        token: u32,
        max_output: u16,
    },
    Security {
        token: u32,
        identity: Peer,
        security: cordial_core::bluetooth::ConnectionSecurity,
    },
    Prompt {
        token: u32,
        method: PromptMethod,
        value: Option<Box<str>>,
    },
    Disconnected {
        token: u32,
        error: Option<Error>,
    },
    Service {
        request: u32,
        start: u16,
        end: u16,
        uuid: Uuid,
    },
    Include {
        request: u32,
        handle: u16,
        start: u16,
        end: u16,
        uuid: Option<u16>,
    },
    Characteristic {
        request: u32,
        declaration: u16,
        value: u16,
        properties: u8,
        uuid: Uuid,
    },
    Descriptor {
        request: u32,
        handle: u16,
        uuid: Uuid,
    },
    Data {
        request: u32,
        offset: u16,
        data: Vec<u8>,
    },
    Complete {
        request: u32,
        result: Result<(), Error>,
        att_error: bool,
    },
    DatabaseOutOfSync {
        request: u32,
    },
    CacheCandidate {
        peer: Peer,
        handle: Option<u16>,
    },
    CacheChanged {
        token: u32,
        revision: u32,
        peer: Peer,
        handle: u16,
    },
    Notification {
        token: u32,
        handle: u16,
        early: bool,
        data: Vec<u8>,
    },
}
impl TryFrom<Event> for Stored {
    type Error = Error;
    fn try_from(event: Event) -> Result<Self, Error> {
        Ok(match event {
            Event::Ready => Stored::Ready,
            Event::Failed(value) => Stored::Failed(value),
            Event::Restarting(value) => Stored::Restarting(value),
            Event::Found {
                scan,
                address,
                peer,
                connectable,
                kind,
                name,
                rssi,
            } => Stored::Found {
                scan,
                address,
                peer,
                connectable,
                kind,
                name,
                rssi,
            },
            Event::Incoming { attempt, peer } => Stored::Incoming { attempt, peer },
            Event::Connected { token, max_output } => Stored::Connected { token, max_output },
            Event::Security {
                token,
                identity,
                security,
            } => Stored::Security {
                token,
                identity,
                security,
            },
            Event::Prompt {
                token,
                method,
                value,
            } => Stored::Prompt {
                token,
                method,
                value,
            },
            Event::Disconnected { token, error } => Stored::Disconnected { token, error },
            Event::Service {
                request,
                start,
                end,
                uuid,
            } => Stored::Service {
                request,
                start,
                end,
                uuid,
            },
            Event::Include {
                request,
                handle,
                start,
                end,
                uuid,
            } => Stored::Include {
                request,
                handle,
                start,
                end,
                uuid,
            },
            Event::Characteristic {
                request,
                declaration,
                value,
                properties,
                uuid,
            } => Stored::Characteristic {
                request,
                declaration,
                value,
                properties,
                uuid,
            },
            Event::Descriptor {
                request,
                handle,
                uuid,
            } => Stored::Descriptor {
                request,
                handle,
                uuid,
            },
            Event::Data {
                request,
                offset,
                data,
            } => Stored::Data {
                request,
                offset,
                data: copy_bytes(data.bytes())?,
            },
            Event::Complete {
                request,
                result,
                att_error,
            } => Stored::Complete {
                request,
                result,
                att_error,
            },
            Event::DatabaseOutOfSync { request } => Stored::DatabaseOutOfSync { request },
            Event::CacheCandidate { peer, handle } => Stored::CacheCandidate { peer, handle },
            Event::CacheChanged {
                token,
                revision,
                peer,
                handle,
            } => Stored::CacheChanged {
                token,
                revision,
                peer,
                handle,
            },
            Event::Notification {
                token,
                handle,
                early,
                data,
            } => Stored::Notification {
                token,
                handle,
                early,
                data: copy_bytes(data.bytes())?,
            },
        })
    }
}
impl From<Stored> for Event {
    fn from(event: Stored) -> Self {
        match event {
            Stored::Ready => Event::Ready,
            Stored::Failed(value) => Event::Failed(value),
            Stored::Restarting(value) => Event::Restarting(value),
            Stored::Found {
                scan,
                address,
                peer,
                connectable,
                kind,
                name,
                rssi,
            } => Event::Found {
                scan,
                address,
                peer,
                connectable,
                kind,
                name,
                rssi,
            },
            Stored::Incoming { attempt, peer } => Event::Incoming { attempt, peer },
            Stored::Connected { token, max_output } => Event::Connected { token, max_output },
            Stored::Security {
                token,
                identity,
                security,
            } => Event::Security {
                token,
                identity,
                security,
            },
            Stored::Prompt {
                token,
                method,
                value,
            } => Event::Prompt {
                token,
                method,
                value,
            },
            Stored::Disconnected { token, error } => Event::Disconnected { token, error },
            Stored::Service {
                request,
                start,
                end,
                uuid,
            } => Event::Service {
                request,
                start,
                end,
                uuid,
            },
            Stored::Include {
                request,
                handle,
                start,
                end,
                uuid,
            } => Event::Include {
                request,
                handle,
                start,
                end,
                uuid,
            },
            Stored::Characteristic {
                request,
                declaration,
                value,
                properties,
                uuid,
            } => Event::Characteristic {
                request,
                declaration,
                value,
                properties,
                uuid,
            },
            Stored::Descriptor {
                request,
                handle,
                uuid,
            } => Event::Descriptor {
                request,
                handle,
                uuid,
            },
            Stored::Data {
                request,
                offset,
                data,
            } => Event::Data {
                request,
                offset,
                data: Data::new(&data).unwrap(),
            },
            Stored::Complete {
                request,
                result,
                att_error,
            } => Event::Complete {
                request,
                result,
                att_error,
            },
            Stored::DatabaseOutOfSync { request } => Event::DatabaseOutOfSync { request },
            Stored::CacheCandidate { peer, handle } => Event::CacheCandidate { peer, handle },
            Stored::CacheChanged {
                token,
                revision,
                peer,
                handle,
            } => Event::CacheChanged {
                token,
                revision,
                peer,
                handle,
            },
            Stored::Notification {
                token,
                handle,
                early,
                data,
            } => Event::Notification {
                token,
                handle,
                early,
                data: Data::new(&data).unwrap(),
            },
        }
    }
}
fn critical(event: &Event) -> bool {
    matches!(
        event,
        Event::Ready
            | Event::Restarting(_)
            | Event::Failed(_)
            | Event::Disconnected { .. }
            | Event::Complete { .. }
            | Event::DatabaseOutOfSync { .. }
            | Event::CacheCandidate { .. }
            | Event::CacheChanged { .. }
            | Event::Security { .. }
            | Event::Prompt { .. }
    )
}
// Each compact queue entry occupies at most 56 bytes on 32-bit targets.
#[cfg(target_pointer_width = "32")]
const _: () = assert!(core::mem::size_of::<(Option<usize>, Stored)>() <= 56);
pub(super) const RESERVED: usize = 3 + BLE_CONNECTIONS * 4;
pub(super) const BASELINE: usize = RESERVED + super::ROW_BATCH;
pub(super) struct Events(VecDeque<(Option<usize>, Stored)>);
impl Events {
    pub fn new() -> Self {
        Self(VecDeque::with_capacity(BASELINE))
    }
    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.0.capacity()
    }
    #[cfg(test)]
    pub(super) fn entry_bytes() -> usize {
        core::mem::size_of::<(Option<usize>, Stored)>()
    }
    pub fn accepts(&self, slot: Option<usize>, event: &Event) -> bool {
        if critical(event) {
            return true;
        }
        if let Event::Found { .. } = event {
            return self
                .0
                .iter()
                .filter(|(_, e)| matches!(e, Stored::Found { .. }))
                .count()
                < EVENTS;
        }
        if matches!(event, Event::Security { .. }) {
            return true;
        }
        let Some(slot) = slot else {
            return self.0.iter().filter(|(slot, _)| slot.is_none()).count() < EVENTS;
        };
        let mut count = 0;
        let mut notifications = 0;
        let mut bytes = match event {
            Event::Data { data, .. } | Event::Notification { data, .. } => data.bytes().len(),
            _ => 0,
        };
        for (_, event) in self.0.iter().filter(|(owner, _)| *owner == Some(slot)) {
            count += 1;
            match event {
                Stored::Data { data, .. } => bytes += data.len(),
                Stored::Notification { data, .. } => {
                    notifications += 1;
                    bytes += data.len();
                }
                _ => {}
            }
        }
        count < 64
            && bytes <= 4096
            && (!matches!(event, Event::Notification { .. }) || notifications < EVENTS)
    }
    pub fn push(&mut self, slot: Option<usize>, event: Event) -> bool {
        if !self.accepts(slot, &event) {
            return false;
        }
        if !critical(&event) && super::reserve_rows(&mut self.0, RESERVED).is_err() {
            return false;
        }
        let Ok(stored) = Stored::try_from(event) else {
            return false;
        };
        // Undrained radio transitions and security refreshes retain their latest value.
        self.0.retain(|(_, old)| !match (&stored, old) {
            (Stored::Ready, Stored::Ready)
            | (Stored::Restarting(_), Stored::Restarting(_))
            | (Stored::Failed(_), Stored::Failed(_)) => true,
            (
                Stored::Prompt { token, .. },
                Stored::Prompt {
                    token: previous, ..
                },
            ) => token == previous,
            (
                Stored::Security { token, .. },
                Stored::Security {
                    token: previous, ..
                },
            ) => token == previous,
            _ => false,
        });
        self.0.push_back((slot, stored));
        true
    }
    pub fn push_back(&mut self, event: Event) {
        self.push(None, event);
    }
    pub fn pop_front(&mut self) -> Option<Event> {
        let event = self.0.pop_front().map(|(_, event)| event.into());
        if self.0.is_empty() {
            super::shrink_rows(&mut self.0, BASELINE);
        }
        event
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_rows_grow_in_batches() {
        let mut events = Events::new();
        for row in 0..40 {
            assert!(events.push(
                Some(0),
                Event::Incoming {
                    attempt: row,
                    peer: Peer {
                        address: [0; 6],
                        random: false,
                        transport: Transport::Ble,
                    }
                }
            ));
            assert_eq!(
                events.capacity(),
                RESERVED + (row as usize / super::super::ROW_BATCH + 1) * super::super::ROW_BATCH
            );
        }
        while events.pop_front().is_some() {}
        assert_eq!(events.capacity(), BASELINE);
    }
    #[test]
    fn undrained_radio_transitions_have_bounded_storage() {
        let mut events = Events::new();
        let capacity = events.0.capacity();
        for _ in 0..1000 {
            events.push_back(Event::Ready);
            events.push_back(Event::Restarting(Error::RadioUnavailable));
            events.push_back(Event::Failed(Error::StorageFailed));
        }
        assert_eq!(events.0.len(), 3);
        assert_eq!(events.0.capacity(), capacity);
        assert!(matches!(events.pop_front(), Some(Event::Ready)));
        assert!(matches!(
            events.pop_front(),
            Some(Event::Restarting(Error::RadioUnavailable))
        ));
        assert!(matches!(
            events.pop_front(),
            Some(Event::Failed(Error::StorageFailed))
        ));
    }
}
