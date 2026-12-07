#![cfg(feature = "ffi")]
mod native_common;
#[test]
fn failed_supported_states_query_is_exclusive() {
    native_common::Fixture::new(None);
}
