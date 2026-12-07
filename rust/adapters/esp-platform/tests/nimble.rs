//! Execute the firmware callbacks against a deterministic SDK fixture.
#![allow(dead_code, unused_imports)]
extern crate self as esp_idf_sys;
#[path = "support/sdk.rs"]
mod sdk;
pub use sdk::*;
pub mod platform {
    pub use crate::sdk::*;
}
#[path = "../../../platforms/esp32s3/src/ble.rs"]
mod ble;
#[path = "../../../platforms/esp32s3/src/bonds.rs"]
mod bonds;
#[path = "support/mock.rs"]
mod mock;
#[path = "../../../platforms/esp32s3/src/nimble.rs"]
mod nimble;

#[allow(clippy::chunks_exact_to_as_chunks)]
#[path = "../../../platforms/esp32s3/src/native.rs"]
mod native;

pub(crate) unsafe fn esp_timer_get_time() -> i64 {
    mock::with(|s| i64::from(s.now) * 1_000)
}
#[allow(non_snake_case)]
pub(crate) unsafe fn vTaskDelay(ticks: u32) {
    mock::with(|s| s.now += ticks);
}

#[unsafe(no_mangle)]
fn _embassy_time_now() -> u64 {
    mock::with(|s| u64::from(s.now)) * embassy_time::TICK_HZ / 1_000
}

#[unsafe(no_mangle)]
fn _embassy_time_schedule_wake(_: u64, _: &std::task::Waker) {
    // Fixtures poll directly after advancing SDK work and time.
}
