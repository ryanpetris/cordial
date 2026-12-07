#![cfg(feature = "ffi")]
mod native_common;

use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::model::errors::ErrorCode as Error;
use native_common::{Fixture, NOW, PEER};
use std::{process::Command, sync::atomic::Ordering::Relaxed};

const RESET: u16 = 0x0c03;
const SUPPORTED_COMMANDS: u16 = 0x1002;
const SUPPORTED_STATES: u16 = 0x201c;
const ADD: u16 = 0x2011;
const CREATE: u16 = 0x200d;

fn assert_quiet(f: &mut Fixture) {
    let event = f.host.next_event();
    assert!(
        event.is_none(),
        "unexpected event: {}",
        native_common::describe(event)
    );
    assert!(f.take_packet().is_none(), "unexpected controller traffic");
}

fn await_restart(f: &mut Fixture) {
    assert!(f.io.can_send(), "transport has already sent the command");
    let at = NOW.load(Relaxed);
    f.advance(at + 6000);
    assert_quiet(f);
    f.advance(at + 12_000);
    let event = f.host.next_event();
    assert!(
        matches!(event, Some(Event::Restarting(Error::RadioUnavailable))),
        "missing restart: {}",
        native_common::describe(event)
    );
    f.advance(at + 13_001);
    f.until(RESET);
}

fn complete_startup(f: &mut Fixture) {
    f.command_complete(RESET, 0);
    f.settle();
    assert!(matches!(f.host.next_event(), Some(Event::Ready)));
    assert_quiet(f);
}

#[test]
fn controller_waits() {
    let Ok(case) = std::env::var("CORDIAL_CONTROLLER_WAIT") else {
        for case in [
            "startup",
            "supported-states",
            "missing-status",
            "delayed-status",
        ] {
            let status = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "controller_waits"])
                .env("CORDIAL_CONTROLLER_WAIT", case)
                .status()
                .unwrap();
            assert!(status.success(), "{case}");
        }
        return;
    };
    match case.as_str() {
        "startup" | "supported-states" => {
            let mut f = Fixture::start();
            f.until(RESET);
            let silent = if case == "startup" {
                SUPPORTED_COMMANDS
            } else {
                SUPPORTED_STATES
            };
            for _ in 0..2 {
                f.command_complete(RESET, 0);
                f.until(silent);
                assert_eq!(f.host.scan(1, true), Err(Error::RadioUnavailable));
                await_restart(&mut f);
            }
            complete_startup(&mut f);
            f.advance(NOW.load(Relaxed) + 60_000);
            assert_quiet(&mut f);
        }
        "missing-status" | "delayed-status" => {
            let mut f = Fixture::new(Some(false));
            f.host.reconnect(&[PEER.into()]).unwrap();
            f.until(ADD);
            // Time spent programming the list does not count toward Create's ACK deadline.
            f.advance(NOW.load(Relaxed) + 6000);
            assert_quiet(&mut f);
            f.command_complete(ADD, 0);
            assert!(!f.io.can_send(), "Create is queued for transport");
            f.advance(NOW.load(Relaxed) + 12_000);
            let event = f.host.next_event();
            assert!(
                event.is_none(),
                "event before transport completion: {}",
                native_common::describe(event)
            );
            let create = f.take_packet().expect("queued Create command");
            assert_eq!(create.kind, 1);
            assert_eq!(create.data()[..2], CREATE.to_le_bytes());
            assert_eq!(create.data()[7], 1);
            f.io.finish_outbound(true);
            f.poll();
            if case == "missing-status" {
                // An unrelated completion with no returned credit is not the Create ACK.
                f.receive(&[0x0e, 4, 0, 0x0b, 0x20, 0]);
                await_restart(&mut f);
                complete_startup(&mut f);
            } else {
                f.advance(NOW.load(Relaxed) + 6000);
                assert_quiet(&mut f);
                f.status(CREATE, 0);
                f.advance(NOW.load(Relaxed) + 600_000);
                assert_quiet(&mut f);
                f.host.scan(1, true).unwrap();
                f.cancel();
                f.until(0x200c);
            }
        }
        _ => panic!("unknown controller wait: {case}"),
    }
}
