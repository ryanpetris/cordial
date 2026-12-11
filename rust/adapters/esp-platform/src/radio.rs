//! Connection capacity, radio timing, and ATT completion policies.

pub const FAST: u16 = 6;
pub const MEDIUM: u16 = 12;
pub const SLOW: u16 = 24;
const BUDGET: usize = 8;

#[derive(Clone, Copy, Default)]
pub struct Load {
    pub live: usize,
    pub used: usize,
    pub has_fast: bool,
    pub normal_quick: bool,
}
impl Load {
    pub fn add(&mut self, interval: u16, fast: bool) {
        self.live += 1;
        self.used += cost(interval);
        self.has_fast |= interval == FAST;
        self.normal_quick |= !fast && interval <= MEDIUM;
    }
    pub fn fits(self, interval: u16, capacity: usize) -> bool {
        // Reserve a 30 ms interval for every remaining slot.
        self.live < capacity
            && self.used + cost(interval) + capacity - self.live - 1 <= BUDGET
            && (interval != FAST || (self.live <= 1 && !self.has_fast))
    }
    pub fn entitlement(self, fast: bool, capacity: usize) -> u16 {
        if fast && self.fits(FAST, capacity) {
            FAST
        } else if (fast || !self.normal_quick) && self.fits(MEDIUM, capacity) {
            MEDIUM
        } else {
            SLOW
        }
    }
    pub fn requested(self, current: u16, min: u16, max: u16, capacity: usize) -> Option<u16> {
        if (min..=max).contains(&current) {
            return Some(current);
        }
        [FAST, MEDIUM, SLOW]
            .into_iter()
            .filter(|&n| (min..=max).contains(&n) && self.fits(n, capacity))
            .min_by_key(|&n| n.abs_diff(current))
    }
}
pub fn cost(interval: u16) -> usize {
    if interval < MEDIUM {
        4
    } else if interval < SLOW {
        2
    } else {
        1
    }
}
pub fn longer(interval: u16) -> u16 {
    if interval == FAST { MEDIUM } else { SLOW }
}
pub fn backoff(delay: u32) -> u32 {
    if delay == 0 {
        250
    } else {
        (delay * 2).min(4000)
    }
}
pub fn due(now: u32, deadline: u32) -> bool {
    now.wrapping_sub(deadline) as i32 >= 0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Error {
    #[default]
    Ok,
    Busy,
    Capacity,
    Connection,
    Auth,
    Unsupported,
    Storage,
    Overflow,
    Timeout,
    Radio,
    ReportSize,
}
/// SDK values shared by host policies and checked by the firmware bindings.
pub mod codes {
    pub const BLE_HS_EALREADY: u32 = 2;
    pub const BLE_HS_EINVAL: u32 = 3;
    pub const BLE_HS_EMSGSIZE: u32 = 4;
    pub const BLE_HS_ENOENT: u32 = 5;
    pub const BLE_HS_ENOMEM: u32 = 6;
    pub const BLE_HS_ENOTCONN: u32 = 7;
    pub const BLE_HS_ENOTSUP: u32 = 8;
    pub const BLE_HS_EBADDATA: u32 = 10;
    pub const BLE_HS_ETIMEOUT: u32 = 13;
    pub const BLE_HS_EDONE: u32 = 14;
    pub const BLE_HS_EBUSY: u32 = 15;
    pub const BLE_HS_ETIMEOUT_HCI: u32 = 19;
    pub const BLE_HS_ESTORE_FAIL: u32 = 28;
    pub const BLE_HS_EPREEMPTED: u32 = 29;
    pub const BLE_HS_ERR_ATT_BASE: u32 = 256;
    pub const BLE_HS_ERR_HCI_BASE: u32 = 512;
    pub const BLE_HS_ERR_SM_US_BASE: u32 = 1024;
    pub const BLE_HS_ERR_SM_PEER_BASE: u32 = 1280;
    pub const BLE_HS_ERR_HW_BASE: u32 = 1536;
    pub const BLE_ATT_ERR_READ_NOT_PERMITTED: u32 = 2;
    pub const BLE_ATT_ERR_WRITE_NOT_PERMITTED: u32 = 3;
    pub const BLE_ATT_ERR_REQ_NOT_SUPPORTED: u32 = 6;
    pub const BLE_ATT_ERR_ATTR_NOT_FOUND: u32 = 10;
    pub const BLE_ATT_ERR_ATTR_NOT_LONG: u32 = 11;
    pub const BLE_ATT_ERR_INVALID_ATTR_VALUE_LEN: u32 = 13;
    pub const BLE_ERR_UNK_CONN_ID: u32 = 2;
    pub const BLE_ERR_AUTH_FAIL: u32 = 5;
    pub const BLE_ERR_PINKEY_MISSING: u32 = 6;
    pub const BLE_ERR_MEM_CAPACITY: u32 = 7;
    pub const BLE_ERR_CONN_SPVN_TMO: u32 = 8;
    pub const BLE_ERR_CONN_LIMIT: u32 = 9;
    pub const BLE_ERR_CMD_DISALLOWED: u32 = 12;
    pub const BLE_ERR_CONN_REJ_RESOURCES: u32 = 13;
    pub const BLE_ERR_REM_USER_CONN_TERM: u32 = 19;
    pub const BLE_ERR_CONN_PARMS: u32 = 59;
    pub const BLE_ERR_CONN_TERM_MIC: u32 = 61;
}
use codes::*;
const ATT_READ_NOT_PERMITTED: u32 = BLE_HS_ERR_ATT_BASE + BLE_ATT_ERR_READ_NOT_PERMITTED;
const ATT_WRITE_NOT_PERMITTED: u32 = BLE_HS_ERR_ATT_BASE + BLE_ATT_ERR_WRITE_NOT_PERMITTED;
const ATT_REQ_NOT_SUPPORTED: u32 = BLE_HS_ERR_ATT_BASE + BLE_ATT_ERR_REQ_NOT_SUPPORTED;
const ATT_ATTR_NOT_LONG: u32 = BLE_HS_ERR_ATT_BASE + BLE_ATT_ERR_ATTR_NOT_LONG;
const ATT_INVALID_ATTR_VALUE_LEN: u32 = BLE_HS_ERR_ATT_BASE + BLE_ATT_ERR_INVALID_ATTR_VALUE_LEN;
const HCI_MEM_CAPACITY: u32 = BLE_HS_ERR_HCI_BASE + BLE_ERR_MEM_CAPACITY;
const HCI_CMD_DISALLOWED: u32 = BLE_HS_ERR_HCI_BASE + BLE_ERR_CMD_DISALLOWED;
const HCI_CONN_SPVN_TMO: u32 = BLE_HS_ERR_HCI_BASE + BLE_ERR_CONN_SPVN_TMO;
const HCI_AUTH_FAIL: u32 = BLE_HS_ERR_HCI_BASE + BLE_ERR_AUTH_FAIL;
const HCI_PINKEY_MISSING: u32 = BLE_HS_ERR_HCI_BASE + BLE_ERR_PINKEY_MISSING;
const HCI_CONN_TERM_MIC: u32 = BLE_HS_ERR_HCI_BASE + BLE_ERR_CONN_TERM_MIC;
const HCI_CONN_REJ_RESOURCES: u32 = BLE_HS_ERR_HCI_BASE + BLE_ERR_CONN_REJ_RESOURCES;
const HCI_CONN_LIMIT: u32 = BLE_HS_ERR_HCI_BASE + BLE_ERR_CONN_LIMIT;

// NimBLE's documented host error encoding and Bluetooth ATT/HCI status codes.
pub fn operation_error(status: i32) -> Error {
    match status as u32 {
        0 => Error::Ok,
        BLE_HS_ENOTSUP
        | ATT_READ_NOT_PERMITTED
        | ATT_WRITE_NOT_PERMITTED
        | ATT_REQ_NOT_SUPPORTED
        | ATT_ATTR_NOT_LONG => Error::Unsupported,
        BLE_HS_EMSGSIZE | ATT_INVALID_ATTR_VALUE_LEN => Error::ReportSize,
        BLE_HS_ENOMEM => Error::Capacity,
        BLE_HS_ETIMEOUT => Error::Timeout,
        _ => Error::Connection,
    }
}
pub fn completion(status: i32, uuid: bool) -> (Error, bool) {
    // NimBLE terminates listings with EBADDATA for malformed peer responses.
    let att_error = (BLE_HS_ERR_ATT_BASE..BLE_HS_ERR_HCI_BASE).contains(&(status as u32))
        && status != BLE_HS_ERR_ATT_BASE as i32
        || status == BLE_HS_EBADDATA as i32;
    let code = operation_error(status);
    (
        if uuid && att_error {
            Error::Unsupported
        } else if uuid && code == Error::Unsupported {
            Error::Connection
        } else {
            code
        },
        att_error,
    )
}
pub fn bond_error(status: i32) -> Error {
    match status as u32 {
        0 => Error::Ok,
        BLE_HS_ENOMEM | HCI_MEM_CAPACITY => Error::Capacity,
        BLE_HS_EBUSY | BLE_HS_EALREADY | BLE_HS_EPREEMPTED | HCI_CMD_DISALLOWED => Error::Busy,
        BLE_HS_ETIMEOUT | BLE_HS_ETIMEOUT_HCI | HCI_CONN_SPVN_TMO => Error::Timeout,
        BLE_HS_ESTORE_FAIL | BLE_HS_EBADDATA | BLE_HS_ENOENT => Error::Storage,
        _ => Error::Radio,
    }
}
pub fn security_error(status: i32) -> Error {
    // Only rejected keys or a new pairing exchange invalidate a saved bond.
    // Transport failures keep reconnects eligible.
    if matches!(
        status as u32,
        HCI_AUTH_FAIL | HCI_PINKEY_MISSING | HCI_CONN_TERM_MIC
    ) || (BLE_HS_ERR_SM_US_BASE..BLE_HS_ERR_HW_BASE).contains(&(status as u32))
    {
        Error::Auth
    } else {
        Error::Connection
    }
}
pub fn resource_refusal(status: i32) -> bool {
    matches!(
        status as u32,
        HCI_CONN_REJ_RESOURCES | HCI_CONN_LIMIT | HCI_MEM_CAPACITY | BLE_HS_ENOMEM
    )
}

#[derive(Default)]
pub struct Read {
    pub request: u32,
    pub length: u16,
    pub found: bool,
}
impl Read {
    pub fn start(&mut self, request: u32) {
        *self = Self {
            request,
            ..Self::default()
        };
    }
    pub fn chunk(&mut self, request: u32, offset: u16, length: u16) -> Result<bool, Error> {
        if self.request != request {
            return Ok(false);
        }
        // Report maps span multiple ATT responses. The application validates
        // the assembled descriptor, report, or information value.
        if length > 512
            || offset != self.length
            || u32::from(self.length) + u32::from(length) > 2048
        {
            self.request = 0;
            return Err(Error::ReportSize);
        }
        self.length += length;
        Ok(true)
    }
    pub fn finish(&mut self, request: u32, status: i32) -> Option<i32> {
        if self.request != request {
            return None;
        }
        self.request = 0;
        // A fixed-length value can reject a trailing Read Blob after a full
        // Read response. The application checks the report's declared length.
        Some(
            if status == BLE_HS_EDONE as i32
                || status == ATT_ATTR_NOT_LONG as i32 && self.length != 0
            {
                0
            } else {
                status
            },
        )
    }
    pub fn uuid(&mut self, request: u32, length: u16) -> Result<bool, Error> {
        if self.request != request || self.found {
            return Ok(false);
        }
        if length > 512 {
            self.request = 0;
            return Err(Error::ReportSize);
        }
        self.found = true;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entitlements_reserve_every_remaining_slot() {
        for first_fast in [false, true] {
            for second_fast in [false, true] {
                for third_fast in [false, true] {
                    for fourth_fast in [false, true] {
                        let mut load = Load::default();
                        for fast in [first_fast, second_fast, third_fast, fourth_fast] {
                            let interval = load.entitlement(fast, 4);
                            assert!(load.fits(interval, 4));
                            load.add(interval, fast);
                        }
                        assert!(load.used <= BUDGET);
                    }
                }
            }
        }
        let mut load = Load::default();
        assert_eq!(load.entitlement(false, 4), MEDIUM);
        assert_eq!(load.entitlement(true, 4), FAST);
        load.add(FAST, true);
        assert_eq!(load.entitlement(true, 4), MEDIUM);
        load.add(MEDIUM, false);
        assert_eq!(load.entitlement(true, 4), SLOW);
        assert_eq!(load.requested(FAST, FAST, SLOW, 4), Some(FAST));
        assert_eq!(load.requested(FAST, MEDIUM, SLOW, 4), Some(SLOW));
        assert_eq!(load.requested(FAST, 7, 11, 4), None);
    }
    #[test]
    fn retry_backoff_and_wrapped_deadlines() {
        let mut delay = 0;
        for expected in [250, 500, 1000, 2000, 4000, 4000, 4000] {
            delay = backoff(delay);
            assert_eq!(delay, expected);
        }
        assert!(!due(u32::MAX - 10, 5));
        assert!(due(5, 5));
        assert!(due(6, 5));
        assert_eq!(longer(FAST), MEDIUM);
        assert_eq!(longer(MEDIUM), SLOW);
        assert_eq!(longer(SLOW), SLOW);
    }
    #[test]
    fn att_capacity_capability_and_peer_errors_are_distinct() {
        for code in [8, 0x102, 0x103, 0x106, 0x10b] {
            assert_eq!(operation_error(code), Error::Unsupported);
        }
        for code in [4, 0x10d] {
            assert_eq!(operation_error(code), Error::ReportSize);
        }
        assert_eq!(operation_error(6), Error::Capacity);
        assert_eq!(operation_error(13), Error::Timeout);
        assert_eq!(completion(8, true), (Error::Connection, false));
        for code in [0x102, 0x103, 0x106, 0x10b, 0x10d, 10] {
            assert_eq!(completion(code, true), (Error::Unsupported, true));
        }
        assert_eq!(completion(0, true), (Error::Ok, false));
    }
    #[test]
    fn bond_errors_keep_radio_busy_capacity_timeout_and_storage_distinct() {
        for (codes, expected) in [
            (&[0][..], Error::Ok),
            (&[6, 0x207], Error::Capacity),
            (&[15, 2, 29, 0x20c], Error::Busy),
            (&[13, 19, 0x208], Error::Timeout),
            (&[28, 10, 5], Error::Storage),
            (&[0x212, 22], Error::Radio),
        ] {
            for &code in codes {
                assert_eq!(bond_error(code), expected);
            }
        }
    }
    #[test]
    fn disconnect_during_encryption_invalidates_only_rejected_keys() {
        for code in [0x205, 0x206, 0x23d, 0x401, 0x505] {
            assert_eq!(security_error(code), Error::Auth);
        }
        for code in [13, 0x208, 0x213, 0x216, 0x222, 0x23e] {
            assert_eq!(security_error(code), Error::Connection);
        }
    }
    #[test]
    fn descriptor_reads_span_reports_and_ignore_late_callbacks() {
        let mut read = Read::default();
        read.start(7);
        assert_eq!(read.chunk(8, 0, 512), Ok(false));
        for offset in [0, 512, 1024, 1536] {
            assert_eq!(read.chunk(7, offset, 512), Ok(true));
        }
        assert_eq!(read.chunk(7, 2048, 1), Err(Error::ReportSize));
        assert_eq!(read.finish(7, 14), None);
        read.start(9);
        assert_eq!(read.chunk(9, 0, 512), Ok(true));
        assert_eq!(read.finish(9, 0x10b), Some(0));
        read.start(10);
        assert_eq!(read.finish(10, 0x10b), Some(0x10b));
        read.start(11);
        assert_eq!(read.chunk(11, 1, 1), Err(Error::ReportSize));
        read.start(12);
        assert_eq!(read.chunk(12, 0, 513), Err(Error::ReportSize));
    }
    #[test]
    fn uuid_reads_deliver_only_first_value() {
        let mut read = Read::default();
        read.start(1);
        assert_eq!(read.uuid(2, 1), Ok(false));
        assert_eq!(read.uuid(1, 512), Ok(true));
        assert_eq!(read.uuid(1, 1), Ok(false));
        assert_eq!(read.finish(1, 14), Some(0));
        read.start(2);
        assert_eq!(read.uuid(2, 513), Err(Error::ReportSize));
        assert_eq!(read.finish(2, 14), None);
    }
}
