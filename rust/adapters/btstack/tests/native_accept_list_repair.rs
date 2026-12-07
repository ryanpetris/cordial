#![cfg(feature = "ffi")]
mod native_common;

use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::devices::Peer;
use native_common::{Fixture, NOW, PEER};
use std::{process::Command, sync::atomic::Ordering::Relaxed};

const ADD: u16 = 0x2011;
const REMOVE: u16 = 0x2012;
const CLEAR: u16 = 0x2010;
const CREATE: u16 = 0x200d;
const CANCEL: u16 = 0x200e;
const ACCEPTED: Peer = Peer {
    address: [2, 0, 0, 0, 0, 1],
    ..PEER
};
const REFUSED: Peer = Peer {
    address: [0xc3, 0, 0, 0, 0, 1],
    random: true,
    ..PEER
};

#[track_caller]
fn command(f: &Fixture) -> (u16, Vec<u8>) {
    for _ in 0..200 {
        f.poll();
        let Some(packet) = f.take_packet() else {
            f.advance(NOW.load(Relaxed) + 50);
            continue;
        };
        assert_eq!(packet.kind, 1);
        let bytes = packet.data().to_vec();
        f.io.finish_outbound(true);
        f.poll();
        return (u16::from_le_bytes([bytes[0], bytes[1]]), bytes);
    }
    panic!("missing accept-list command");
}

fn address(peer: Peer) -> [u8; 7] {
    let mut bytes = [0; 7];
    bytes[0] = u8::from(peer.random);
    bytes[1..].copy_from_slice(&peer.address);
    bytes[1..].reverse();
    bytes
}

fn withdraw_active(f: &mut Fixture) {
    f.status(CREATE, 0);
    f.host.reconnect(&[]).unwrap();
    let cancel = f
        .take_packet()
        .or_else(|| {
            f.poll();
            f.take_packet()
        })
        .expect("cancel the withdrawn initiator");
    assert_eq!(cancel.kind, 1);
    assert_eq!(cancel.data()[..2], CANCEL.to_le_bytes());
    f.io.finish_outbound(true);
    f.queue_event(&[0x0e, 4, 1, 0x0e, 0x20, 0]);
    let mut cancelled = [0; 21];
    cancelled[..4].copy_from_slice(&[0x3e, 19, 1, 2]);
    f.queue_event(&cancelled);
    f.poll();

    let (opcode, bytes) = command(f);
    assert_eq!(opcode, REMOVE);
    assert_eq!(bytes[3..], address(REFUSED));
    f.command_complete(REMOVE, 0x02);
    f.advance(NOW.load(Relaxed) + 60_000);
    assert!(f.take_packet().is_none(), "withdrawn initiator restarted");
    f.connection(ACCEPTED, 0x41);
    assert!(f.host.next_event().is_none(), "withdrawn peer was offered");
}

#[test]
fn accept_list_repair() {
    let Ok(case) = std::env::var("CORDIAL_ACCEPT_LIST_REPAIR") else {
        for case in [
            "retry",
            "withdraw-remove",
            "withdraw-queued-add",
            "withdraw-sent-add",
            "reeligible",
            "reeligible-original-add",
            "withdraw-active",
        ] {
            let status = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "accept_list_repair"])
                .env("CORDIAL_ACCEPT_LIST_REPAIR", case)
                .status()
                .unwrap();
            assert!(status.success(), "{case}");
        }
        return;
    };
    let mut f = Fixture::new(Some(true));
    match case.as_str() {
        "retry" => {
            const HANDLE: u16 = 0x40;
            f.bond(PEER);
            f.connect(1, PEER, HANDLE);
            f.settle();
            let targets = [ACCEPTED.into(), REFUSED.into()];
            f.host.reconnect(&targets).unwrap();
            let mut accepted = false;
            let mut attempts = 0;
            let mut removals = 0;
            let mut repaired = false;
            for _ in 0..24 {
                let (opcode, bytes) = command(&f);
                match opcode {
                    ADD if bytes[3..] == address(ACCEPTED) => {
                        assert!(!accepted, "healthy entry was added again");
                        accepted = true;
                        f.command_complete(ADD, 0);
                    }
                    ADD => {
                        assert_eq!(bytes[3..], address(REFUSED));
                        assert_eq!(attempts, removals, "retry before Remove completion");
                        attempts += 1;
                        f.command_complete(ADD, if attempts <= 2 { 0x07 } else { 0 });
                    }
                    REMOVE => {
                        assert_eq!(bytes[3..], address(REFUSED));
                        assert_eq!(attempts, removals + 1);
                        removals += 1;
                        f.command_complete(REMOVE, 0x02);
                    }
                    CREATE => {
                        assert_eq!(bytes[7], 1);
                        f.status(CREATE, 0);
                        if attempts == 3 && removals == 2 {
                            repaired = true;
                            break;
                        }
                    }
                    CANCEL => f.cancel_complete(),
                    _ => panic!("unexpected controller command {opcode:04x}"),
                }
            }
            assert!(accepted && repaired);
            assert_eq!(
                unsafe { cordial_btstack::sys::gap_encryption_key_size(HANDLE) },
                16
            );
            assert!(f.host.next_event().is_none());
            f.host.reconnect(&targets).unwrap();
            f.advance(NOW.load(Relaxed) + 60_000);
            assert!(f.take_packet().is_none(), "idle reconnect changes the list");
            assert!(f.host.next_event().is_none());
            f.connection(REFUSED, 0x41);
            assert!(matches!(
                f.host.next_event(),
                Some(Event::Incoming { peer, .. }) if peer == REFUSED
            ));
        }
        "reeligible" | "reeligible-original-add" | "withdraw-active" => {
            let targets = [REFUSED.into(), ACCEPTED.into()];
            f.host.reconnect(&targets).unwrap();
            // Adding the accepted peer second puts it ahead of the refused peer
            // in BTstack's list. A rebuild cannot remove both at once.
            assert_eq!(f.until(ADD)[3..], address(REFUSED));
            if case == "reeligible-original-add" {
                f.host.reconnect(&[ACCEPTED.into()]).unwrap();
            }
            f.command_complete(ADD, 0x07);
            assert_eq!(f.until(ADD)[3..], address(ACCEPTED));
            if case == "reeligible-original-add" {
                f.host.reconnect(&targets).unwrap();
            }
            f.command_complete(ADD, 0);
            if case != "reeligible-original-add" {
                assert_eq!(f.until(CREATE)[7], 1);
                if case == "withdraw-active" {
                    withdraw_active(&mut f);
                    return;
                }
                f.host.reconnect(&[ACCEPTED.into()]).unwrap();
                f.host.reconnect(&targets).unwrap();
                f.status(CREATE, 0);
            }

            let mut installed = [false, true];
            for _ in 0..24 {
                let (opcode, bytes) = command(&f);
                match opcode {
                    ADD | REMOVE => {
                        let i = [REFUSED, ACCEPTED]
                            .iter()
                            .position(|&peer| bytes[3..] == address(peer))
                            .expect("unexpected accept-list address");
                        let status = if opcode == REMOVE && !installed[i] {
                            0x02
                        } else {
                            0
                        };
                        installed[i] = opcode == ADD;
                        f.command_complete(opcode, status);
                    }
                    CLEAR => {
                        installed = [false; 2];
                        f.command_complete(CLEAR, 0);
                    }
                    CREATE => {
                        assert_eq!(bytes[7], 1);
                        f.status(CREATE, 0);
                        if installed == [true, true] {
                            assert!(f.host.next_event().is_none());
                            return;
                        }
                    }
                    CANCEL => f.cancel_complete(),
                    _ => panic!("unexpected controller command {opcode:04x}"),
                }
            }
            panic!("accept-list initiator never had both eligible peers");
        }
        "withdraw-remove" | "withdraw-queued-add" | "withdraw-sent-add" => {
            f.host.reconnect(&[REFUSED.into()]).unwrap();
            assert_eq!(f.until(ADD)[3..], address(REFUSED));
            f.command_complete(ADD, 0x07);
            for _ in 0..12 {
                let (opcode, bytes) = command(&f);
                match opcode {
                    CREATE => f.status(CREATE, 0),
                    CANCEL => f.cancel_complete(),
                    REMOVE => {
                        assert_eq!(bytes[3..], address(REFUSED));
                        if case == "withdraw-remove" {
                            f.host.reconnect(&[]).unwrap();
                        }
                        f.command_complete(REMOVE, 0x02);
                        if case != "withdraw-remove" {
                            if case == "withdraw-queued-add" {
                                assert!(!f.io.can_send(), "repair Add has reached the transport");
                                f.host.reconnect(&[]).unwrap();
                            }
                            let (opcode, bytes) = command(&f);
                            assert_eq!(opcode, ADD);
                            assert_eq!(bytes[3..], address(REFUSED));
                            if case == "withdraw-sent-add" {
                                f.host.reconnect(&[]).unwrap();
                            }
                            f.command_complete(ADD, 0);
                            let (opcode, bytes) = command(&f);
                            assert_eq!(opcode, REMOVE);
                            assert_eq!(bytes[3..], address(REFUSED));
                            f.command_complete(REMOVE, 0);
                        }
                        f.advance(NOW.load(Relaxed) + 60_000);
                        assert!(
                            f.take_packet().is_none(),
                            "withdrawn peer caused controller traffic"
                        );
                        assert!(f.host.next_event().is_none());
                        return;
                    }
                    _ => panic!("unexpected controller command {opcode:04x}"),
                }
            }
            panic!("withdrawal test did not reach Remove");
        }
        _ => panic!("unknown accept-list repair case: {case}"),
    }
}
