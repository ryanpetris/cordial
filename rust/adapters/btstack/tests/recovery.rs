#![cfg(feature = "ffi")]
mod common;
use common::{receive, reply, take};
use cordial_btstack::{
    combined::{Backend, State},
    storage::Storage,
    transport::Io,
};
use cordial_core::model::{errors::ErrorCode, identifiers::Transport};
use cordial_core::{
    bluetooth::{Bluetooth, Event},
    devices::Peer,
    link::LinkId,
};
use embassy_futures::block_on;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
#[allow(dead_code)]
mod support {
    use std::vec::Vec;
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/cordial-core/tests/support/mod.rs"
    ));
}
static NOW: AtomicU64 = AtomicU64::new(0);
const HCI_INITIALIZING: i32 = 1;
const HCI_HALTING: i32 = 3;
const GAP_CONNECTION_LE: i32 = 3;
unsafe extern "C" {
    fn hci_get_state() -> i32;
    fn gap_get_connection_type(handle: u16) -> i32;
    #[cfg(feature = "classic")]
    fn gap_store_link_key_for_bd_addr(address: *const u8, key: *const u8, kind: i32);
}
#[derive(Default)]
struct Trace {
    ready: usize,
    restarting: usize,
    failures: usize,
    failures_at_restart: usize,
    disconnected: Vec<LinkId>,
    commands: Vec<(u16, Vec<u8>)>,
    silent: bool,
}
impl Trace {
    fn drain_events(&mut self, radio: &mut Backend<support::Store>) {
        while let Some(event) = radio.next_event() {
            match event {
                Event::Ready => self.ready += 1,
                Event::Disconnected { link, error } => {
                    self.disconnected.push(link);
                    self.failures += usize::from(error == Some(ErrorCode::ConnectionFailed));
                }
                Event::Restarting(ErrorCode::RadioUnavailable) => {
                    self.restarting += 1;
                    self.failures_at_restart = self.failures;
                }
                Event::Failed(error) => panic!("recovery became terminal: {error:?}"),
                _ => {}
            }
        }
    }
}
#[cfg(feature = "classic")]
fn scan_enable(commands: &[(u16, Vec<u8>)]) -> impl Iterator<Item = u8> + '_ {
    commands
        .iter()
        .filter(|(opcode, _)| *opcode == 0x0c1a)
        .map(|(_, params)| params[0])
}
fn pump(radio: &mut Backend<support::Store>, io: &Io, trace: &mut Trace) {
    for sequence in 0..160 {
        embassy_futures::block_on(radio.poll());
        trace.drain_events(radio);
        let Some(packet) = take(io) else { break };
        io.finish_outbound(true);
        embassy_futures::block_on(radio.poll());
        if packet.kind != 1 {
            continue;
        }
        let opcode = u16::from_le_bytes([packet.data()[0], packet.data()[1]]);
        let params = packet.data()[3..].to_vec();
        trace.commands.push((opcode, params.clone()));
        if trace.silent {
            continue;
        }
        if opcode == 0x0406 {
            let handle = u16::from_le_bytes([params[0], params[1]]);
            receive(io, &[0x0f, 4, if handle == 0x41 { 0 } else { 2 }, 1, 6, 4]);
            if handle == 0x41 {
                embassy_futures::block_on(radio.poll());
                receive(io, &[0x05, 4, 0, 0x41, 0, 0x16]);
            }
        } else if matches!(
            opcode,
            0x200d | 0x0405 | 0x041b | 0x041c | 0x0419 | 0x0411 | 0x0413 | 0x2013 | 0x2019
        ) {
            receive(io, &[0x0f, 4, 0, 1, opcode as u8, (opcode >> 8) as u8]);
        } else {
            reply(io, opcode, sequence);
        }
    }
}

fn hardware_error_during_initialization(radio: &mut Backend<support::Store>, io: &Io) {
    let mut trace = Trace {
        silent: true,
        ..Trace::default()
    };
    pump(radio, io, &mut trace);
    assert_eq!(unsafe { hci_get_state() }, HCI_INITIALIZING);
    assert_eq!(trace.commands, [(0x0c03, vec![])]);
    assert_eq!(trace.ready, 0);

    receive(io, &[0x10, 0x01, 0x02]);
    embassy_futures::block_on(radio.poll());
    trace.drain_events(radio);
    assert_eq!((trace.restarting, trace.ready), (1, 0));
}

fn hardware_error_with_open_link(radio: &mut Backend<support::Store>, io: &Io) {
    let mut trace = Trace::default();
    let link = LinkId {
        slot: 2,
        generation: 4,
    };
    let peer = Peer {
        address: [1, 2, 3, 4, 5, 8],
        random: false,
        transport: Transport::Ble,
    };
    const HANDLE: u16 = 0x42;
    let [lo, hi] = HANDLE.to_le_bytes();
    radio.connect(link, peer.into(), true, None).unwrap();
    pump(radio, io, &mut trace);
    receive(
        io,
        &[
            0x3e, 19, 1, 0, lo, hi, 0, 0, 8, 5, 4, 3, 2, 1, 0x18, 0, 0, 0, 0x48, 0, 0,
        ],
    );
    pump(radio, io, &mut trace);
    assert_eq!(
        unsafe { gap_get_connection_type(HANDLE) },
        GAP_CONNECTION_LE
    );
    assert!(trace.disconnected.is_empty());

    let mark = trace.commands.len();
    trace.silent = true;
    receive(io, &[0x10, 0x01, 0x03]);
    pump(radio, io, &mut trace);
    assert_eq!((trace.restarting, trace.ready), (1, 0));
    assert_eq!(unsafe { hci_get_state() }, HCI_HALTING);
    assert!(
        trace.commands[mark..]
            .iter()
            .any(|(opcode, params)| { *opcode == 0x0406 && params[..2] == [lo, hi] })
    );

    NOW.fetch_add(999, Relaxed);
    pump(radio, io, &mut trace);
    assert_eq!(unsafe { hci_get_state() }, HCI_HALTING);
    assert!(trace.disconnected.is_empty());
    NOW.fetch_add(2, Relaxed);
    embassy_futures::block_on(radio.poll());
    trace.drain_events(radio);
    assert_ne!(unsafe { hci_get_state() }, HCI_HALTING);
    assert_eq!(trace.disconnected, [link]);
    assert_eq!(trace.ready, 0);

    NOW.fetch_add(2000, Relaxed);
    embassy_futures::block_on(radio.poll());
    assert_eq!(unsafe { hci_get_state() }, HCI_INITIALIZING);
    trace.silent = false;
    pump(radio, io, &mut trace);
    assert_eq!((trace.restarting, trace.ready), (1, 1));
    assert_eq!(trace.disconnected, [link]);
    assert!(
        trace.commands[mark..]
            .iter()
            .any(|(opcode, _)| *opcode == 0x0c03)
    );
}

#[test]
fn failed_le_connection_recovers_through_public_restart_and_preserves_bonds() {
    let io = Box::leak(Box::new(Io::new()));
    let storage = Box::leak(Box::new(Storage::new(support::Store::default())));
    embassy_futures::block_on(cordial_core::identity::Identity::initialize(
        &mut storage.handle(),
        [2; 6],
        || 42,
    ))
    .unwrap();
    let state = Box::leak(Box::new(State::new(
        storage,
        io,
        || NOW.load(Relaxed),
        || std::process::abort(),
    )));
    let mut radio = unsafe { Backend::new(state, None) };
    radio.start(Some([2, 3, 4, 5, 6, 7])).unwrap();
    hardware_error_during_initialization(&mut radio, io);
    let mut trace = Trace::default();
    pump(&mut radio, io, &mut trace);
    assert_eq!(trace.ready, 1);
    #[cfg(feature = "classic")]
    assert!(
        scan_enable(&trace.commands).all(|value| value & 3 == 0),
        "Classic starts off"
    );
    let roots = |storage: &Storage<support::Store>| {
        [*b"SMER", *b"SMIR"].map(|tag| {
            let mut bytes = [0; 16];
            assert_eq!(
                unsafe {
                    (Storage::<support::Store>::API.get)(
                        storage.context(),
                        u32::from_be_bytes(tag),
                        bytes.as_mut_ptr(),
                        16,
                    )
                },
                16
            );
            bytes
        })
    };
    let original_roots = roots(storage);
    #[cfg(feature = "classic")]
    {
        let saved = Peer {
            address: [9, 8, 7, 6, 5, 4],
            random: false,
            transport: Transport::Classic,
        };
        radio.set_transport(Transport::Classic, true).unwrap();
        unsafe {
            gap_store_link_key_for_bd_addr(saved.address.as_ptr(), [0x5a; 16].as_ptr(), 4);
        }
        radio
            .connect(
                LinkId {
                    slot: 1,
                    generation: 1,
                },
                saved.into(),
                false,
                None,
            )
            .unwrap();
        pump(&mut radio, io, &mut trace);
        receive(io, &[0x03, 11, 0, 0x41, 0, 4, 5, 6, 7, 8, 9, 1, 0]);
        pump(&mut radio, io, &mut trace);
    }
    let original_bonds = block_on(radio.bonds()).unwrap();
    let peer = Peer {
        address: [1, 2, 3, 4, 5, 6],
        random: false,
        transport: Transport::Ble,
    };
    for (index, status) in [0x3e, 0x08].into_iter().enumerate() {
        let link = LinkId {
            slot: 0,
            generation: index as u64 + 1,
        };
        radio.connect(link, peer.into(), true, None).unwrap();
        let mark = trace.commands.len();
        pump(&mut radio, io, &mut trace);
        assert!(
            trace.commands[mark..]
                .iter()
                .any(|(opcode, _)| *opcode == 0x200d)
        );
        let mut failed = [0; 21];
        failed[..4].copy_from_slice(&[0x3e, 19, 1, status]);
        failed[8..14].copy_from_slice(&[6, 5, 4, 3, 2, 1]);
        receive(io, &failed);
        pump(&mut radio, io, &mut trace);
        assert_eq!(trace.restarting, index + 1);
        assert_eq!(
            trace.failures_at_restart, trace.restarting,
            "restart hid the connection failure"
        );
        assert_eq!(radio.scan(7, false, true), Err(ErrorCode::RadioUnavailable));
        if index == 1 {
            radio.set_transport(Transport::Ble, false).unwrap();
        }
        // The public OFF path times out the native stale, handle-less entry.
        NOW.fetch_add(2000, Relaxed);
        pump(&mut radio, io, &mut trace);
        assert_eq!(trace.ready, index + 2);
        // Disabled BLE survives the restart: no accept-list initiation.
        if index == 1 {
            let mark = trace.commands.len();
            radio.reconnect(&[peer.into()]).unwrap();
            pump(&mut radio, io, &mut trace);
            assert!(
                trace.commands[mark..]
                    .iter()
                    .all(|(opcode, _)| *opcode != 0x200d)
            );
            assert_eq!(
                radio.scan(7, false, true),
                Err(ErrorCode::UnsupportedTransport)
            );
            radio.reconnect(&[]).unwrap();
            radio.set_transport(Transport::Ble, true).unwrap();
            pump(&mut radio, io, &mut trace);
        }
        // The Classic setting survives the restart: on, then off.
        #[cfg(feature = "classic")]
        {
            let written: Vec<_> = scan_enable(&trace.commands[mark..]).collect();
            let expected = if index == 0 { 2 } else { 0 };
            assert_eq!(written.last(), Some(&expected), "{written:?}");
            assert!(
                written.iter().all(|value| value & 1 == 0),
                "never discoverable"
            );
            if index == 1 {
                assert!(written.iter().all(|value| *value == 0), "{written:?}");
            }
            if index == 0 {
                radio.set_transport(Transport::Classic, false).unwrap();
                pump(&mut radio, io, &mut trace);
            }
        }
        assert_eq!(unsafe { hci_get_state() }, 2);
        assert_eq!(block_on(radio.bonds()).unwrap(), original_bonds);
        assert_eq!(roots(storage), original_roots);
        assert!(storage.error().is_none());
    }
    #[cfg(feature = "classic")]
    assert!(
        trace
            .commands
            .iter()
            .any(|(opcode, params)| *opcode == 0x0406 && params[..2] == [0x41, 0]),
        "other physical links drain before restart"
    );

    let mark = trace.commands.len();
    receive(io, &[0x10, 0x01, 0x01]);
    pump(&mut radio, io, &mut trace);
    assert_eq!((trace.restarting, trace.ready, trace.failures), (3, 3, 2));
    NOW.fetch_add(2000, Relaxed);
    pump(&mut radio, io, &mut trace);
    assert_eq!((trace.restarting, trace.ready, trace.failures), (3, 4, 2));
    assert!(
        trace.commands[mark..]
            .iter()
            .any(|(opcode, _)| *opcode == 0x0c03)
    );

    hardware_error_with_open_link(&mut radio, io);

    radio
        .connect(
            LinkId {
                slot: 0,
                generation: 3,
            },
            peer.into(),
            true,
            None,
        )
        .unwrap();
    let mark = trace.commands.len();
    pump(&mut radio, io, &mut trace);
    assert!(
        trace.commands[mark..]
            .iter()
            .any(|(opcode, _)| *opcode == 0x200d)
    );
    assert_eq!(trace.restarting, 3, "reconnect restarted the radio");
}
