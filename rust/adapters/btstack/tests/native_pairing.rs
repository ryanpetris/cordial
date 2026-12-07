#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::model::{errors::ErrorCode as Error, link::PromptMethod};
use native_common::*;
#[test]
fn pairing_requests_passkey_and_checks_replies() {
    let mut f = Fixture::new(Some(false));
    f.bond(PEER);
    assert_eq!(
        f.host.connect(80, PEER.into(), true),
        Err(Error::AuthenticationFailed)
    );
    assert_eq!(f.host.bonds().unwrap(), [PEER]);
    embassy_futures::block_on(f.host.forget(PEER)).unwrap();
    f.host.connect(81, PEER.into(), true).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    f.connection(PEER, 0x40);
    assert!(
        f.host.bonds().unwrap().is_empty(),
        "fresh pairing starts without a bond"
    );
    let request = f.take_smp();
    assert_eq!(request[0], 1);
    // A legacy DisplayOnly peer requires the host to collect its six-digit passkey.
    f.acl(0x40, 6, &[2, 0, 0, 5, 16, 0, 0]);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Prompt {
            token: 81,
            method: PromptMethod::EnterPasskey,
            value: None
        })
    ));
    assert_eq!(
        f.host
            .pair_reply(81, PromptMethod::EnterPasskey, true, Some("12")),
        Err(Error::InvalidArgs)
    );
    assert_eq!(
        f.host
            .pair_reply(81, PromptMethod::ConfirmPasskey, true, None),
        Err(Error::AuthenticationFailed)
    );
    f.host
        .pair_reply(81, PromptMethod::EnterPasskey, true, Some("123456"))
        .unwrap();
    assert_eq!(
        f.take_smp()[0],
        3,
        "pairing confirm follows the passkey reply"
    );
    f.host.disconnect(81).unwrap();
    f.disconnected(0x40);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Disconnected { token: 81, .. })
    ));
}
