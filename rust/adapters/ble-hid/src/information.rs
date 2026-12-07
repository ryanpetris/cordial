//! Optional information reads share the profile's ATT slot with HID requests.
use super::*;
use cordial_core::gatt::{InformationEndpoint, is_battery_value};

const PERIOD: u64 = 60_000;

#[derive(Clone, Copy)]
enum Action {
    Read(usize, bool),
    Subscribe(usize),
}

struct Endpoint {
    handles: InformationEndpoint,
    subscribed: bool,
}

#[derive(Default)]
pub(super) struct Information {
    tasks: VecDeque<Action>,
    endpoints: Vec<Endpoint>,
    current: Option<Action>,
    battery_count: Option<u8>,
    due: u64,
    malformed: bool,
    yield_once: bool,
    refresh_pending: bool,
}
impl Information {
    pub(super) fn new(
        endpoints: impl IntoIterator<Item = InformationEndpoint>,
        batteries: u8,
    ) -> Self {
        let endpoints: Vec<_> = endpoints
            .into_iter()
            .map(|handles| Endpoint {
                handles,
                subscribed: false,
            })
            .collect();
        Self {
            tasks: (0..endpoints.len())
                .map(|i| Action::Read(i, true))
                .collect(),
            endpoints,
            battery_count: Some(batteries),
            ..Self::default()
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.battery_count.is_some()
            || self.current.is_some()
            || !self.tasks.is_empty()
            || self.refresh_pending
    }

    pub(super) fn refresh(&mut self) {
        if self.busy() {
            self.refresh_pending = true;
        } else {
            self.tasks
                .extend((0..self.endpoints.len()).map(|i| Action::Read(i, false)));
        }
    }
}
impl<H: Host> Backend<H> {
    pub(super) fn information_poll(&mut self, link: &mut Link) {
        if !matches!(link.stage, Stage::Ready) || link.closing || link.pending.is_some() {
            return;
        }
        if core::mem::take(&mut link.info.yield_once) {
            return;
        }
        let now = (self.now)();
        if let Some(count) = link.info.battery_count.take() {
            self.events.push_back(Event::Information {
                success: true,
                link: link.id,
                uuid: 0x180f,
                instance: 0,
                bytes: alloc::vec![count].into_boxed_slice(),
            });
            link.info.due = now.saturating_add(PERIOD);
        }
        if link.info.tasks.is_empty() && core::mem::take(&mut link.info.refresh_pending) {
            link.info.refresh();
        }
        if !link.info.busy() && now >= link.info.due {
            link.info.tasks.extend(
                link.info
                    .endpoints
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| is_battery_value(e.handles.uuid) && !e.subscribed)
                    .map(|(i, _)| Action::Read(i, false)),
            );
            link.info.due = now.saturating_add(PERIOD);
        }
        let Some(action) = link.info.tasks.front().copied() else {
            return;
        };
        let Ok(request) = self.sequence() else {
            return;
        };
        link.info.tasks.pop_front();
        link.info.current = Some(action);
        link.info.malformed = false;
        link.pending = Some(Pending {
            request,
            operation: Operation::Information,
            data: Vec::new(),
        });
        let token = link.token;
        let result = match action {
            Action::Read(i, _) => {
                let e = link.info.endpoints[i].handles;
                self.host.read(token, request, e.value, e.uuid == 0x2904)
            }
            Action::Subscribe(i) => {
                let e = link.info.endpoints[i].handles;
                self.host
                    .subscribe(token, request, e.value, e.cccd, e.properties & 0x10 == 0)
            }
        };
        if result.is_err() {
            self.information_complete(link, false);
        }
    }

    pub(super) fn information_event(&mut self, link: &mut Link, event: NativeEvent) {
        match event {
            NativeEvent::Data { offset, data, .. } => {
                let p = link.pending.as_mut().unwrap();
                link.info.malformed |= p.append(offset, data.bytes(), 512).is_err();
            }
            NativeEvent::Complete { result, .. } => self.information_complete(link, result.is_ok()),
            _ => {}
        }
    }

    fn information_complete(&mut self, link: &mut Link, success: bool) {
        let Some(action) = link.info.current.take() else {
            return;
        };
        let data = link.pending.take().unwrap().data;
        let success = success && !link.info.malformed;
        link.info.yield_once = true;
        match action {
            Action::Read(i, first) => {
                let e = link.info.endpoints[i].handles;
                self.events.push_back(Event::Information {
                    success,
                    link: link.id,
                    uuid: e.uuid,
                    instance: e.instance,
                    bytes: if success {
                        data.into_boxed_slice()
                    } else {
                        Box::new([])
                    },
                });
                if first && is_battery_value(e.uuid) && e.cccd != 0 && e.properties & 0x30 != 0 {
                    link.info.tasks.push_front(Action::Subscribe(i));
                }
            }
            Action::Subscribe(i) => link.info.endpoints[i].subscribed = success,
        }
        link.info.due = (self.now)().saturating_add(PERIOD);
    }

    pub(super) fn information_notification(
        &mut self,
        link: &mut Link,
        handle: u16,
        bytes: &[u8],
    ) -> bool {
        if let Some(e) = link
            .info
            .endpoints
            .iter()
            .map(|e| e.handles)
            .find(|e| e.value == handle)
        {
            if !link.descriptors.is_empty() {
                self.publish_input(link, None);
            }
            self.events.push_back(Event::Information {
                success: true,
                link: link.id,
                uuid: e.uuid,
                instance: e.instance,
                bytes: bytes.into(),
            });
            true
        } else {
            false
        }
    }
}
