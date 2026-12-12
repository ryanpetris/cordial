use super::*;

pub(crate) fn reset_delivery() {
    with_events(|q| {
        q.clear();
        q.delivery = Delivery::Normal;
    });
}

pub(crate) fn owner() -> Native {
    BONDS.lock(|bonds| *bonds.borrow_mut() = None);
    TAKEN.store(false, Ordering::Release);
    crate::mock::with(|s| s.native_events = true);
    Native::new().unwrap()
}

#[test]
fn early_ready_does_not_mask_a_failed_reset() {
    let _guard = crate::nimble::tests::setup();
    let mut native = owner();
    for _ in 0..=EVENT_CAPACITY {
        receive(Message::Profile(&mut Event::Ready));
    }
    receive(Message::Profile(&mut Event::Ready));
    assert!(matches!(
        native.next_event(),
        Some(Event::Restarting(Error::Capacity))
    ));
    assert!(take_reset_request());
    assert!(native.next_event().is_none());
    receive(Message::Profile(&mut Event::Failed(Error::StorageFailed)));
    receive(Message::Profile(&mut Event::Ready));
    assert!(matches!(
        native.next_event(),
        Some(Event::Failed(Error::StorageFailed))
    ));
    assert!(native.next_event().is_none());
}
