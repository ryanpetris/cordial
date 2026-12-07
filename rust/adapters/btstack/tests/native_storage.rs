#![cfg(feature = "ffi")]
mod native_common;
use cordial_ble_hid::native::{Event, Host as _};
use cordial_core::model::errors::ErrorCode as Error;
use native_common::*;

#[test]
fn storage_failure_is_permanent_and_takes_precedence_over_transport_failure() {
    let mut f = Fixture::new(Some(false));
    f.fail_storage();
    f.io.fail();
    assert!(matches!(
        f.host.next_event(),
        Some(Event::Failed(Error::StorageFailed))
    ));
    assert_eq!(f.host.bonds(), Err(Error::StorageFailed));
    assert_eq!(
        f.host.connect(1, PEER.into(), true),
        Err(Error::StorageFailed)
    );
    f.settle();
    f.advance(10_000);
    f.settle();
    assert!(f.host.next_event().is_none());
}
