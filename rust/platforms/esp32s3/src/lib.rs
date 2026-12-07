#[cfg(feature = "esp-nimble")]
pub mod ble;
#[cfg(feature = "esp-nimble")]
mod bonds;
#[cfg(feature = "btstack")]
pub mod controller;
mod flash;
pub mod indicator;
#[cfg(feature = "esp-nimble")]
pub mod native;
#[cfg(feature = "esp-nimble")]
mod nimble;
pub mod platform;
pub mod runtime;
pub mod storage;
pub mod usb;

pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
