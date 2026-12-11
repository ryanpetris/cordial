//! Commands for the NimBLE host task and the events it returns.
use cordial_core::{
    bluetooth::ConnectionPeer,
    devices::Peer,
    model::{errors::ErrorCode, link::PromptMethod},
};
use cordial_esp_platform::{bonds::Record, radio::Error};

pub use super::nimble::identity;

pub(crate) enum Message<E> {
    Profile(E),
    Bonds(Vec<Peer>),
    BondResult(u32, Result<Vec<u8>, ErrorCode>),
    Forgotten(u32, Result<(), ErrorCode>),
}

#[derive(Clone)]
pub(crate) struct Command {
    pub token: u32,
    pub request: u32,
    pub revision: u32,
    pub operation: Operation,
}

#[derive(Clone)]
pub(crate) enum Operation {
    Scan {
        scan: u64,
        enabled: bool,
    },
    Reconnect(Box<[ConnectionPeer]>),
    Accept(u32),
    Connect {
        target: ConnectionPeer,
        pairing: bool,
    },
    Disconnect,
    Adopt,
    Promote,
    Reply {
        method: PromptMethod,
        accept: bool,
        number: u32,
    },
    Gatt(Gatt),
    Forget(Peer),
    Import(Box<Record>),
    Export(Peer),
}

#[derive(Clone)]
pub(crate) enum Gatt {
    Services,
    Includes {
        start: u16,
        end: u16,
    },
    Characteristics {
        start: u16,
        end: u16,
    },
    Descriptors {
        start: u16,
        end: u16,
    },
    Read(u16),
    ReadUuid(u16),
    Write {
        handle: u16,
        data: Box<[u8]>,
        response: bool,
    },
    Subscribe {
        cccd: u16,
        indications: bool,
    },
}

pub(crate) fn result(code: Error) -> Result<(), ErrorCode> {
    Err(match code {
        Error::Ok => return Ok(()),
        Error::Busy => ErrorCode::Busy,
        Error::Capacity => ErrorCode::Capacity,
        Error::Connection => ErrorCode::ConnectionFailed,
        Error::Auth => ErrorCode::AuthenticationFailed,
        Error::Unsupported => ErrorCode::UnsupportedHid,
        Error::Storage => ErrorCode::StorageFailed,
        Error::Overflow => ErrorCode::InputOverflow,
        Error::Timeout => ErrorCode::Timeout,
        Error::Radio => ErrorCode::RadioUnavailable,
        Error::ReportSize => ErrorCode::HidReportTooLarge,
    })
}
