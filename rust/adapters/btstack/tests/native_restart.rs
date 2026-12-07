#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::model::errors::ErrorCode as Error;
use native_common::*;
#[test]
fn failed_completion_reports_its_token_before_restart_and_recovers() {
    let mut f = Fixture::new(Some(false));
    f.host.connect(42, PEER.into(), true).unwrap();
    f.until(0x200d);
    f.status(0x200d, 0);
    let mut failed = [0; 21];
    failed[..4].copy_from_slice(&[0x3e, 19, 1, 0x3e]);
    f.receive(&failed);
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Disconnected {
            token: 42,
            error: Some(Error::ConnectionFailed)
        })
    ));
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Restarting(Error::RadioUnavailable))
    ));
    f.settle();
    f.advance(NOW.load(std::sync::atomic::Ordering::Relaxed) + 1001);
    f.settle();
    assert!(matches!(f.host.next_event(), Some(Event::Ready)));
    let at = NOW.load(std::sync::atomic::Ordering::Relaxed);
    f.receive(&[0x10, 1, 3]);
    assert!(matches!(f.host.next_event(), Some(Event::Restarting(_))));
    f.settle();
    assert!(f.host.next_event().is_none());
    f.advance(at + 249);
    f.settle();
    assert!(f.host.next_event().is_none());
    f.advance(at + 250);
    f.settle();
    assert!(matches!(f.host.next_event(), Some(Event::Ready)));
}
