//! Messages exchanged between the application task and NimBLE host task.
pub const READY: u32 = 1;
pub const FAILED: u32 = 2;
pub const FOUND: u32 = 3;
pub const CONNECTED: u32 = 4;
pub const SECURITY: u32 = 5;
pub const PROMPT: u32 = 6;
pub const DISCONNECTED: u32 = 7;
pub const SERVICE: u32 = 8;
pub const CHARACTERISTIC: u32 = 9;
pub const DESCRIPTOR: u32 = 10;
pub const DATA: u32 = 11;
pub const COMPLETE: u32 = 12;
pub const NOTIFICATION: u32 = 13;
pub const BONDS: u32 = 14;
pub const FORGOTTEN: u32 = 15;
pub const RESTARTING: u32 = 16;
pub const BOND_RESULT: u32 = 17;
pub const INCOMING: u32 = 18;
pub const INCLUDE: u32 = 19;
pub const DATABASE_OUT_OF_SYNC: u32 = 20;
pub const CACHE_CANDIDATE: u32 = 21;
pub const CACHE_CHANGED: u32 = 22;
pub const OK: u32 = 0;
pub const BUSY: u32 = 1;
pub const CAPACITY: u32 = 2;
pub const CONNECTION: u32 = 3;
pub const AUTH: u32 = 4;
pub const UNSUPPORTED: u32 = 5;
pub const STORAGE: u32 = 6;
pub const OVERFLOW: u32 = 7;
pub const TIMEOUT: u32 = 8;
pub const RADIO: u32 = 9;
pub const REPORT_SIZE: u32 = 10;
pub const CONFIRM: u32 = 0;
pub const ENTER: u32 = 1;
pub const DISPLAY: u32 = 2;
pub const SCAN: u32 = 1;
pub const CONNECT: u32 = 2;
pub const DISCONNECT: u32 = 3;
pub const REPLY: u32 = 4;
pub const SERVICES: u32 = 5;
pub const CHARACTERISTICS: u32 = 6;
pub const DESCRIPTORS: u32 = 7;
pub const READ: u32 = 8;
pub const WRITE: u32 = 9;
pub const FORGET: u32 = 10;
pub const ADOPT: u32 = 11;
pub const SUBSCRIBE: u32 = 12;
pub const IMPORT: u32 = 13;
pub const EXPORT: u32 = 14;
pub const RECONNECT: u32 = 15;
pub const ACCEPT: u32 = 16;
pub const READ_UUID: u32 = 17;
pub const PROMOTE: u32 = 18;
pub const INCLUDES: u32 = 19;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Peer {
    pub address: [u8; 6],
    pub random: u8,
}
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Event {
    pub scan: u64,
    pub token: u32,
    pub request: u32,
    pub number: u32,
    pub peer: Peer,
    pub address: Peer,
    pub start: u16,
    pub end: u16,
    pub handle: u16,
    pub offset: u16,
    pub length: u16,
    pub rssi: i16,
    pub kind: u8,
    pub code: u8,
    pub properties: u8,
    pub bonded: u8,
    pub encrypted: u8,
    // Optional properties use 0 for unknown, 1 for false, and 2 for true.
    pub authenticated: u8,
    pub secure_connections: u8,
    pub key_size: u8,
    // ATT error responses and malformed peer responses set this flag.
    pub att_error: u8,
    // Discovery UUIDs use ATT byte order. The callback consumes bytes synchronously.
    pub data: *const u8,
}
#[repr(C)]
pub(crate) struct Command {
    pub scan: u64,
    pub token: u32,
    pub request: u32,
    pub number: u32,
    pub revision: u32,
    pub peer: Peer,
    pub start: u16,
    pub end: u16,
    pub handle: u16,
    pub length: u16,
    pub kind: u8,
    pub enabled: u8,
    pub pairing: u8,
    pub method: u8,
    pub accept: u8,
    pub response: u8,
    pub descriptor: u8,
    pub fast: u8,
    pub data: [u8; 512],
}
impl Default for Command {
    fn default() -> Self {
        Self {
            scan: 0,
            token: 0,
            request: 0,
            number: 0,
            revision: 0,
            peer: Default::default(),
            start: 0,
            end: 0,
            handle: 0,
            length: 0,
            kind: 0,
            enabled: 0,
            pairing: 0,
            method: 0,
            accept: 0,
            response: 0,
            descriptor: 0,
            fast: 0,
            data: [0; 512],
        }
    }
}
pub(crate) use super::nimble::{
    acknowledge_change, forget_change, revision, schedule, submit, watch_change,
};
pub use super::nimble::{bond_capacity, identity, promote, start};
