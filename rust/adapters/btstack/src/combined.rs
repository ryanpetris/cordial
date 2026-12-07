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
            && !matches!(event, AppEvent::Failed(_) | AppEvent::Restarting(_))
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
    use super::super::gap::tests::fixture::{Fixture, NOW, PEER};
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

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
        embassy_futures::block_on(backend.poll());
        assert!(backend.ble_offer.is_none());
    }
}
