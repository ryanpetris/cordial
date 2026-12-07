#![no_std]
extern crate alloc;

mod information;
pub mod native;
mod setup;
use alloc::{boxed::Box, collections::VecDeque, vec::Vec};
use cordial_core::model::{errors::ErrorCode as Error, identifiers::Transport, link::PromptMethod};
use cordial_core::{
    bluetooth::{
        Bluetooth, CacheChange, Capabilities, ConnectionPeer, Descriptor, Event, InputReport,
        Layout, LayoutReport, ReportMap, ReportType,
    },
    devices::Peer,
    gatt::HidService,
    hid,
    link::{LinkId, ServiceId, WriteId},
};
use native::{Event as NativeEvent, Host};

const EVENTS: usize = 8;
/// Most notifications a link holds during admission or while the event queue is full.
const EARLY: usize = 32;
const SETUP_TIMEOUT: u64 = 120_000;

#[derive(Clone, Copy)]
enum Stage {
    Security,
    Setup,
    InputReady,
    Ready,
}

#[derive(Clone, Copy)]
enum Operation {
    Information,
    Setup(setup::Step),
    Verify(usize),
    Write(WriteId),
    Read { id: WriteId, report: LayoutReport },
}
struct Pending {
    request: u32,
    operation: Operation,
    data: Vec<u8>,
}
struct Link {
    id: LinkId,
    token: u32,
    peer: Peer,
    pairing: bool,
    adopted: bool,
    secured: bool,
    bonded: bool,
    closing: bool,
    /// The host has not yet accepted this closing link's disconnect request.
    unsent: bool,
    error: Option<Error>,
    deadline: u64,
    max_output: usize,
    existing_bonds: Vec<Peer>,
    stage: Stage,
    services: Vec<HidService>,
    reports: Vec<LayoutReport>,
    setup: setup::Discovery,
    descriptors: Vec<Descriptor>,
    /// The layout being discovered or checked against the saved table.
    layout: Layout,
    saved: bool,
    verify: Option<usize>,
    verified_maps: Vec<ReportMap>,
    verify_yield: bool,
    change_handle: Option<u16>,
    early_changes: Vec<u16>,
    early_change_lost: bool,
    invalidated: bool,
    rediscover: bool,
    features_checked: bool,
    /// Notifications not yet routed, oldest first: those received before the
    /// report mappings are ready, and those that arrive while the event queue is full.
    early: VecDeque<(u16, Box<[u8]>)>,
    /// Keeps the request ID through close to identify the peer on a late ATT error.
    pending: Option<Pending>,
    info: information::Information,
}
pub struct Backend<H> {
    host: H,
    now: fn() -> u64,
    ready: bool,
    sequence: u32,
    links: [Option<Link>; cordial_core::devices::ACTIVE_CONNECTIONS],
    events: VecDeque<Event>,
    incoming: Option<(u32, Peer)>,
    /// The accept list the host currently holds.
    reconnect: Vec<ConnectionPeer>,
    /// The accept list the application last supplied.
    wanted: Vec<ConnectionPeer>,
    /// BLE is enabled. The value survives host restarts.
    ble: bool,
    /// The host may be scanning at the application's request.
    scanning: bool,
    /// An incoming offer the host has not yet been told to decline.
    decline: Option<u32>,
}
fn push<T>(values: &mut Vec<T>, value: T, limit: usize) -> Result<(), Error> {
    if values.len() == limit {
        return Err(Error::Capacity);
    }
    values.try_reserve(1).map_err(|_| Error::Capacity)?;
    values.push(value);
    Ok(())
}
fn compile(maps: &[ReportMap]) -> Result<Vec<Descriptor>, Error> {
    let mut descriptors = Vec::new();
    descriptors
        .try_reserve_exact(maps.len())
        .map_err(|_| Error::Capacity)?;
    for (i, map) in maps.iter().enumerate() {
        descriptors.push(Descriptor::from_slice(ServiceId(i as u16), &map.0)?);
    }
    Ok(descriptors)
}
impl<H: Host> Backend<H> {
    pub fn new(host: H, now: fn() -> u64) -> Result<Self, Error> {
        let mut events = VecDeque::new();
        events
            .try_reserve_exact(EVENTS)
            .map_err(|_| Error::Capacity)?;
        Ok(Self {
            host,
            now,
            ready: false,
            sequence: 0,
            links: core::array::from_fn(|_| None),
            events,
            incoming: None,
            reconnect: Vec::new(),
            wanted: Vec::new(),
            ble: true,
            scanning: false,
            decline: None,
        })
    }
    fn open(
        &mut self,
        id: LinkId,
        target: ConnectionPeer,
        pairing: bool,
        attempt: Option<u32>,
        layout: Option<&Layout>,
    ) -> Result<(), Error> {
        let peer = target.peer;
        if !self.ready {
            return Err(Error::RadioUnavailable);
        }
        if peer.transport != Transport::Ble || !self.ble {
            return Err(Error::UnsupportedTransport);
        }
        let slot = usize::from(id.slot);
        if id.generation == 0 || slot >= cordial_core::devices::ACTIVE_CONNECTIONS {
            return Err(Error::InvalidArgs);
        }
        if self.links[slot].is_some()
            || self
                .links
                .iter()
                .flatten()
                .any(|l| !matches!(l.stage, Stage::Ready) || (!l.closing && l.peer == peer))
        {
            return Err(Error::Busy);
        }
        let bonds = self.host.bonds()?;
        if !pairing && !bonds.contains(&peer) {
            return Err(Error::AuthenticationFailed);
        }
        let cached = layout.filter(|_| !pairing).and_then(|layout| {
            let handles = layout.table.as_ref()?.interpret().ok()?;
            if handles.services.len() != layout.maps.len()
                || layout.maps.iter().any(|map| map.0.is_empty())
            {
                return None;
            }
            let descriptors = compile(&layout.maps).ok()?;
            Some((layout.clone(), descriptors, handles))
        });
        let token = self.sequence()?;
        if let Some(attempt) = attempt {
            self.host.incoming(attempt, Some(token))?;
        } else {
            self.host.connect(token, target, pairing)?;
        }
        let saved = cached.is_some();
        let (layout, descriptors, handles) = match cached {
            Some((layout, descriptors, handles)) => (layout, descriptors, Some(handles)),
            None => (Layout::default(), Vec::new(), None),
        };
        let mut link = Link {
            id,
            token,
            peer,
            pairing,
            adopted: !pairing,
            secured: false,
            bonded: false,
            closing: false,
            unsent: false,
            error: None,
            deadline: (self.now)().saturating_add(SETUP_TIMEOUT),
            max_output: 20,
            existing_bonds: if pairing { bonds } else { Vec::new() },
            stage: Stage::Security,
            services: Vec::new(),
            reports: Vec::new(),
            setup: setup::Discovery::default(),
            change_handle: layout
                .table
                .as_ref()
                .and_then(|t| t.service_changed())
                .map(|c| c.0),
            layout,
            descriptors,
            saved,
            verify: None,
            verified_maps: Vec::new(),
            verify_yield: false,
            early_changes: Vec::new(),
            early_change_lost: false,
            invalidated: false,
            rediscover: false,
            features_checked: false,
            early: VecDeque::new(),
            pending: None,
            info: information::Information::default(),
        };
        if let Some(handles) = handles {
            link.use_handles(handles);
        }
        self.host.watch_change(token, link.change_handle);
        self.links[slot] = Some(link);
        Ok(())
    }
    /// Gives the host the application's accept list while BLE is enabled, and
    /// an empty one while it is disabled.
    fn apply_reconnect(&mut self) -> Result<(), Error> {
        let peers: &[ConnectionPeer] = if self.ble { &self.wanted } else { &[] };
        if peers == self.reconnect.as_slice() {
            return Ok(());
        }
        self.host.reconnect(peers)?;
        self.reconnect = peers.to_vec();
        Ok(())
    }
    /// Brings the host in line with the requested transport state: the
    /// application's accept list while BLE is enabled, and while it is
    /// disabled an empty accept list, no scan, no offer, and no open link.
    /// Every step is attempted; the first failure is returned and the step is
    /// retried by the next call.
    fn reconcile(&mut self) -> Result<(), Error> {
        let mut result = self.apply_reconnect();
        if !self.ble
            && let Some((attempt, _)) = self.incoming.take()
        {
            self.decline = Some(attempt);
        }
        if let Some(attempt) = self.decline {
            match self.host.incoming(attempt, None) {
                Ok(()) => self.decline = None,
                Err(error) => result = result.and(Err(error)),
            }
        }
        if self.ble {
            return result;
        }
        if self.scanning {
            match self.host.scan(0, false) {
                Ok(()) => self.scanning = false,
                Err(error) => result = result.and(Err(error)),
            }
        }
        for slot in 0..self.links.len() {
            if let Some(id) = self.links[slot]
                .as_ref()
                .filter(|l| !l.closing)
                .map(|l| l.id)
            {
                Bluetooth::disconnect(self, id);
            }
        }
        result
    }
    pub fn start(&mut self) -> Result<(), Error> {
        self.host.start()
    }
    pub fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }
    fn sequence(&mut self) -> Result<u32, Error> {
        self.sequence = self.sequence.checked_add(1).ok_or(Error::Capacity)?;
        Ok(self.sequence)
    }
    fn slot(&self, id: LinkId) -> Result<usize, Error> {
        let slot = usize::from(id.slot);
        self.links
            .get(slot)
            .and_then(Option::as_ref)
            .filter(|l| l.id == id)
            .map(|_| slot)
            .ok_or(Error::NotConnected)
    }
    fn close(&mut self, link: &mut Link, error: Error) {
        if !link.closing {
            if self.ready && matches!(link.stage, Stage::InputReady) && link.descriptors.is_empty()
            {
                self.events.push_back(Event::SetupFailed {
                    link: link.id,
                    error,
                });
            }
            link.error = Some(error);
            link.closing = true;
            link.early = VecDeque::new();
            self.send_disconnect(link);
        }
    }
    /// A request the host cannot queue now is retried from `poll`. The link
    /// stays closing meanwhile, so no later event admits it.
    fn send_disconnect(&mut self, link: &mut Link) {
        if let Some(pending) = &mut link.pending {
            pending.data = Vec::new();
        }
        link.unsent = self.host.disconnect(link.token).is_err();
    }
    pub async fn poll(&mut self) {
        if self.ready || self.decline.is_some() {
            // Failures are retried on the next poll.
            let _ = self.reconcile();
        }
        // Pairing security can emit both an observation and a newly saved bond.
        while self.events.len() + 2 <= EVENTS {
            let Some(event) = self.host.next_event() else {
                break;
            };
            self.event(event).await;
        }
        for slot in 0..self.links.len() {
            if let Some(mut link) = self.links[slot].take() {
                if link.closing && link.unsent {
                    self.send_disconnect(&mut link);
                }
                if !link.closing
                    && !matches!(link.stage, Stage::Ready)
                    && (self.now)() >= link.deadline
                {
                    self.close(&mut link, Error::Timeout);
                }
                if !link.closing
                    && link.rediscover
                    && link.secured
                    && link.adopted
                    && link.pending.is_none()
                {
                    link.rediscover = false;
                    if let Err(error) = self.discover(&mut link) {
                        self.close(&mut link, error);
                    }
                }
                if !link.closing
                    && let Err(error) = self.flush(&mut link)
                {
                    self.close(&mut link, error);
                }
                if self.events.len() + 2 <= EVENTS {
                    self.information_poll(&mut link);
                }
                self.verify_poll(&mut link);
                self.links[slot] = Some(link);
            }
        }
    }
    async fn event(&mut self, mut event: NativeEvent) {
        let (token, request) = match &mut event {
            NativeEvent::Incoming { attempt, peer } => {
                if !self.ble || self.incoming.is_some() {
                    self.decline = Some(*attempt);
                    // A failed decline is retried on the next poll.
                    let _ = self.reconcile();
                    return;
                }
                self.incoming = Some((*attempt, *peer));
                self.events.push_back(Event::Incoming {
                    attempt: *attempt,
                    peer: *peer,
                });
                return;
            }
            NativeEvent::Ready => {
                // The restarted host holds no accept list, scan, or offer.
                self.reconnect.clear();
                // The application recomputes the accept list after restoring bonds.
                self.wanted.clear();
                self.scanning = false;
                self.decline = None;
                self.ready = true;
                self.events.push_back(Event::Ready);
                return;
            }
            NativeEvent::Restarting(error) => {
                self.ready = false;
                if let Some((attempt, _)) = self.incoming.take() {
                    self.decline = Some(attempt);
                    let _ = self.reconcile();
                }
                self.events.retain(|e| !matches!(e, Event::Incoming { .. }));
                // A submitted CONNECT may still be waiting on the host's
                // queue when reset retires its own links. Cancel it too.
                for slot in 0..self.links.len() {
                    if let Some(mut link) = self.links[slot].take() {
                        self.close(&mut link, *error);
                        self.links[slot] = Some(link);
                    }
                }
                self.events.push_back(Event::Restarting(*error));
                return;
            }
            NativeEvent::Failed(error) => {
                self.ready = false;
                if let Some((attempt, _)) = self.incoming.take() {
                    self.decline = Some(attempt);
                    let _ = self.reconcile();
                }
                self.events.retain(|e| !matches!(e, Event::Incoming { .. }));
                for slot in 0..self.links.len() {
                    if let Some(mut link) = self.links[slot].take() {
                        self.close(&mut link, *error);
                        self.links[slot] = Some(link);
                    }
                }
                self.events.push_back(Event::Failed(*error));
                return;
            }
            NativeEvent::Found {
                scan,
                address,
                peer,
                connectable,
                kind,
                name,
                rssi,
            } => {
                self.events.push_back(Event::Found {
                    scan: *scan,
                    address: *address,
                    peer: *peer,
                    connectable: *connectable,
                    kind: *kind,
                    name: core::mem::take(name),
                    rssi: Some(*rssi),
                });
                return;
            }
            NativeEvent::CacheCandidate { peer, handle } => {
                self.cache_candidate(*peer, *handle);
                return;
            }
            NativeEvent::Connected { token, .. }
            | NativeEvent::Security { token, .. }
            | NativeEvent::Prompt { token, .. }
            | NativeEvent::Disconnected { token, .. }
            | NativeEvent::CacheChanged { token, .. }
            | NativeEvent::Notification { token, .. } => (Some(*token), None),
            NativeEvent::Include { request, .. }
            | NativeEvent::Service { request, .. }
            | NativeEvent::Characteristic { request, .. }
            | NativeEvent::Descriptor { request, .. }
            | NativeEvent::Data { request, .. }
            | NativeEvent::DatabaseOutOfSync { request }
            | NativeEvent::Complete { request, .. } => (None, Some(*request)),
        };
        let Some(slot) = self.links.iter().position(|l| {
            l.as_ref().is_some_and(|l| {
                token == Some(l.token)
                    || l.pending
                        .as_ref()
                        .is_some_and(|p| Some(p.request) == request)
            })
        }) else {
            if let NativeEvent::CacheChanged { peer, .. } = event {
                self.cold_change(peer, CacheChange::Confirmed);
            }
            return;
        };
        let mut link = self.links[slot].take().unwrap();
        if let NativeEvent::Disconnected { error, .. } = event {
            let mut error = link.error.or(error);
            if link.pairing && !link.adopted {
                // One pairing procedure is admitted at a time. The native host
                // publishes its current identities before Disconnected, even
                // if cancellation preceded the security/MTU completion. Remove
                // only bonds created by this attempt, not its temporary OTA
                // address and never a bond that existed before it started.
                match self.host.bonds() {
                    Ok(bonds) => {
                        for peer in bonds {
                            if !link.existing_bonds.contains(&peer)
                                && self.host.forget(peer).await.is_err()
                            {
                                error = Some(Error::StorageFailed);
                            }
                        }
                    }
                    Err(_) => error = Some(Error::StorageFailed),
                }
            }
            self.events.push_back(Event::Disconnected {
                link: link.id,
                error,
            });
            return;
        }
        if let NativeEvent::CacheChanged { revision, peer, .. } = event {
            self.link_cache_change(&mut link, peer);
            self.host.acknowledge_change(link.token, revision);
        } else if matches!(event, NativeEvent::DatabaseOutOfSync { .. }) {
            link.pending = None;
            let peer = link.peer;
            self.link_cache_change(&mut link, peer);
        } else if let NativeEvent::Notification {
            handle,
            data,
            early,
            ..
        } = &event
            && link.change_handle == Some(*handle)
        {
            // The native stack can confirm an indication before a requested
            // disconnect finishes. The next link must not reuse that cache.
            if !early && native::service_changed(data.bytes()) {
                let peer = link.peer;
                self.link_cache_change(&mut link, peer);
            }
        } else if link.closing {
            if matches!(event, NativeEvent::Complete { .. }) {
                link.pending = None;
            }
        } else if let Err(error) = self.link_event(&mut link, event) {
            self.close(&mut link, error);
        }
        self.links[slot] = Some(link);
    }
    fn cache_candidate(&mut self, peer: Peer, handle: Option<u16>) {
        if let Some(slot) = self.links.iter().position(|link| {
            link.as_ref()
                .is_some_and(|link| link.peer == peer && !link.closing)
        }) {
            let mut link = self.links[slot].take().unwrap();
            if link.change_handle.is_some() && (handle.is_none() || handle == link.change_handle) {
                self.invalidate(&mut link);
            } else {
                if matches!(link.stage, Stage::Setup) {
                    Self::remember_change(&mut link, handle);
                }
                self.cold_change(peer, CacheChange::Candidate(handle));
            }
            self.links[slot] = Some(link);
        } else {
            self.cold_change(peer, CacheChange::Candidate(handle));
        }
    }
    fn link_cache_change(&mut self, link: &mut Link, peer: Peer) {
        if link.closing {
            // The application can drop the link before the host finishes closing it.
            self.cold_change(peer, CacheChange::Confirmed);
        } else {
            self.invalidate(link);
        }
    }
    fn cold_change(&mut self, peer: Peer, change: CacheChange) {
        let position = self
            .events
            .iter()
            .position(|e| matches!(e, Event::Incoming { peer: offered, .. } if *offered == peer))
            .unwrap_or(self.events.len());
        self.events
            .insert(position, Event::PeerCacheChange { peer, change });
    }
    fn remember_change(link: &mut Link, handle: Option<u16>) {
        if link.setup.change_known || link.rediscover {
            return;
        }
        match handle {
            Some(handle) if link.early_changes.contains(&handle) => {}
            Some(handle) if push(&mut link.early_changes, handle, EARLY).is_ok() => {}
            _ => link.early_change_lost = true,
        }
    }
    fn link_event(&mut self, link: &mut Link, event: NativeEvent) -> Result<(), Error> {
        let attribute = matches!(
            &event,
            NativeEvent::Service { .. }
                | NativeEvent::Include { .. }
                | NativeEvent::Characteristic { .. }
                | NativeEvent::Descriptor { .. }
                | NativeEvent::Data { .. }
                | NativeEvent::Complete { .. }
        );
        // Let the host finish its one in-flight ATT procedure before replacing
        // the table. Its rows, result, and any input no longer apply.
        if link.rediscover && attribute {
            if matches!(event, NativeEvent::Complete { .. }) {
                link.pending = None;
            }
            return Ok(());
        }
        match link.pending.as_ref().map(|p| p.operation) {
            Some(Operation::Information) if attribute => {
                self.information_event(link, event);
                return Ok(());
            }
            Some(Operation::Setup(step)) if attribute => {
                return self.setup_event(link, step, event);
            }
            Some(Operation::Verify(index)) if attribute => {
                return self.verify_event(link, index, event);
            }
            _ => {}
        }
        match event {
            NativeEvent::Connected { max_output, .. } => {
                link.max_output = usize::from(max_output).min(hid::REPORT_BYTES);
            }
            NativeEvent::Security {
                identity, security, ..
            } => {
                if security.encrypted != Some(true)
                    || security.bonded != Some(true)
                    || ((link.adopted || link.bonded) && link.peer != identity)
                {
                    return Err(Error::AuthenticationFailed);
                }
                self.events.push_back(Event::Security {
                    link: link.id,
                    security,
                });
                link.peer = identity;
                link.secured = true;
                if link.pairing && !link.bonded {
                    link.bonded = true;
                    self.events.push_back(Event::Bonded {
                        link: link.id,
                        identity,
                    });
                } else if link.adopted && !link.rediscover && matches!(link.stage, Stage::Security)
                {
                    self.begin_setup(link)?;
                }
            }
            NativeEvent::Prompt { method, value, .. } => {
                if !link.pairing || link.adopted {
                    return Err(Error::AuthenticationFailed);
                }
                self.events.push_back(Event::Prompt {
                    link: link.id,
                    method,
                    value,
                });
            }
            NativeEvent::Service { .. }
            | NativeEvent::Include { .. }
            | NativeEvent::Characteristic { .. }
            | NativeEvent::Descriptor { .. } => return Err(Error::UnsupportedHid),
            NativeEvent::Data { offset, data, .. } => {
                let pending = link.pending.as_mut().unwrap();
                pending.append(offset, data.bytes(), hid::REPORT_BYTES)?;
            }
            NativeEvent::Complete { result, .. } => {
                let pending = link.pending.take().unwrap();
                match pending.operation {
                    Operation::Information | Operation::Setup(_) | Operation::Verify(_) => {
                        unreachable!()
                    }
                    Operation::Write(id) => self.events.push_back(Event::Written { id, result }),
                    Operation::Read { id, report } => {
                        let result = result.and_then(|()| {
                            InputReport::new(
                                link.id,
                                ServiceId(report.service),
                                report.id,
                                &pending.data,
                            )
                        });
                        self.events.push_back(Event::Read {
                            id,
                            report_type: report.kind,
                            result,
                        });
                    }
                }
            }
            NativeEvent::Notification {
                handle,
                data,
                early,
                ..
            } if link.adopted => {
                self.notification(link, handle, data.bytes(), early)?;
            }
            _ => {}
        }
        Ok(())
    }
    /// Notifications are routed in arrival order. Until the link is Ready, or
    /// while the event queue is full, they wait in a small buffer that drops
    /// its oldest entry when full.
    fn notification(
        &mut self,
        link: &mut Link,
        handle: u16,
        bytes: &[u8],
        early: bool,
    ) -> Result<(), Error> {
        if !early && matches!(link.stage, Stage::Setup) && native::service_changed(bytes) {
            Self::remember_change(link, Some(handle));
        }
        if link.invalidated && !matches!(link.stage, Stage::InputReady) {
            return Ok(());
        }
        if matches!(link.stage, Stage::InputReady | Stage::Ready) {
            self.flush(link)?;
            if link.early.is_empty()
                && self.room_for_input(link)
                && link.input_binding_ready(handle)
            {
                return self.route(link, handle, bytes);
            }
        }
        if link.early.len() == EARLY {
            link.early.pop_front();
        }
        let mut copy = Vec::new();
        if link.early.try_reserve(1).is_ok() && copy.try_reserve_exact(bytes.len()).is_ok() {
            copy.extend_from_slice(bytes);
            link.early.push_back((handle, copy.into_boxed_slice()));
        }
        Ok(())
    }
    fn invalidate(&mut self, link: &mut Link) {
        let id = link.id;
        self.events.retain(|event| match event {
            Event::Input(report) => report.link != id,
            Event::Connected { link, .. }
            | Event::InputReady { link, .. }
            | Event::SubscriptionsReady { link, .. }
            | Event::Layout { link, .. }
            | Event::Information { link, .. } => *link != id,
            Event::Read { id: write, .. } | Event::Written { id: write, .. } => write.link != id,
            _ => true,
        });
        if !link.invalidated {
            self.events.push_back(Event::LayoutInvalidated { link: id });
            link.invalidated = true;
        }
        if matches!(link.stage, Stage::Ready) {
            link.deadline = (self.now)().saturating_add(SETUP_TIMEOUT);
        }
        link.stage = Stage::Setup;
        link.rediscover = true;
        link.early.clear();
        link.early_changes.clear();
        link.early_change_lost = false;
        link.verify = None;
        link.verified_maps = Vec::new();
        link.verify_yield = false;
    }
    fn flush(&mut self, link: &mut Link) -> Result<(), Error> {
        while matches!(link.stage, Stage::InputReady | Stage::Ready) && self.room_for_input(link) {
            if link
                .early
                .front()
                .is_some_and(|(handle, _)| !link.input_binding_ready(*handle))
            {
                break;
            }
            let Some((handle, bytes)) = link.early.pop_front() else {
                break;
            };
            self.route(link, handle, &bytes)?;
        }
        Ok(())
    }
    fn room_for_input(&self, link: &Link) -> bool {
        self.events.len() + usize::from(!link.descriptors.is_empty()) < EVENTS
    }
    fn route(&mut self, link: &mut Link, handle: u16, bytes: &[u8]) -> Result<(), Error> {
        if link.change_handle == Some(handle) || self.information_notification(link, handle, bytes)
        {
            return Ok(());
        }
        if let Some(report) = link
            .reports
            .iter()
            .find(|r| r.value == handle && r.kind != ReportType::Output)
            .copied()
        {
            if !link.descriptors.is_empty() {
                self.publish_input(link, None);
            }
            self.events.push_back(Event::Input(InputReport::new(
                link.id,
                ServiceId(report.service),
                report.id,
                bytes,
            )?));
        }
        Ok(())
    }
    fn report(
        &self,
        id: WriteId,
        service: ServiceId,
        kind: ReportType,
        report_id: Option<u8>,
    ) -> Result<(usize, LayoutReport), Error> {
        let slot = self.slot(id.link)?;
        let link = self.links[slot].as_ref().unwrap();
        if link.closing || !matches!(link.stage, Stage::Ready | Stage::InputReady) {
            return Err(Error::NotConnected);
        }
        if !matches!(link.stage, Stage::Ready) || link.pending.is_some() {
            return Err(Error::Busy);
        }
        let report = *link
            .reports
            .iter()
            .find(|r| r.service == service.0 && r.kind == kind && r.id == report_id.unwrap_or(0))
            .ok_or(Error::UnsupportedHid)?;
        Ok((slot, report))
    }
}
impl<H: Host> Bluetooth for Backend<H> {
    fn refresh_info(&mut self, id: LinkId) -> Result<(), Error> {
        let slot = self.slot(id)?;
        let link = self.links[slot].as_mut().unwrap();
        link.info.refresh();
        Ok(())
    }
    fn info_busy(&self, id: LinkId) -> bool {
        self.slot(id).ok().is_some_and(|s| {
            let link = self.links[s].as_ref().unwrap();
            matches!(link.stage, Stage::Ready) && link.info.busy()
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            classic: false,
            ble: true,
            ble_scan_and_connect: self.host.scan_and_connect(),
        }
    }
    fn bond_capacity(&self, transport: Transport) -> usize {
        if transport == Transport::Ble {
            self.host.bond_capacity()
        } else {
            0
        }
    }
    fn scan(&mut self, id: u64, classic: bool, ble: bool) -> Result<(), Error> {
        if classic || (ble && !self.ble) {
            return Err(Error::UnsupportedTransport);
        }
        if !self.ready {
            return Err(Error::RadioUnavailable);
        }
        self.host.scan(id, ble)?;
        self.scanning = ble;
        Ok(())
    }
    fn reconnect(&mut self, peers: &[ConnectionPeer]) -> Result<(), Error> {
        if peers != self.wanted {
            self.wanted = peers.to_vec();
        }
        self.apply_reconnect()
    }
    fn set_transport(&mut self, transport: Transport, enabled: bool) -> Result<(), Error> {
        if transport != Transport::Ble {
            return Ok(());
        }
        self.ble = enabled;
        match self.reconcile() {
            // The host's command queue is full; poll retries.
            Err(Error::Busy | Error::Capacity) => Ok(()),
            result => result,
        }
    }
    fn connect(
        &mut self,
        id: LinkId,
        peer: ConnectionPeer,
        pairing: bool,
        layout: Option<&Layout>,
    ) -> Result<(), Error> {
        if let Some((attempt, _)) = self.incoming.take() {
            self.host.incoming(attempt, None)?;
        }
        self.open(id, peer, pairing, None, layout)
    }
    fn incoming(
        &mut self,
        attempt: u32,
        id: Option<LinkId>,
        layout: Option<&Layout>,
    ) -> Result<(), Error> {
        let Some((pending, peer)) = self.incoming else {
            return Err(Error::NotConnected);
        };
        if pending != attempt {
            return Err(Error::NotConnected);
        }
        self.incoming = None;
        if let Some(id) = id {
            if let Err(error) = self.open(id, peer.into(), false, Some(attempt), layout) {
                self.host.incoming(attempt, None)?;
                return Err(error);
            }
            Ok(())
        } else {
            self.host.incoming(attempt, None)
        }
    }
    fn disconnect(&mut self, id: LinkId) {
        if let Ok(slot) = self.slot(id) {
            let mut link = self.links[slot].take().unwrap();
            if !link.closing {
                link.closing = true;
                link.early = VecDeque::new();
                self.send_disconnect(&mut link);
            }
            self.links[slot] = Some(link);
        }
    }
    fn adopt(&mut self, id: LinkId) -> Result<(), Error> {
        let slot = self.slot(id)?;
        let mut link = self.links[slot].take().unwrap();
        let result = if link.closing || !link.bonded || !link.secured {
            Err(Error::NotConnected)
        } else {
            if let Err(error) = self.host.adopt(link.token) {
                self.links[slot] = Some(link);
                return Err(error);
            }
            (if link.rediscover {
                Ok(())
            } else {
                self.begin_setup(&mut link)
            })
            .map(|()| {
                link.adopted = true;
            })
        };
        self.links[slot] = Some(link);
        result
    }
    fn promote(&mut self, id: LinkId) {
        if let Ok(slot) = self.slot(id) {
            let link = self.links[slot].as_mut().unwrap();
            self.host.promote(link.token);
            link.pairing = false;
        }
    }
    fn pair_reply(
        &mut self,
        id: LinkId,
        method: PromptMethod,
        accept: bool,
        value: Option<&str>,
    ) -> Result<(), Error> {
        let link = self.links[self.slot(id)?].as_ref().unwrap();
        if !link.pairing || link.adopted || link.closing {
            return Err(Error::StalePrompt);
        }
        self.host.pair_reply(link.token, method, accept, value)
    }
    fn can_write(&self, id: LinkId) -> bool {
        self.slot(id).ok().is_some_and(|s| {
            self.links[s].as_ref().is_some_and(|l| {
                !l.closing && matches!(l.stage, Stage::Ready) && l.pending.is_none()
            })
        })
    }
    fn write(
        &mut self,
        id: WriteId,
        service: ServiceId,
        kind: ReportType,
        report_id: Option<u8>,
        payload: &[u8],
    ) -> Result<(), Error> {
        if payload.len() > hid::REPORT_BYTES {
            return Err(Error::InputOverflow);
        }
        let (slot, report) = self.report(id, service, kind, report_id)?;
        if report.properties & 0x0c == 0 {
            return Err(Error::UnsupportedHid);
        }
        let request = self.sequence()?;
        let link = self.links[slot].as_mut().unwrap();
        if report.properties & 0x08 == 0 && payload.len() > link.max_output {
            return Err(Error::HidReportTooLarge);
        }
        self.host.write(
            link.token,
            request,
            report.value,
            payload,
            // Output reports use the HID Data Output path when advertised.
            // HID++ still validates its own response and setting readback.
            report.properties & 0x08 != 0
                && (kind != ReportType::Output
                    || report.properties & 0x04 == 0
                    || payload.len() > link.max_output),
        )?;
        link.pending = Some(Pending {
            request,
            operation: Operation::Write(id),
            data: Vec::new(),
        });
        Ok(())
    }
    fn read(
        &mut self,
        id: WriteId,
        service: ServiceId,
        kind: ReportType,
        report_id: Option<u8>,
    ) -> Result<(), Error> {
        let (slot, report) = self.report(id, service, kind, report_id)?;
        if report.properties & 0x02 == 0 {
            return Err(Error::UnsupportedHid);
        }
        let request = self.sequence()?;
        let link = self.links[slot].as_mut().unwrap();
        self.host.read(link.token, request, report.value, false)?;
        link.pending = Some(Pending {
            request,
            operation: Operation::Read { id, report },
            data: Vec::new(),
        });
        Ok(())
    }
    async fn import_bond(&mut self, bond: &cordial_core::bonds::Bond) -> Result<(), Error> {
        self.host.import_bond(bond).await
    }
    async fn export_bond(&mut self, peer: Peer) -> Result<cordial_core::bonds::Bond, Error> {
        self.host.export_bond(peer).await
    }
    async fn bonds(&mut self) -> Result<Vec<Peer>, Error> {
        self.host.bonds()
    }
    async fn forget(&mut self, peer: Peer) -> Result<(), Error> {
        if self.links.iter().flatten().any(|l| l.peer == peer) {
            return Err(Error::Busy);
        }
        self.host.forget(peer).await
    }
}

impl<H: Host> cordial_core::bluetooth::EventSource for Backend<H> {
    async fn poll(&mut self) {
        Backend::poll(self).await;
    }
    fn next_event(&mut self) -> Option<Event> {
        Backend::next_event(self)
    }
    async fn changed(&self) {
        self.host.changed().await;
    }
}
