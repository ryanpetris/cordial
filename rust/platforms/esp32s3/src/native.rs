//! Only the application task runs the shared BLE HID profile.
use crate::{
    ble::{Command, Gatt, Message, Operation},
    nimble,
};
use cordial_ble_hid::native::{Event, Host};
use cordial_core::{
    bluetooth::ConnectionPeer,
    devices::Peer,
    model::{errors::ErrorCode as Error, identifiers::Transport, link::PromptMethod},
};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex as Raw},
    signal::Signal,
};
use esp_idf_sys as sys;
use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering},
};

const EVENT_CAPACITY: usize = 40;
struct Events {
    delivery: Delivery,
    slots: [Event; EVENT_CAPACITY],
    head: usize,
    len: usize,
}

impl Events {
    fn push(&mut self, event: &mut Event) {
        let tail = (self.head + self.len) % EVENT_CAPACITY;
        std::mem::swap(&mut self.slots[tail], event);
        self.len += 1;
    }

    fn pop(&mut self) -> Option<Event> {
        if self.len == 0 {
            return None;
        }
        let event = std::mem::replace(&mut self.slots[self.head], Event::Ready);
        self.head = (self.head + 1) % EVENT_CAPACITY;
        self.len -= 1;
        Some(event)
    }

    fn clear(&mut self) {
        for slot in &mut self.slots {
            *slot = Event::Ready;
        }
        self.head = 0;
        self.len = 0;
    }
}

static EVENTS: Mutex<Raw, RefCell<Events>> = Mutex::new(RefCell::new(Events {
    delivery: Delivery::Normal,
    slots: [const { Event::Ready }; EVENT_CAPACITY],
    head: 0,
    len: 0,
}));
#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
    Normal,
    ResetRequested,
    Resetting,
    Synced,
    Failed(Error),
}
fn with_events<R>(f: impl FnOnce(&mut Events) -> R) -> R {
    EVENTS.lock(|events| f(&mut events.borrow_mut()))
}
static TAKEN: AtomicBool = AtomicBool::new(false);
static BOND_RESULT: Signal<Raw, (u32, Result<Vec<u8>, Error>)> = Signal::new();
static FORGOTTEN: Signal<Raw, (u32, Result<(), Error>)> = Signal::new();
static BONDS: Mutex<Raw, RefCell<Option<Vec<Peer>>>> = Mutex::new(RefCell::new(None));
static CHANGED: Signal<Raw, ()> = Signal::new();

pub async fn changed() {
    CHANGED.wait().await;
}

pub(crate) fn discarding_commands() -> bool {
    matches!(
        with_events(|q| q.delivery),
        Delivery::ResetRequested | Delivery::Resetting
    )
}

pub(crate) fn take_reset_request() -> bool {
    with_events(|q| {
        if q.delivery == Delivery::ResetRequested {
            q.delivery = Delivery::Resetting;
            true
        } else {
            false
        }
    })
}

pub(crate) fn invalidate_sync() {
    with_events(|q| {
        if q.delivery == Delivery::Synced {
            q.delivery = Delivery::Resetting;
        }
    });
}

pub(crate) fn scan_room() -> bool {
    with_events(|q| {
        q.delivery == Delivery::Normal && q.len < cordial_core::devices::SCAN_CANDIDATES
    })
}

pub(crate) fn receive(message: Message<&mut Event>) {
    match message {
        Message::Bonds(peers) => BONDS.lock(|b| *b.borrow_mut() = Some(peers)),
        Message::BondResult(request, result) => BOND_RESULT.signal((request, result)),
        Message::Forgotten(request, result) => FORGOTTEN.signal((request, result)),
        Message::Profile(event) => receive_event(event),
    }
    CHANGED.signal(());
}

fn receive_event(event: &mut Event) {
    if !matches!(event, Event::Failed(_)) {
        wait_for_room();
    }
    let overflow = with_events(|q| {
        match (&*event, q.delivery) {
            (Event::Failed(_), Delivery::Failed(_)) => return false,
            (&Event::Failed(error), _) => {
                q.clear();
                q.delivery = Delivery::Failed(error);
            }
            (_, Delivery::Normal) if q.len == EVENT_CAPACITY => {
                q.clear();
                *event = Event::Restarting(Error::Capacity);
                q.delivery = Delivery::ResetRequested;
            }
            (_, Delivery::Normal) => {}
            (Event::Ready, Delivery::Resetting) => {
                q.delivery = Delivery::Synced;
                return false;
            }
            _ => return false,
        }
        q.push(event);
        q.delivery == Delivery::ResetRequested
    });
    if overflow {
        nimble::schedule();
    }
}

/// One ATT response can carry more rows than the queue holds. Give the application up to
/// 100 ms to drain a slot while the host task keeps the next event in thread-local storage.
#[inline(never)]
fn wait_for_room() {
    let full = || with_events(|q| q.len == EVENT_CAPACITY && q.delivery == Delivery::Normal);
    if !full() {
        return;
    }
    CHANGED.signal(());
    let deadline = unsafe { sys::esp_timer_get_time() } + 100_000;
    while full() && unsafe { sys::esp_timer_get_time() } < deadline {
        unsafe { sys::vTaskDelay(1) };
    }
}

pub(crate) fn allow_command(op: &Operation) -> Result<(), Error> {
    with_events(|q| match (q.delivery, op) {
        (Delivery::Normal, _)
        | (Delivery::Synced, Operation::Forget(_))
        | (Delivery::Failed(_), Operation::Disconnect | Operation::Forget(_)) => Ok(()),
        (Delivery::Failed(_), _) => Err(Error::RadioUnavailable),
        _ => Err(Error::Busy),
    })
}

pub struct Native {
    sequence: u32,
    tokens: [u32; cordial_core::devices::ACTIVE_CONNECTIONS],
}
impl Native {
    async fn bond_command(&mut self, operation: Operation) -> Result<Vec<u8>, Error> {
        self.sequence = self.sequence.checked_add(1).ok_or(Error::Capacity)?;
        let c = Self::command(operation, 0, self.sequence);
        BOND_RESULT.reset();
        nimble::submit(c)?;
        let deadline = embassy_time::Instant::now() + embassy_time::Duration::from_secs(10);
        loop {
            match embassy_time::with_deadline(deadline, BOND_RESULT.wait()).await {
                Ok((request, result)) if request == self.sequence => return result,
                Ok(_) => {}
                Err(_) => return Err(Error::Timeout),
            }
        }
    }

    pub fn new() -> Result<Self, Error> {
        if TAKEN.swap(true, Ordering::AcqRel) {
            return Err(Error::Busy);
        }
        Ok(Self {
            sequence: 0,
            tokens: [0; cordial_core::devices::ACTIVE_CONNECTIONS],
        })
    }
    fn command(operation: Operation, token: u32, request: u32) -> Command {
        Command {
            token,
            request,
            operation,
            revision: 0,
        }
    }

    fn gatt(&self, token: u32, request: u32, op: Gatt) -> Result<(), Error> {
        nimble::submit(Command {
            token,
            request,
            revision: nimble::revision(token),
            operation: Operation::Gatt(op),
        })
    }

    fn open(&mut self, command: Command) -> Result<(), Error> {
        let token = command.token;
        if token == 0 {
            return nimble::submit(command);
        }
        let slot = self
            .tokens
            .iter_mut()
            .find(|t| **t == 0)
            .ok_or(Error::Capacity)?;
        nimble::submit(command)?;
        *slot = token;
        Ok(())
    }

    fn disrupted(&mut self, state: Delivery) -> Option<Event> {
        let error = match state {
            Delivery::Synced => Error::Capacity,
            Delivery::Failed(error) => error,
            _ => return None,
        };
        if let Some(slot) = self.tokens.iter_mut().find(|t| **t != 0) {
            let token = std::mem::take(slot);
            nimble::forget_change(token);
            return Some(Event::Disconnected {
                token,
                error: Some(error),
            });
        }
        if state == Delivery::Synced {
            let ready = with_events(|q| {
                if q.delivery != Delivery::Synced {
                    return false;
                }
                q.delivery = Delivery::Normal;
                true
            });
            ready.then_some(Event::Ready)
        } else {
            None
        }
    }
}
impl Host for Native {
    fn watch_change(&mut self, token: u32, handle: Option<u16>) {
        nimble::watch_change(token, handle);
    }
    fn acknowledge_change(&mut self, token: u32, revision: u32) {
        nimble::acknowledge_change(token, revision);
    }
    fn scan_and_connect(&self) -> bool {
        false
    }
    fn bond_capacity(&self) -> usize {
        nimble::bond_capacity()
    }
    fn adopt(&mut self, token: u32) -> Result<(), Error> {
        nimble::submit(Self::command(Operation::Adopt, token, 0))
    }
    fn promote(&mut self, token: u32) {
        if with_events(|q| q.delivery) == Delivery::Normal {
            nimble::promote(token);
        }
    }
    async fn changed(&self) {
        changed().await;
    }
    fn start(&mut self) -> Result<(), Error> {
        nimble::start()
    }
    fn next_event(&mut self) -> Option<Event> {
        let event = with_events(|q| match q.pop() {
            Some(event) => Ok(Some(event)),
            None if q.delivery == Delivery::Normal => Ok(None),
            None => Err(q.delivery),
        });
        let event = match event {
            Ok(event) => event,
            Err(state) => return self.disrupted(state),
        };
        if let Some(Event::Disconnected { token, .. }) = event.as_ref() {
            nimble::forget_change(*token);
            if let Some(slot) = self.tokens.iter_mut().find(|t| **t == *token) {
                *slot = 0;
            }
        }
        event
    }
    fn scan(&mut self, id: u64, enabled: bool) -> Result<(), Error> {
        nimble::submit(Self::command(Operation::Scan { scan: id, enabled }, 0, 0))
    }
    fn reconnect(&mut self, peers: &[ConnectionPeer]) -> Result<(), Error> {
        if peers.len() > self.bond_capacity().saturating_sub(1) {
            return Err(Error::Capacity);
        }
        if peers.iter().any(|p| p.peer.transport != Transport::Ble) {
            return Err(Error::UnsupportedTransport);
        }
        nimble::submit(Self::command(Operation::Reconnect(peers.into()), 0, 0))
            .map_err(|e| if e == Error::Capacity { Error::Busy } else { e })
    }
    fn incoming(&mut self, attempt: u32, token: Option<u32>) -> Result<(), Error> {
        self.open(Self::command(
            Operation::Accept(attempt),
            token.unwrap_or(0),
            0,
        ))
    }
    fn connect(&mut self, token: u32, target: ConnectionPeer, pairing: bool) -> Result<(), Error> {
        self.open(Self::command(
            Operation::Connect { target, pairing },
            token,
            0,
        ))
    }
    fn disconnect(&mut self, token: u32) -> Result<(), Error> {
        nimble::submit(Self::command(Operation::Disconnect, token, 0))
    }
    fn pair_reply(
        &mut self,
        token: u32,
        method: PromptMethod,
        accept: bool,
        value: Option<&str>,
    ) -> Result<(), Error> {
        let number = if method == PromptMethod::EnterPasskey && accept {
            value
                .ok_or(Error::InvalidArgs)?
                .parse()
                .map_err(|_| Error::InvalidArgs)?
        } else {
            0
        };
        nimble::submit(Self::command(
            Operation::Reply {
                method,
                accept,
                number,
            },
            token,
            0,
        ))
    }
    fn services(&mut self, token: u32, request: u32) -> Result<(), Error> {
        self.gatt(token, request, Gatt::Services)
    }
    fn includes(&mut self, token: u32, request: u32, start: u16, end: u16) -> Result<(), Error> {
        self.gatt(token, request, Gatt::Includes { start, end })
    }
    fn characteristics(
        &mut self,
        token: u32,
        request: u32,
        start: u16,
        end: u16,
    ) -> Result<(), Error> {
        self.gatt(token, request, Gatt::Characteristics { start, end })
    }
    fn descriptors(&mut self, token: u32, request: u32, start: u16, end: u16) -> Result<(), Error> {
        self.gatt(token, request, Gatt::Descriptors { start, end })
    }
    fn read(&mut self, token: u32, request: u32, handle: u16, _: bool) -> Result<(), Error> {
        self.gatt(token, request, Gatt::Read(handle))
    }
    fn read_by_uuid(&mut self, token: u32, request: u32, uuid: u16) -> Result<(), Error> {
        self.gatt(token, request, Gatt::ReadUuid(uuid))
    }
    fn write(
        &mut self,
        token: u32,
        request: u32,
        handle: u16,
        bytes: &[u8],
        response: bool,
    ) -> Result<(), Error> {
        self.gatt(
            token,
            request,
            Gatt::Write {
                handle,
                data: bytes.into(),
                response,
            },
        )
    }
    fn subscribe(
        &mut self,
        token: u32,
        request: u32,
        _: u16,
        cccd: u16,
        indications: bool,
    ) -> Result<(), Error> {
        self.gatt(token, request, Gatt::Subscribe { cccd, indications })
    }
    async fn import_bond(&mut self, bond: &cordial_core::bonds::Bond) -> Result<(), Error> {
        let bytes = bond.encode().map_err(|_| Error::StorageFailed)?;
        let record = bytes
            .into_boxed_slice()
            .try_into()
            .map_err(|_| Error::UnsupportedTransport)?;
        self.bond_command(Operation::Import(record))
            .await
            .map(|_| ())
    }
    async fn export_bond(&mut self, peer: Peer) -> Result<cordial_core::bonds::Bond, Error> {
        let bytes = self.bond_command(Operation::Export(peer)).await?;
        cordial_core::bonds::Bond::decode(&bytes).map_err(|_| Error::StorageFailed)
    }
    fn bonds(&mut self) -> Result<Vec<Peer>, Error> {
        BONDS
            .lock(|b| b.borrow().clone())
            .ok_or(Error::StorageFailed)
    }
    async fn forget(&mut self, peer: Peer) -> Result<(), Error> {
        self.sequence = self.sequence.checked_add(1).ok_or(Error::Capacity)?;
        let c = Self::command(Operation::Forget(peer), 0, self.sequence);
        FORGOTTEN.reset();
        nimble::submit(c)?;
        let deadline = embassy_time::Instant::now() + embassy_time::Duration::from_secs(10);
        loop {
            match embassy_time::with_deadline(deadline, FORGOTTEN.wait()).await {
                Ok((request, result)) if request == self.sequence => return result,
                Ok(_) => {}
                Err(_) => return Err(Error::Timeout),
            }
        }
    }
}

#[cfg(all(test, not(target_os = "espidf")))]
#[path = "../../../adapters/esp-platform/tests/support/native_cases.rs"]
pub(crate) mod tests;
