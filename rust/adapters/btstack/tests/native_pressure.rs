#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::model::errors::ErrorCode as Error;
use native_common::*;
#[test]
fn notification_pressure_closes_only_its_link_and_keeps_completion_and_disconnect() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    f.connect(51, PEER, 0x40);
    let mut second = PEER;
    second.address[5] ^= 1;
    f.bond(second);
    f.host.connect(52, second.into(), false).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(second, 0x41);
    f.advance(NOW.load(std::sync::atomic::Ordering::Relaxed) + 301);
    f.encrypted(0x41);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Connected { token: 52, .. })
    ));
    while let Some(event) = f.host.next_event() {
        assert!(matches!(event, Event::Security { token: 52, .. }));
    }
    f.host.read(51, 71, 3, false).unwrap();
    f.take_att();
    for byte in 0..45 {
        f.att(&[0x1b, 3, 0, byte]);
        if byte == 20 || byte == 44 {
            f.acl(0x41, 4, &[0x1b, 3, 0, byte]);
        }
    }
    f.disconnected(0x40);
    let mut complete = 0;
    let mut disconnected = 0;
    let mut values = Vec::new();
    let mut other_values = Vec::new();
    while let Some(event) = f.host.next_event() {
        match event {
            Event::Notification {
                token: 51, data, ..
            } => values.push(data.bytes()[0]),
            Event::Notification {
                token: 52, data, ..
            } => other_values.push(data.bytes()[0]),
            Event::Complete {
                request: 71,
                result: Err(Error::InputOverflow),
                att_error: false,
            } => complete += 1,
            Event::Disconnected {
                token: 51,
                error: Some(Error::InputOverflow),
            } => disconnected += 1,
            event => panic!("unexpected pressure event {}", describe(Some(event))),
        }
    }
    assert_eq!(other_values, [20, 44]);
    assert_eq!(complete, 1);
    assert_eq!(disconnected, 1);
    assert_eq!(values, (0..40).collect::<Vec<_>>());
    assert_eq!(f.host.bonds().unwrap(), [PEER, second]);
    f.acl(0x41, 4, &[0x1b, 3, 0, 0x53]);
    assert!(
        matches!(f.host.next_event(), Some(Event::Notification { token: 52, data, .. }) if data.bytes() == [0x53])
    );
}
