#![cfg(all(feature = "ffi", feature = "classic"))]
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
#[allow(dead_code)]
mod support {
    use std::vec::Vec;
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/cordial-core/tests/support/mod.rs"
    ));
}
fn command(radio: &mut Backend<support::Store>, io: &Io, expected: u16, status: u8) {
    embassy_futures::block_on(radio.poll());
    let packet = take(io).expect("native controller command");
    assert_eq!(packet.kind, 1);
    assert_eq!(
        u16::from_le_bytes([packet.data()[0], packet.data()[1]]),
        expected
    );
    if expected == 0x200d {
        assert_eq!(&packet.data()[16..20], &[6, 0, 6, 0]);
    }
    io.finish_outbound(true);
    embassy_futures::block_on(radio.poll());
    receive(
        io,
        &[0x0f, 4, status, 1, expected as u8, (expected >> 8) as u8],
    );
    embassy_futures::block_on(radio.poll());
}
#[test]
fn connection_command_failures_end_only_their_attempt() {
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
        || 0,
        || std::process::abort(),
    )));
    let mut radio = unsafe { Backend::new(state, None) };
    radio.start(Some([2, 3, 4, 5, 6, 7])).unwrap();
    let mut ready = false;
    for sequence in 0..160 {
        embassy_futures::block_on(radio.poll());
        while let Some(event) = radio.next_event() {
            match event {
                Event::Ready => ready = true,
                _ => panic!("unexpected startup event"),
            }
        }
        let Some(packet) = take(io) else { break };
        let opcode = u16::from_le_bytes([packet.data()[0], packet.data()[1]]);
        io.finish_outbound(true);
        embassy_futures::block_on(radio.poll());
        reply(io, opcode, sequence);
    }
    assert!(ready);
    common::enable_classic(&mut radio, io);
    let classic = Peer {
        address: [1, 2, 3, 4, 5, 6],
        random: false,
        transport: Transport::Classic,
    };
    let ble = Peer {
        address: [6, 5, 4, 3, 2, 1],
        random: false,
        transport: Transport::Ble,
    };
    let id = LinkId {
        slot: 0,
        generation: 1,
    };
    radio.connect(id, classic.into(), true, None).unwrap();
    // One explicit connection per transport is set up at a time.
    assert_eq!(
        radio.connect(
            LinkId {
                slot: 1,
                generation: 1
            },
            Peer {
                address: [9; 6],
                ..classic
            }
            .into(),
            false,
            None
        ),
        Err(ErrorCode::Busy)
    );
    command(&mut radio, io, 0x0405, 0x0c);
    assert!(matches!(radio.next_event(), Some(Event::Disconnected { link, .. }) if link == id));
    assert!(radio.next_event().is_none());
    let next = LinkId {
        slot: 0,
        generation: 2,
    };
    radio.connect(next, ble.into(), true, None).unwrap();
    assert_eq!(
        radio.connect(
            LinkId {
                slot: 1,
                generation: 2
            },
            Peer {
                address: [9; 6],
                ..ble
            }
            .into(),
            false,
            None
        ),
        Err(ErrorCode::Busy)
    );
    command(&mut radio, io, 0x200d, 0);
    // User cancellation retains the native non-reset path.
    radio.disconnect(next);
    embassy_futures::block_on(radio.poll());
    let cancel = take(io).unwrap();
    assert_eq!(&cancel.data()[..2], &[0x0e, 0x20]);
    io.finish_outbound(true);
    embassy_futures::block_on(radio.poll());
    receive(io, &[0x0e, 4, 1, 0x0e, 0x20, 0]);
    embassy_futures::block_on(radio.poll());
    let mut complete = [0; 21];
    complete[..4].copy_from_slice(&[0x3e, 19, 1, 2]);
    receive(io, &complete);
    embassy_futures::block_on(radio.poll());
    assert!(
        matches!(radio.next_event(), Some(Event::Disconnected { link, error: None }) if link == next)
    );
    assert!(radio.next_event().is_none());
    for sequence in 0..32 {
        let Some(packet) = take(io) else { break };
        let opcode = u16::from_le_bytes([packet.data()[0], packet.data()[1]]);
        assert_ne!(
            opcode, 0x0c03,
            "ordinary cancellation must not reset Bluetooth"
        );
        io.finish_outbound(true);
        embassy_futures::block_on(radio.poll());
        reply(io, opcode, sequence);
        embassy_futures::block_on(radio.poll());
        assert!(radio.next_event().is_none());
    }
    radio
        .connect(
            LinkId {
                slot: 0,
                generation: 3,
            },
            ble.into(),
            true,
            None,
        )
        .unwrap();
    command(&mut radio, io, 0x200d, 0x0c);
    assert!(matches!(
        radio.next_event(),
        Some(Event::Disconnected {
            link: LinkId {
                slot: 0,
                generation: 3
            },
            error: Some(ErrorCode::ConnectionFailed),
        })
    ));
    assert!(radio.next_event().is_none());
    radio
        .connect(
            LinkId {
                slot: 0,
                generation: 4,
            },
            ble.into(),
            true,
            None,
        )
        .unwrap();
    // Reconnecting can first refresh the native resolving list.
    let mut retried = false;
    for sequence in 0..40 {
        embassy_futures::block_on(radio.poll());
        let packet = take(io).expect("retry controller command");
        let opcode = u16::from_le_bytes([packet.data()[0], packet.data()[1]]);
        io.finish_outbound(true);
        embassy_futures::block_on(radio.poll());
        if opcode == 0x200d {
            receive(io, &[0x0f, 4, 0x09, 1, 0x0d, 0x20]);
            embassy_futures::block_on(radio.poll());
            retried = true;
            break;
        }
        reply(io, opcode, sequence);
        embassy_futures::block_on(radio.poll());
    }
    assert!(retried);
    assert!(matches!(
        radio.next_event(),
        Some(Event::Disconnected {
            link: LinkId {
                slot: 0,
                generation: 4
            },
            error: Some(ErrorCode::Capacity),
        })
    ));
    assert!(radio.next_event().is_none());
}
