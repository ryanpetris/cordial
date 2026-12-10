use super::*;
use embassy_futures::block_on;
#[allow(dead_code)]
mod support {
    use alloc::vec::Vec;
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/cordial-core/tests/support/mod.rs"
    ));
}

#[test]
fn native_callbacks_cannot_replace_committed_identity_roots() {
    let store = Storage::default();
    let mut handle = store.handle(support::Store::default());
    let mut next = 0u64;
    block_on(handle.initialize_identity([2; 6], || {
        next += 1;
        next
    }))
    .unwrap();
    let api = Storage::API;
    let mut bytes = [0; 16];
    unsafe {
        assert_eq!(
            (api.get)(store.context(), 0x534d4952, bytes.as_mut_ptr(), 16),
            16
        );
        assert_eq!(bytes[..8], 1u64.to_be_bytes());
        assert_eq!(bytes[8..], 2u64.to_be_bytes());
        assert_eq!(
            (api.get)(store.context(), 0x534d4552, bytes.as_mut_ptr(), 16),
            16
        );
        assert_eq!(bytes[..8], 3u64.to_be_bytes());
        assert_eq!(bytes[8..], 4u64.to_be_bytes());
        assert_eq!(
            (api.store)(store.context(), 0x534d4952, [9; 16].as_ptr(), 16),
            -1
        );
    }
    assert_eq!(store.error(), Some(Error::Corrupt));
}
