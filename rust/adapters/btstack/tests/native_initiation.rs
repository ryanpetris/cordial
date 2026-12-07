#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::model::errors::ErrorCode as Error;
use native_common::*;
#[test]
fn tokens_cancellation_command_failures_and_accept_list_admission() {
    let mut f = Fixture::new(Some(false));
    f.host.connect(1, PEER.into(), true).unwrap();
    f.host.disconnect(1).unwrap();
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Disconnected {
            token: 1,
            error: None
        })
    ));
    assert!(f.host.next_event().is_none());
    for (token, code, error) in [(2, 0x0c, Error::ConnectionFailed), (3, 9, Error::Capacity)] {
        f.host.connect(token, PEER.into(), true).unwrap();
        f.until(0x200d);
        f.status(0x200d, code);
        assert!(
            matches!(f.host.next_event(), Some(Event::Disconnected { token: t, error: Some(e) }) if t == token && e == error)
        );
        assert!(f.host.next_event().is_none());
    }
    f.host.connect(4, PEER.into(), true).unwrap();
    f.until(0x200d);
    f.host.disconnect(4).unwrap();
    f.poll();
    f.status(0x200d, 0);
    f.cancel();
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Disconnected {
            token: 4,
            error: None
        })
    ));
    f.bond(PEER);
    f.host.reconnect(&[PEER.into()]).unwrap();
    let create = f.until(0x200d);
    assert_eq!(create[7], 1);
    f.host.scan(1, true).unwrap();
    f.poll();
    f.status(0x200d, 0);
    f.cancel();
    f.settle();
    f.host.scan(1, false).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(PEER, 0x40);
    let attempt = match f.host.next_event() {
        Some(Event::Incoming { attempt, peer }) => {
            assert_eq!(peer, PEER);
            attempt
        }
        _ => panic!("incoming offer"),
    };
    f.host.incoming(attempt, None).unwrap();
    f.disconnected(0x40);
    assert!(f.host.next_event().is_none());
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(PEER, 0x41);
    let attempt = match f.host.next_event() {
        Some(Event::Incoming { attempt, .. }) => attempt,
        _ => panic!("next incoming offer"),
    };
    f.host.incoming(attempt, Some(99)).unwrap();
    f.host.reconnect(&[]).unwrap();
    f.encrypted(0x41);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Connected {
            token: 99,
            max_output: 61
        })
    ));
    assert!(
        matches!(f.host.next_event(), Some(Event::Security { token: 99, security, .. }) if security.encrypted == Some(true))
    );
    while f.host.next_event().is_some() {}
    f.host.disconnect(99).unwrap();
    f.disconnected(0x41);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Disconnected {
            token: 99,
            error: None
        })
    ));
    assert_eq!(f.host.bonds().unwrap(), [PEER]);
}
