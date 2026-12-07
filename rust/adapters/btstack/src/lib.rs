#![cfg_attr(not(test), no_std)]
extern crate alloc;
#[cfg(test)]
extern crate self as cordial_btstack;
#[cfg(test)]
#[macro_use]
extern crate std;

pub mod storage;
pub mod transport;

#[cfg(feature = "ffi")]
pub use native::combined;
#[cfg(feature = "ffi")]
pub mod sys;

#[cfg(feature = "ffi")]
pub mod native;
#[cfg(feature = "ffi")]
pub mod runtime;

#[cfg(feature = "ffi")]
mod bond_db;
