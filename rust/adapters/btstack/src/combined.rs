//! Classic HID and HID-over-GATT share one BTstack radio and application slot space.
pub use super::State;
use super::*;
use cordial_core::{
    bluetooth::{Bluetooth, Capabilities, Event as AppEvent, EventSource, Layout, ReportType},
    devices::ACTIVE_CONNECTIONS,
    link::{LinkId, ServiceId, WriteId},
};

pub struct Backend<S: 'static> {
    state: &'static State<S>,
    ble: cordial_ble_hid::Backend<Host<S>>,
    links: [Option<(LinkId, Transport)>; ACTIVE_CONNECTIONS],
    pairing: Option<LinkId>,
    ble_offer: Option<u32>,
    enabled: [bool; 2],
}
impl<S: RecordStore> Backend<S> {
    /// # Safety
    /// Initialize one BTstack owner per boot, and call it only on its owner task.
    pub unsafe fn new(
        state: &'static State<S>,
        chipset: Option<&'static sys::btstack_chipset_t>,
    ) -> Self {
        let host = unsafe { Host::new(state, chipset) };
        Self {
            state,
            ble: cordial_ble_hid::Backend::new(host, state.core.now)
                .expect("Bluetooth profile allocation"),
            links: [None; ACTIVE_CONNECTIONS],
            pairing: None,
            ble_offer: None,
            enabled: [false, true],
        }
    }
    pub fn start(&mut self, address: Option<[u8; 6]>) -> Result<(), Error> {
        if let Some(mut address) = address {
            unsafe {
                sys::hci_set_bd_addr(address.as_mut_ptr());
            }
        }
        self.ble.start()
    }
    pub async fn poll(&mut self) {
        self.state.poll();
        self.ble.poll().await;
    }
    pub fn next_event(&mut self) -> Option<AppEvent> {
        #[cfg(feature = "classic")]
        let classic = self.state.core.inner.borrow_mut().classic.pop();
        #[cfg(not(feature = "classic"))]
        let classic = None;
        let event = classic.or_else(|| self.ble.next_event())?;
        if self.state.core.inner.borrow().failed
            && !matches!(
                event,
                AppEvent::Failed(_)
                    | AppEvent::Restarting(_)
                    | AppEvent::LayoutInvalidated { .. }
                    | AppEvent::PeerCacheChange { .. }
            )
        {
            if let AppEvent::Incoming { attempt, peer } = event {
                if peer.transport == Transport::Ble {
                    let _ = self.ble.incoming(attempt, None, None);
                } else {
                    #[cfg(feature = "classic")]
                    let _ = self.state.core.inner.borrow_mut().classic.incoming(
                        attempt,
                        None,
                        None,
                        &self.state.core,
                    );
                }
            }
            return self.next_event();
        }
        match &event {
            AppEvent::Failed(_) | AppEvent::Restarting(_) => self.ble_offer = None,
            AppEvent::Disconnected { link, .. } => {
                if self
                    .links
                    .get(usize::from(link.slot))
                    .is_some_and(|l| l.is_some_and(|(id, _)| id == *link))
                {
                    self.links[usize::from(link.slot)] = None;
                }
                if self.pairing == Some(*link) {
                    self.pairing = None;
                }
            }
            AppEvent::Incoming { attempt, peer } if peer.transport == Transport::Ble => {
                self.ble_offer = Some(*attempt)
            }
            _ => {}
        }
        Some(event)
    }
    pub fn timeout_ms(&self) -> u32 {
        self.state.timeout_ms()
    }
    fn host(&self) -> Host<S> {
        Host { state: self.state }
    }
    fn checked(&self) -> Result<(), Error> {
        self.host().checked()
    }
    fn route(&self, id: LinkId) -> Result<Transport, Error> {
        self.links
            .get(usize::from(id.slot))
            .and_then(|l| *l)
            .filter(|(link, _)| *link == id)
            .map(|(_, t)| t)
            .ok_or(Error::NotConnected)
    }
    fn available(&self, id: LinkId) -> Result<(), Error> {
        if id.generation == 0 || usize::from(id.slot) >= self.links.len() {
            return Err(Error::InvalidArgs);
        }
        if self.links[usize::from(id.slot)].is_some() {
            return Err(Error::Busy);
        }
        Ok(())
    }
}
impl<S: RecordStore> Bluetooth for Backend<S> {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            classic: cfg!(feature = "classic"),
            ble: true,
            ble_scan_and_connect: self.host().scan_and_connect(),
        }
    }
    fn bond_capacity(&self, transport: Transport) -> usize {
        crate::bond_db::capacity(if transport == Transport::Classic {
            1
        } else {
            2
        })
    }
    fn reconnect(&mut self, peers: &[ConnectionPeer]) -> Result<(), Error> {
        self.checked()?;
        self.ble.reconnect(peers)
    }
    fn set_transport(&mut self, transport: Transport, enabled: bool) -> Result<(), Error> {
        self.checked()?;
        if enabled && !self.capabilities().supports(transport) {
            return Err(Error::UnsupportedTransport);
        }
        if transport == Transport::Ble {
            self.ble.set_transport(transport, enabled)?;
        }
        #[cfg(feature = "classic")]
        if transport == Transport::Classic {
            self.state
                .core
                .inner
                .borrow_mut()
                .classic
                .set_enabled(enabled, &self.state.core);
        }
        self.enabled[usize::from(transport == Transport::Ble)] = enabled;
        Ok(())
    }
    fn scan(&mut self, id: u64, classic: bool, ble: bool) -> Result<(), Error> {
        self.checked()?;
        if (classic && !self.enabled[0]) || (ble && !self.enabled[1]) {
            return Err(Error::UnsupportedTransport);
        }
        self.ble.scan(id, false, ble)?;
        #[cfg(feature = "classic")]
        self.state.core.inner.borrow_mut().classic.scan(classic);
        Ok(())
    }
    fn connect(
        &mut self,
        link: LinkId,
        target: ConnectionPeer,
        pairing: bool,
        layout: Option<&Layout>,
    ) -> Result<(), Error> {
        self.checked()?;
        if !self.enabled[usize::from(target.peer.transport == Transport::Ble)] {
            return Err(Error::UnsupportedTransport);
        }
        self.available(link)?;
        if pairing && self.pairing.is_some() {
            return Err(Error::Busy);
        }
        match target.peer.transport {
            Transport::Ble => self.ble.connect(link, target, pairing, layout)?,
            Transport::Classic => {
                #[cfg(feature = "classic")]
                {
                    let mut r = self.state.core.inner.borrow_mut();
                    r.healthy()?;
                    if (r.serialize_initiation && r.direct.is_some())
                        || (pairing && r.links.iter().flatten().any(|l| l.pairing && !l.adopted))
                    {
                        return Err(Error::Busy);
                    }
                    if pairing && r.links.iter().flatten().any(|l| l.pairing) {
                        return Err(Error::Capacity);
                    }
                    r.classic
                        .connect(link, target.peer, pairing, layout, &self.state.core)?;
                    r.begin_classic(&self.state.core);
                }
                #[cfg(not(feature = "classic"))]
                return Err(Error::UnsupportedTransport);
            }
        }
        self.links[usize::from(link.slot)] = Some((link, target.peer.transport));
        if pairing {
            self.pairing = Some(link);
        }
        // Native admission may queue HCI immediately, before the next application poll.
        self.state.poll();
        Ok(())
    }
    fn incoming(
        &mut self,
        attempt: u32,
        accept: Option<LinkId>,
        layout: Option<&Layout>,
    ) -> Result<(), Error> {
        self.checked()?;
        if let Some(id) = accept {
            self.available(id)?;
        }
        let transport = if self.ble_offer == Some(attempt) {
            self.ble.incoming(attempt, accept, layout)?;
            self.ble_offer = None;
            Transport::Ble
        } else {
            #[cfg(feature = "classic")]
            {
                self.state.core.inner.borrow_mut().classic.incoming(
                    attempt,
                    accept,
                    layout,
                    &self.state.core,
                )?;
                Transport::Classic
            }
            #[cfg(not(feature = "classic"))]
            {
                return Err(Error::ConnectionFailed);
            }
        };
        if let Some(link) = accept {
            self.links[usize::from(link.slot)] = Some((link, transport));
        }
        Ok(())
    }
    fn disconnect(&mut self, link: LinkId) {
        match self.route(link) {
            Ok(Transport::Ble) => self.ble.disconnect(link),
            #[cfg(feature = "classic")]
            Ok(Transport::Classic) => {
                let mut r = self.state.core.inner.borrow_mut();
                if let Ok(i) = r.classic.slot(link) {
                    r.classic.close(i, &self.state.core);
                }
            }
            _ => {}
        }
    }
    fn adopt(&mut self, link: LinkId) -> Result<(), Error> {
        self.checked()?;
        match self.route(link)? {
            Transport::Ble => self.ble.adopt(link)?,
            Transport::Classic => {
                #[cfg(feature = "classic")]
                self.state
                    .core
                    .inner
                    .borrow_mut()
                    .classic
                    .adopt(link, &self.state.core)?;
                #[cfg(not(feature = "classic"))]
                return Err(Error::UnsupportedTransport);
            }
        }
        if self.pairing == Some(link) {
            self.pairing = None;
        }
        Ok(())
    }
    fn promote(&mut self, link: LinkId) {
        match self.route(link) {
            Ok(Transport::Ble) => self.ble.promote(link),
            #[cfg(feature = "classic")]
            Ok(Transport::Classic) => {
                let mut r = self.state.core.inner.borrow_mut();
                if let Ok(i) = r.classic.slot(link)
                    && let Some(l) = &mut r.classic.links[i]
                    && l.adopted
                {
                    l.pairing = false;
                }
            }
            _ => {}
        }
    }
    fn pair_reply(
        &mut self,
        link: LinkId,
        method: PromptMethod,
        accept: bool,
        value: Option<&str>,
    ) -> Result<(), Error> {
        self.checked()?;
        match self.route(link)? {
            Transport::Ble => self.ble.pair_reply(link, method, accept, value),
            Transport::Classic => {
                #[cfg(feature = "classic")]
                {
                    self.state.core.inner.borrow_mut().classic.reply(
                        link,
                        method,
                        accept,
                        value,
                        &self.state.core,
                    )
                }
                #[cfg(not(feature = "classic"))]
                {
                    Err(Error::UnsupportedTransport)
                }
            }
        }
    }
    fn refresh_info(&mut self, link: LinkId) -> Result<(), Error> {
        match self.route(link)? {
            Transport::Ble => self.ble.refresh_info(link),
            Transport::Classic => Err(Error::UnsupportedHid),
        }
    }
    fn info_busy(&self, link: LinkId) -> bool {
        self.route(link) == Ok(Transport::Ble) && self.ble.info_busy(link)
    }
    fn can_write(&self, link: LinkId) -> bool {
        if self.checked().is_err() {
            return false;
        }
        match self.route(link) {
            Ok(Transport::Ble) => self.ble.can_write(link),
            #[cfg(feature = "classic")]
            Ok(Transport::Classic) => self.state.core.inner.borrow().classic.can_write(link),
            _ => false,
        }
    }
    fn write(
        &mut self,
        id: WriteId,
        service: ServiceId,
        kind: ReportType,
        report_id: Option<u8>,
        payload: &[u8],
    ) -> Result<(), Error> {
        self.checked()?;
        match self.route(id.link)? {
            Transport::Ble => self.ble.write(id, service, kind, report_id, payload),
            Transport::Classic => {
                #[cfg(feature = "classic")]
                {
                    self.state.core.inner.borrow_mut().classic.control(
                        id,
                        service,
                        kind,
                        report_id,
                        Some(payload),
                        &self.state.core,
                    )
                }
                #[cfg(not(feature = "classic"))]
                {
                    Err(Error::UnsupportedTransport)
                }
            }
        }
    }
    fn read(
        &mut self,
        id: WriteId,
        service: ServiceId,
        kind: ReportType,
        report_id: Option<u8>,
    ) -> Result<(), Error> {
        self.checked()?;
        match self.route(id.link)? {
            Transport::Ble => self.ble.read(id, service, kind, report_id),
            Transport::Classic => {
                #[cfg(feature = "classic")]
                {
                    self.state.core.inner.borrow_mut().classic.control(
                        id,
                        service,
                        kind,
                        report_id,
                        None,
                        &self.state.core,
                    )
                }
                #[cfg(not(feature = "classic"))]
                {
                    Err(Error::UnsupportedTransport)
                }
            }
        }
    }
    async fn import_bond(&mut self, bond: &cordial_core::bonds::Bond) -> Result<(), Error> {
        self.host().import_bond(bond).await
    }
    async fn export_bond(&mut self, peer: Peer) -> Result<cordial_core::bonds::Bond, Error> {
        self.checked()?;
        if peer.transport == Transport::Ble {
            return self.host().export_bond(peer).await;
        }
        let mut bytes = [0; 145];
        let length = crate::bond_db::export(1, 0, &peer.address, &mut bytes)
            .ok_or(Error::AuthenticationFailed)?;
        self.checked()?;
        cordial_core::bonds::Bond::decode(&bytes[..length]).map_err(|_| Error::StorageFailed)
    }
    async fn bonds(&mut self) -> Result<Vec<Peer>, Error> {
        let peers = self.host().bonds()?;
        #[cfg(feature = "classic")]
        let peers = {
            let mut peers = peers;
            peers.extend(classic::bonds()?);
            peers
        };
        self.checked()?;
        Ok(peers)
    }
    async fn forget(&mut self, peer: Peer) -> Result<(), Error> {
        self.checked()?;
        if peer.transport == Transport::Ble {
            return self.host().forget(peer).await;
        }
        #[cfg(feature = "classic")]
        classic::forget(peer)?;
        #[cfg(not(feature = "classic"))]
        return Err(Error::UnsupportedTransport);
        #[cfg(feature = "classic")]
        self.checked()
    }
}
impl<S: RecordStore> EventSource for Backend<S> {
    async fn poll(&mut self) {
        Backend::poll(self).await;
    }
    fn next_event(&mut self) -> Option<AppEvent> {
        Backend::next_event(self)
    }
    async fn changed(&self) {
        self.state.changed().await;
    }
}

#[cfg(test)]
mod tests {
    use super::super::gap::tests::fixture::{Fixture, NOW, PEER, support};
    use super::*;
    use alloc::vec;
    use cordial_core::{
        application::{Application, Build},
        bluetooth::{CacheChange, DatabaseHash, DeviceKind, ReportMap},
        devices::Policy,
        gatt::{Attribute, Table},
        storage::record_key,
    };
    use embassy_futures::block_on;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn lifecycle_survives_event_queue_pressure() {
        let name = "native::combined::tests::lifecycle_survives_event_queue_pressure";
        if std::env::var_os("CORDIAL_COMBINED_PRESSURE").is_none() {
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", name])
                    .env("CORDIAL_COMBINED_PRESSURE", "1")
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        }

        let mut f = Fixture::new(Some(true));
        f.bond(PEER);
        let state = f.state;
        let core = &state.core;
        let mut radio = Backend {
            state,
            ble: cordial_ble_hid::Backend::new(Host { state }, || NOW.load(Relaxed)).unwrap(),
            links: [None; ACTIVE_CONNECTIONS],
            pairing: None,
            ble_offer: None,
            enabled: [false, true],
        };
        let found = || Event::Found {
            scan: 1,
            address: Some(PEER),
            peer: PEER,
            connectable: true,
            kind: DeviceKind::Unknown,
            name: "".into(),
            rssi: -40,
        };
        let fill_native = || {
            let mut r = core.inner.borrow_mut();
            for _ in 0..EVENTS {
                r.events.push(None, found());
            }
        };
        let fill = |radio: &mut Backend<_>| {
            fill_native();
            block_on(radio.poll());
            fill_native();
            block_on(radio.poll());
            // The profile stops pulling when full, leaving native scan rows behind.
            let mut r = core.inner.borrow_mut();
            assert!(!r.events.push(None, found()));
            #[cfg(feature = "classic")]
            {
                let mut peer = PEER;
                peer.transport = Transport::Classic;
                let events = &mut r.classic.events;
                events.resize_with(events.capacity(), || AppEvent::Found {
                    scan: 2,
                    address: Some(peer),
                    peer,
                    connectable: true,
                    kind: DeviceKind::Unknown,
                    name: "".into(),
                    rssi: Some(-40),
                });
            }
        };
        let next_control = |radio: &mut Backend<_>| {
            for _ in 0..=EVENTS {
                block_on(radio.poll());
                while let Some(event) = radio.next_event() {
                    if !matches!(event, AppEvent::Found { .. }) {
                        return Some(event);
                    }
                }
            }
            None
        };

        fill(&mut radio);
        f.receive(&[0x10, 1, 3]);
        assert!(matches!(
            next_control(&mut radio),
            Some(AppEvent::Restarting(Error::RadioUnavailable))
        ));

        fill(&mut radio);
        f.until(0x201c);
        // Exhaust the callback reserve before the command completion that sets Ready.
        for _ in 0..CONTROL_PACKETS {
            let mut packet = [0xff, 0];
            unsafe {
                gap::hci_callback(sys::HCI_EVENT_PACKET as u8, 0, packet.as_mut_ptr(), 2);
            }
        }
        assert!(core.controls.borrow().is_empty());
        f.receive(&[0x0e, 12, 1, 0x1c, 0x20, 0, 0, 0, 0x80, 0, 0, 0, 0, 0]);
        assert!(!core.inner.borrow().ready);
        assert!(matches!(
            next_control(&mut radio),
            Some(AppEvent::Restarting(Error::RadioUnavailable))
        ));

        fill(&mut radio);
        f.advance(NOW.load(Relaxed) + 500);
        f.settle();
        assert!(matches!(next_control(&mut radio), Some(AppEvent::Ready)));
        radio.reconnect(&[PEER.into()]).unwrap();
        f.until(0x200d);
        f.status(0x200d, 0);
        f.connection(PEER, 0x40);
        let Some(AppEvent::Incoming {
            attempt,
            peer: PEER,
        }) = next_control(&mut radio)
        else {
            panic!("missing saved peer's reconnect offer");
        };
        let link = LinkId {
            slot: 0,
            generation: 1,
        };
        radio.incoming(attempt, Some(link), None).unwrap();
        f.encrypted(0x40);
        assert!(matches!(
            next_control(&mut radio),
            Some(AppEvent::Security { link: id, security })
                if id == link && security.encrypted == Some(true)
        ));

        fill(&mut radio);
        f.fail_storage();
        assert!(matches!(
            next_control(&mut radio),
            Some(AppEvent::Failed(Error::StorageFailed))
        ));
        assert_eq!(radio.reconnect(&[PEER.into()]), Err(Error::StorageFailed));
    }

    #[test]
    fn faults_pass_incoming_offers() {
        let Ok(case) = std::env::var("CORDIAL_COMBINED_FAULT") else {
            let mut cases = alloc::vec!["ble_failed", "ble_restart"];
            if cfg!(feature = "classic") {
                cases.extend(["classic_failed", "classic_restart"]);
            }
            for case in cases {
                assert!(
                    std::process::Command::new(std::env::current_exe().unwrap())
                        .args([
                            "--exact",
                            "native::combined::tests::faults_pass_incoming_offers"
                        ])
                        .env("CORDIAL_COMBINED_FAULT", case)
                        .status()
                        .unwrap()
                        .success(),
                    "{case}"
                );
            }
            return;
        };
        let mut f = Fixture::new(Some(true));
        f.bond(PEER);
        f.host.reconnect(&[PEER.into()]).unwrap();
        f.until(0x200d);
        f.status(0x200d, 0);
        f.connection(PEER, 0x40);
        let state = f.state;
        let core = &state.core;
        let mut backend = Backend {
            state,
            ble: cordial_ble_hid::Backend::new(f.host, || NOW.load(Relaxed)).unwrap(),
            links: [None; ACTIVE_CONNECTIONS],
            pairing: None,
            ble_offer: None,
            enabled: [true, true],
        };
        #[cfg(feature = "classic")]
        if case.starts_with("classic") {
            let mut address = [1, 2, 3, 4, 5, 6];
            unsafe {
                sys::gap_store_link_key_for_bd_addr(
                    address.as_mut_ptr(),
                    [1; 16].as_mut_ptr(),
                    sys::AUTHENTICATED_COMBINATION_KEY_GENERATED_FROM_P256,
                );
                let c = sys::hid_host_create_connection(address.as_mut_ptr());
                assert!(!c.is_null());
                let cid = (*c).hid_cid;
                let mut packet = alloc::vec![
                    sys::HCI_EVENT_HID_META as u8,
                    12,
                    sys::HID_SUBEVENT_INCOMING_CONNECTION as u8,
                    cid as u8,
                    (cid >> 8) as u8
                ];
                packet.extend(address.iter().rev());
                packet.extend([0x41, 0, 0]);
                let mut r = core.inner.borrow_mut();
                r.classic.enabled = true;
                r.classic_hci(&packet, core);
                assert!(!r.classic.events.is_empty());
            }
        }
        let failed = case.ends_with("failed");
        {
            let mut r = core.inner.borrow_mut();
            if failed {
                r.failure(Error::StorageFailed, core);
            } else {
                r.restart(core, true);
            }
        }
        embassy_futures::block_on(backend.poll());
        let mut terminal = false;
        while let Some(event) = backend.next_event() {
            match event {
                AppEvent::Failed(Error::StorageFailed) if failed => terminal = true,
                AppEvent::Restarting(_) if !failed => terminal = true,
                AppEvent::Incoming { attempt, .. } => {
                    let _ = backend.incoming(attempt, None, None);
                }
                _ => {}
            }
        }
        assert!(terminal);
        if failed {
            core.inner.borrow_mut().emit(
                None,
                Event::CacheCandidate {
                    peer: PEER,
                    handle: Some(9),
                },
                core,
            );
            embassy_futures::block_on(backend.poll());
            assert!(matches!(
                backend.next_event(),
                Some(AppEvent::PeerCacheChange {
                    peer: PEER,
                    change: CacheChange::Candidate(Some(9))
                })
            ));
        }
        embassy_futures::block_on(backend.poll());
        assert!(backend.ble_offer.is_none());
    }

    #[test]
    fn confirmed_cache_changes_survive_a_radio_fault_in_either_order() {
        let Ok(case) = std::env::var("CORDIAL_COMBINED_CHANGE_CASE") else {
            let name = "native::combined::tests::confirmed_cache_changes_survive_a_radio_fault_in_either_order";
            for case in [
                "change-before",
                "change-after",
                "att-before",
                "att-after",
                "host-after",
            ] {
                assert!(
                    std::process::Command::new(std::env::current_exe().unwrap())
                        .args(["--exact", name])
                        .env("CORDIAL_COMBINED_CHANGE_CASE", case)
                        .status()
                        .unwrap()
                        .success(),
                    "{case}"
                );
            }
            return;
        };
        let f = Fixture::new(Some(true));
        let state = f.state;
        let core = &state.core;
        let mut radio = Backend {
            state,
            ble: cordial_ble_hid::Backend::new(Host { state }, || NOW.load(Relaxed)).unwrap(),
            links: [None; ACTIVE_CONNECTIONS],
            pairing: None,
            ble_offer: None,
            enabled: [false, true],
        };
        let mut store = support::Store::default();
        block_on(cordial_core::storage::open(&mut store)).unwrap();
        let map = vec![
            5, 1, 9, 6, 0xa1, 1, 5, 7, 0x19, 4, 0x29, 11, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 8, 0x81,
            2, 0xc0,
        ];
        let layout = Layout {
            hash: Some(DatabaseHash([7; 16])),
            maps: vec![ReportMap(map)],
            table: Some(
                Table::new(vec![
                    Attribute::primary_service(1, 4, 0x1801u16.into()).unwrap(),
                    Attribute::characteristic(2, 0x20, 3, 0x2a05u16.into()).unwrap(),
                    Attribute::descriptor(4, 0x2902u16.into(), &[]).unwrap(),
                    Attribute::primary_service(5, 12, 0x1812u16.into()).unwrap(),
                    Attribute::characteristic(6, 2, 7, 0x2a4bu16.into()).unwrap(),
                    Attribute::characteristic(9, 0x12, 10, 0x2a4du16.into()).unwrap(),
                    Attribute::descriptor(11, 0x2902u16.into(), &[]).unwrap(),
                    Attribute::descriptor(12, 0x2908u16.into(), &[0, 1]).unwrap(),
                ])
                .unwrap(),
            ),
        };
        let encoded = cordial_core::layouts::encode(&layout).unwrap();
        let mut other = PEER;
        other.address[5] ^= 1;
        for (id, peer) in [(1, PEER), (2, other)] {
            let mut policy = Policy::paired(id, peer, b"Keyboard");
            policy.setup_pending = false;
            block_on(cordial_core::bonds::commit(
                &mut store,
                &policy,
                &support::bond(id, peer),
            ))
            .unwrap();
            store.records.insert(record_key(5, id), encoded.clone());
        }
        let mut app = Application::new(Build {
            development: false,
            version: "test",
            board: "test",
            default_adapter_name: "Test adapter",
            adapter_id: "adapter".into(),
            profile_memory_budget: None,
            restart: || panic!("restarted"),
            bootloader: None,
        });
        core.inner.borrow_mut().emit(None, Event::Ready, core);
        block_on(radio.poll());
        assert!(matches!(radio.next_event(), Some(AppEvent::Ready)));
        block_on(app.event(AppEvent::Ready, &mut store, &mut radio, 0));
        radio.reconnect(&[PEER.into()]).unwrap();
        f.until(0x200d);
        f.status(0x200d, 0);
        f.connection(PEER, 0x40);
        block_on(radio.poll());
        let event = radio.next_event().unwrap();
        assert!(matches!(event, AppEvent::Incoming { peer: PEER, .. }));
        block_on(app.event(event, &mut store, &mut radio, NOW.load(Relaxed)));
        let link = app
            .manager
            .link_for(app.manager.peer(PEER).unwrap())
            .unwrap();
        f.encrypted(0x40);
        block_on(radio.poll());
        let event = radio.next_event().unwrap();
        assert!(matches!(event, AppEvent::Security { link: id, .. } if id == link));
        block_on(app.event(event, &mut store, &mut radio, NOW.load(Relaxed)));

        let key = record_key(5, 1);
        store.fail_load = Some(key);
        let reads = store.reads.len();
        let (source, order) = case.split_once('-').unwrap();
        if source != "change" {
            assert_eq!(f.take_att(), [8, 1, 0, 0xff, 0xff, 0x2a, 0x2b]);
        }
        let complete = || match source {
            "change" => f.att(&[0x1d, 3, 0, 1, 0, 0xff, 0xff]),
            "att" => f.att(&[1, 8, 1, 0, 0x12]),
            "host" => {
                // The same status byte outside ATT dispatch is not a peer error.
                let mut packet = [
                    sys::GATT_EVENT_QUERY_COMPLETE as u8,
                    7,
                    0x40,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0x12,
                ];
                unsafe {
                    gap::gatt_callback(
                        sys::HCI_EVENT_PACKET as u8,
                        0,
                        packet.as_mut_ptr(),
                        packet.len() as u16,
                    );
                }
            }
            _ => unreachable!(),
        };
        let fail = || {
            core.inner
                .borrow_mut()
                .failure(Error::ConnectionFailed, core)
        };
        let before = order == "before";
        if before {
            complete();
            fail();
        } else {
            fail();
            complete();
            if source != "change" {
                f.disconnected(0x40);
            }
        }
        block_on(radio.poll());
        for cache_change in [before, !before] {
            if cache_change && source == "host" {
                continue;
            }
            let event = radio.next_event().unwrap();
            if cache_change {
                if before {
                    assert!(
                        matches!(event, AppEvent::LayoutInvalidated { link: id } if id == link)
                    );
                } else {
                    assert!(matches!(
                        event,
                        AppEvent::PeerCacheChange {
                            peer: PEER,
                            change: CacheChange::Confirmed,
                        }
                    ));
                    assert!(app.manager.connection(link).is_none());
                }
            } else {
                assert!(matches!(event, AppEvent::Failed(Error::ConnectionFailed)));
            }
            block_on(app.event(event, &mut store, &mut radio, NOW.load(Relaxed)));
        }
        assert!(radio.next_event().is_none());
        assert!(!store.reads[reads..].contains(&key));
        assert_eq!(
            store.records.get(&key),
            (source == "host").then_some(&encoded)
        );
        assert_eq!(store.records.get(&record_key(5, 2)), Some(&encoded));
    }
}
