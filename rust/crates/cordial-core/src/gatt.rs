//! Stored GATT attributes and the HID and information handles they describe.

use crate::{
    bluetooth::{LAYOUT_REPORTS, LAYOUT_SERVICES, LayoutReport, ReportType},
    model::errors::ErrorCode,
};
use alloc::vec::Vec;

/// Most rows in a saved GATT table.
pub const MAX_ATTRIBUTES: usize = 256;
const MAX_VALUE_LEN: usize = 19;
const MAX_INFORMATION: usize = 32;
const MAX_BATTERIES: u8 = 4;

const PRIMARY_SERVICE: u16 = 0x2800;
const INCLUDED_SERVICE: u16 = 0x2802;
const CHARACTERISTIC: u16 = 0x2803;
const CCCD: u16 = 0x2902;
const PRESENTATION_FORMAT: u16 = 0x2904;
const REPORT_REFERENCE: u16 = 0x2908;
const GENERIC_ACCESS: u16 = 0x1800;
/// Generic Attribute service UUID.
pub const GENERIC_ATTRIBUTE: u16 = 0x1801;
/// Service Changed characteristic UUID.
pub const SERVICE_CHANGED: u16 = 0x2a05;
/// Database Hash characteristic UUID.
pub const DATABASE_HASH: u16 = 0x2b2a;
const CLIENT_SUPPORTED_FEATURES: u16 = 0x2b29;
const DEVICE_INFORMATION: u16 = 0x180a;
const BATTERY: u16 = 0x180f;
const HID: u16 = 0x1812;
const BATTERY_LEVEL: u16 = 0x2a19;
const REPORT_MAP: u16 = 0x2a4b;
const REPORT: u16 = 0x2a4d;
const PROTOCOL_MODE: u16 = 0x2a4e;

/// The last discovery scope that needs this service: all (0), HID and information (1), or HID (2).
pub fn service_rank(uuid: Uuid) -> u8 {
    match uuid.as_u16() {
        Some(HID) => 2,
        Some(BATTERY | DEVICE_INFORMATION | GENERIC_ACCESS) => 1,
        _ => 0,
    }
}

/// A UUID in its original ATT width and byte order.
#[derive(Clone, Copy, Debug, Eq)]
pub struct Uuid {
    bytes: [u8; 16],
    len: u8,
}

impl PartialEq for Uuid {
    /// A 16-bit UUID equals its 128-bit Bluetooth Base UUID form.
    fn eq(&self, other: &Self) -> bool {
        match (self.as_u16(), other.as_u16()) {
            (None, None) => self.bytes == other.bytes,
            (a, b) => a == b,
        }
    }
}

impl From<u16> for Uuid {
    fn from(value: u16) -> Self {
        let mut bytes = [0; 16];
        bytes[..2].copy_from_slice(&value.to_le_bytes());
        Self { bytes, len: 2 }
    }
}

impl Uuid {
    /// Reads a 2- or 16-byte ATT UUID.
    pub fn from_wire(bytes: &[u8]) -> Result<Self, ErrorCode> {
        match bytes {
            &[lo, hi] => Ok(u16::from_le_bytes([lo, hi]).into()),
            _ => Ok(Self {
                bytes: bytes.try_into().map_err(|_| ErrorCode::UnsupportedHid)?,
                len: 16,
            }),
        }
    }

    pub fn as_wire(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    /// The 16-bit value of a 16-bit UUID, or of its 128-bit Bluetooth Base UUID form.
    pub fn as_u16(self) -> Option<u16> {
        const BASE: [u8; 12] = [
            0xfb, 0x34, 0x9b, 0x5f, 0x80, 0x00, 0x00, 0x80, 0x00, 0x10, 0x00, 0x00,
        ];
        let short = if self.len == 2 {
            [self.bytes[0], self.bytes[1]]
        } else if self.bytes[..12] == BASE && self.bytes[14..] == [0, 0] {
            [self.bytes[12], self.bytes[13]]
        } else {
            return None;
        };
        Some(u16::from_le_bytes(short))
    }
}

/// A declaration or descriptor. Characteristic value handles have no row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Attribute {
    handle: u16,
    end_handle: u16,
    kind: Uuid,
    value_len: u8,
    value: [u8; MAX_VALUE_LEN],
}

impl Attribute {
    pub fn primary_service(start: u16, end: u16, uuid: Uuid) -> Result<Self, ErrorCode> {
        Self::new(start, PRIMARY_SERVICE.into(), uuid.as_wire(), end)
    }

    pub fn included_service(
        handle: u16,
        start: u16,
        end: u16,
        uuid: Option<u16>,
    ) -> Result<Self, ErrorCode> {
        let mut value = [0; 6];
        value[..2].copy_from_slice(&start.to_le_bytes());
        value[2..4].copy_from_slice(&end.to_le_bytes());
        let len = if let Some(uuid) = uuid {
            value[4..].copy_from_slice(&uuid.to_le_bytes());
            6
        } else {
            4
        };
        Self::new(handle, INCLUDED_SERVICE.into(), &value[..len], 0)
    }

    pub fn characteristic(
        declaration: u16,
        properties: u8,
        value_handle: u16,
        uuid: Uuid,
    ) -> Result<Self, ErrorCode> {
        let mut value = [0; MAX_VALUE_LEN];
        value[0] = properties;
        value[1..3].copy_from_slice(&value_handle.to_le_bytes());
        let uuid = uuid.as_wire();
        value[3..3 + uuid.len()].copy_from_slice(uuid);
        Self::new(
            declaration,
            CHARACTERISTIC.into(),
            &value[..3 + uuid.len()],
            0,
        )
    }

    /// Keeps the two-byte value of a Report Reference descriptor and no other value.
    pub fn descriptor(handle: u16, uuid: Uuid, value: &[u8]) -> Result<Self, ErrorCode> {
        let keep = uuid.as_u16() == Some(REPORT_REFERENCE) && value.len() == 2;
        Self::new(handle, uuid, if keep { value } else { &[] }, 0)
    }

    /// Reads a row with storage-width handles and ATT-order type and value bytes.
    pub fn from_stored(
        handle: u32,
        kind: &[u8],
        value: &[u8],
        end_handle: u32,
    ) -> Result<Self, ErrorCode> {
        let handle = u16::try_from(handle).map_err(|_| ErrorCode::UnsupportedHid)?;
        let end_handle = u16::try_from(end_handle).map_err(|_| ErrorCode::UnsupportedHid)?;
        Self::new(handle, Uuid::from_wire(kind)?, value, end_handle)
    }

    fn new(handle: u16, kind: Uuid, value: &[u8], end_handle: u16) -> Result<Self, ErrorCode> {
        if handle == 0 || value.len() > MAX_VALUE_LEN {
            return Err(ErrorCode::UnsupportedHid);
        }
        if kind.as_u16() == Some(PRIMARY_SERVICE) {
            if end_handle < handle {
                return Err(ErrorCode::UnsupportedHid);
            }
            Uuid::from_wire(value)?;
        } else if end_handle != 0 {
            return Err(ErrorCode::UnsupportedHid);
        }
        let mut row = Self {
            handle,
            end_handle,
            kind,
            value_len: value.len() as u8,
            value: [0; MAX_VALUE_LEN],
        };
        row.value[..value.len()].copy_from_slice(value);
        Ok(row)
    }

    fn value(&self) -> &[u8] {
        &self.value[..usize::from(self.value_len)]
    }

    /// Returns the handle, type bytes, value bytes, and service end handle.
    pub fn stored_parts(&self) -> (u32, &[u8], &[u8], u32) {
        (
            self.handle.into(),
            self.kind.as_wire(),
            self.value(),
            self.end_handle.into(),
        )
    }
}

/// A primary service range and UUID as reported by discovery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PrimaryService {
    pub start: u16,
    pub end: u16,
    pub uuid: Uuid,
}

/// The device's declarations and descriptors in ascending handle order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Table(Vec<Attribute>);

impl Table {
    /// Sorts and validates the collected rows without allocating another table.
    pub fn new(mut rows: Vec<Attribute>) -> Result<Self, ErrorCode> {
        if rows.len() > MAX_ATTRIBUTES {
            return Err(ErrorCode::Capacity);
        }
        rows.sort_unstable_by_key(|row| row.handle);
        if rows.windows(2).any(|pair| pair[0].handle == pair[1].handle) {
            return Err(ErrorCode::UnsupportedHid);
        }
        Ok(Self(rows))
    }

    pub fn rows(&self) -> &[Attribute] {
        &self.0
    }

    /// Compare this iterator with a handle-ordered discovery using `Iterator::eq`.
    pub fn primary_services(&self) -> impl Iterator<Item = PrimaryService> + '_ {
        self.0.iter().filter_map(|row| {
            if row.kind.as_u16() != Some(PRIMARY_SERVICE) {
                return None;
            }
            Some(PrimaryService {
                start: row.handle,
                end: row.end_handle,
                uuid: Uuid::from_wire(row.value()).ok()?,
            })
        })
    }

    /// Finds the first valid characteristic value handle for a standard UUID.
    pub fn value_handle(&self, uuid: u16) -> Option<u16> {
        self.primary_services()
            .flat_map(|service| self.characteristics(service))
            .find(|c| c.uuid == Some(uuid) && c.valid_handle())
            .map(|c| c.value)
    }

    fn gatt_characteristic(&self, uuid: u16) -> Option<Characteristic<'_>> {
        self.primary_services()
            .filter(|s| s.uuid.as_u16() == Some(GENERIC_ATTRIBUTE))
            .flat_map(|service| self.characteristics(service))
            .find(|c| c.uuid == Some(uuid) && c.valid_handle())
    }

    /// Service Changed value, its CCCD (zero if missing), and characteristic properties.
    pub fn service_changed(&self) -> Option<(u16, u16, u8)> {
        let c = self.gatt_characteristic(SERVICE_CHANGED)?;
        let cccd = c
            .descriptors()
            .find(|row| row.kind.as_u16() == Some(CCCD))
            .map_or(0, |row| row.handle);
        Some((c.value, cccd, c.properties))
    }

    /// Client Supported Features in the Generic Attribute service.
    pub fn client_supported_features(&self) -> Option<u16> {
        self.gatt_characteristic(CLIENT_SUPPORTED_FEATURES)
            .filter(|c| c.properties & 0x0a == 0x0a)
            .map(|c| c.value)
    }

    /// Returns a Report's declaration, Report Reference handle, and expected reference bytes.
    pub fn report_binding(&self, report: LayoutReport) -> Option<(u16, u16, [u8; 2])> {
        let service = self
            .primary_services()
            .filter(|s| s.uuid.as_u16() == Some(HID))
            .nth(usize::from(report.service))?;
        let c = self
            .characteristics(service)
            .find(|c| c.uuid == Some(REPORT) && c.value == report.value && c.valid_handle())?;
        let mut references = c
            .descriptors()
            .filter(|row| row.kind.as_u16() == Some(REPORT_REFERENCE));
        let reference = references.next()?;
        let bytes: [u8; 2] = reference.value().try_into().ok()?;
        if references.next().is_some()
            || parse_report_reference(&bytes)? != (report.id, report.kind)
        {
            return None;
        }
        Some((c.declaration, reference.handle, bytes))
    }

    fn characteristics(&self, service: PrimaryService) -> impl Iterator<Item = Characteristic<'_>> {
        let start = self.0.partition_point(|row| row.handle <= service.start);
        let end = self.0.partition_point(|row| row.handle <= service.end);
        let rows = &self.0[start..end];
        let mut declarations = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.kind.as_u16() == Some(CHARACTERISTIC))
            .peekable();

        core::iter::from_fn(move || {
            let (index, row) = declarations.next()?;
            let (next, end) = declarations
                .peek()
                .map_or((rows.len(), service.end), |(next, row)| {
                    (*next, row.handle - 1)
                });
            Some(Characteristic::parse(row, &rows[index + 1..next], end))
        })
    }

    /// Finds the handles needed to set up HID and read optional device information.
    pub fn interpret(&self) -> Result<Handles, ErrorCode> {
        let mut previous_end = 0;
        let mut hid_count = 0;
        for service in self.primary_services() {
            if service.start <= previous_end {
                return Err(ErrorCode::UnsupportedHid);
            }
            previous_end = service.end;
            hid_count += usize::from(service.uuid.as_u16() == Some(HID));
        }
        if hid_count == 0 {
            return Err(ErrorCode::UnsupportedHid);
        }
        if hid_count > LAYOUT_SERVICES {
            return Err(ErrorCode::Capacity);
        }

        let mut services = Vec::new();
        services
            .try_reserve_exact(hid_count)
            .map_err(|_| ErrorCode::Capacity)?;
        let mut reports = Vec::new();
        for service in self
            .primary_services()
            .filter(|s| s.uuid.as_u16() == Some(HID))
        {
            let mut report_map = None;
            let mut protocol_mode = None;
            for c in self.characteristics(service) {
                match c.uuid {
                    Some(REPORT_MAP | REPORT) if !c.valid_handle() => {
                        return Err(ErrorCode::UnsupportedHid);
                    }
                    Some(REPORT_MAP) => {
                        if report_map.replace(c.value).is_some() {
                            return Err(ErrorCode::UnsupportedHid);
                        }
                    }
                    Some(PROTOCOL_MODE) if c.valid_handle() && c.properties & 0x0c != 0 => {
                        protocol_mode.get_or_insert(ProtocolMode {
                            value: c.value,
                            properties: c.properties,
                        });
                    }
                    Some(REPORT) => add_report(&mut reports, services.len() as u16, c)?,
                    _ => {}
                }
            }
            services.push(HidService {
                report_map: report_map.ok_or(ErrorCode::UnsupportedHid)?,
                protocol_mode,
            });
        }

        if !reports
            .iter()
            .any(|report| report.kind == ReportType::Input)
        {
            return Err(ErrorCode::UnsupportedHid);
        }
        let (information, batteries) = self.information();
        Ok(Handles {
            services,
            reports,
            information,
            batteries,
        })
    }

    fn information(&self) -> (heapless::Vec<InformationEndpoint, MAX_INFORMATION>, u8) {
        let mut endpoints = heapless::Vec::new();
        let mut batteries = 0;
        for uuid in [BATTERY, DEVICE_INFORMATION, GENERIC_ACCESS] {
            for service in self
                .primary_services()
                .filter(|s| s.uuid.as_u16() == Some(uuid))
            {
                let instance = if uuid == BATTERY {
                    if batteries == MAX_BATTERIES {
                        break;
                    }
                    batteries += 1;
                    batteries - 1
                } else {
                    0
                };
                for c in self.characteristics(service) {
                    if endpoints.is_full() {
                        break;
                    }
                    let Some(characteristic_uuid) = c.uuid else {
                        continue;
                    };
                    let wanted = match uuid {
                        BATTERY => is_battery_value(characteristic_uuid),
                        DEVICE_INFORMATION => {
                            matches!(characteristic_uuid, 0x2a24..=0x2a29 | 0x2a50)
                        }
                        _ => matches!(characteristic_uuid, 0x2a00 | 0x2a01),
                    };
                    if !wanted || c.properties & 0x02 == 0 || !c.valid_handle() {
                        continue;
                    }
                    let cccd = c
                        .descriptors()
                        .find(|row| {
                            is_battery_value(characteristic_uuid) && row.kind.as_u16() == Some(CCCD)
                        })
                        .map_or(0, |row| row.handle);
                    let _ = endpoints.push(InformationEndpoint {
                        uuid: characteristic_uuid,
                        instance,
                        value: c.value,
                        properties: c.properties,
                        cccd,
                    });
                    if characteristic_uuid == BATTERY_LEVEL {
                        for row in c
                            .descriptors()
                            .filter(|row| row.kind.as_u16() == Some(PRESENTATION_FORMAT))
                        {
                            if endpoints
                                .push(InformationEndpoint {
                                    uuid: PRESENTATION_FORMAT,
                                    instance,
                                    value: row.handle,
                                    properties: 0x02,
                                    cccd: 0,
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            }
        }
        (endpoints, batteries)
    }
}

/// Handles grouped by their use at connection setup.
#[derive(Debug)]
pub struct Handles {
    /// HID services in handle order, indexed by `ServiceId`.
    pub services: Vec<HidService>,
    pub reports: Vec<LayoutReport>,
    /// Battery endpoints first, then device information and generic access.
    pub information: heapless::Vec<InformationEndpoint, MAX_INFORMATION>,
    pub batteries: u8,
}

/// The Report Map of a HID service and its Protocol Mode when that can be written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HidService {
    pub report_map: u16,
    pub protocol_mode: Option<ProtocolMode>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProtocolMode {
    pub value: u16,
    pub properties: u8,
}

/// A readable characteristic or Battery Level Presentation Format descriptor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InformationEndpoint {
    pub uuid: u16,
    pub instance: u8,
    pub value: u16,
    pub properties: u8,
    /// The CCCD of a battery value. Zero for every other endpoint.
    pub cccd: u16,
}

/// Whether a report delivers data through its CCCD.
pub fn report_notifying(kind: ReportType, properties: u8) -> bool {
    kind == ReportType::Input || (kind == ReportType::Feature && properties & 0x30 != 0)
}

/// Whether this information UUID is a battery value that can be polled or subscribed to.
pub fn is_battery_value(uuid: u16) -> bool {
    matches!(uuid, BATTERY_LEVEL | 0x2bed | 0x2bf0 | 0x2be9)
}

struct Characteristic<'a> {
    declaration: u16,
    end: u16,
    uuid: Option<u16>,
    properties: u8,
    value: u16,
    attributes: &'a [Attribute],
}

impl<'a> Characteristic<'a> {
    /// A declaration that does not decode still bounds its neighbours. It has no UUID and no
    /// valid value handle, so nothing uses it.
    fn parse(row: &Attribute, attributes: &'a [Attribute], end: u16) -> Self {
        let (properties, value, uuid) = match row.value().split_first_chunk() {
            Some((&[properties, lo, hi], uuid)) => (
                properties,
                u16::from_le_bytes([lo, hi]),
                Uuid::from_wire(uuid).ok().and_then(Uuid::as_u16),
            ),
            None => (0, 0, None),
        };
        Self {
            declaration: row.handle,
            end,
            uuid,
            properties,
            value,
            attributes,
        }
    }

    fn valid_handle(&self) -> bool {
        self.declaration < self.value && self.value <= self.end
    }

    fn descriptors(&self) -> impl Iterator<Item = &'a Attribute> {
        self.attributes.iter().filter(|row| row.handle > self.value)
    }
}

fn parse_report_reference(bytes: &[u8]) -> Option<(u8, ReportType)> {
    Some(match *bytes {
        [id, 1] => (id, ReportType::Input),
        [id, 2] => (id, ReportType::Output),
        [id, 3] => (id, ReportType::Feature),
        _ => return None,
    })
}

fn add_report(
    reports: &mut Vec<LayoutReport>,
    service: u16,
    c: Characteristic<'_>,
) -> Result<(), ErrorCode> {
    let mut reference = None;
    let mut cccd = 0;
    for row in c.descriptors() {
        match row.kind.as_u16() {
            Some(CCCD) if cccd == 0 => cccd = row.handle,
            Some(REPORT_REFERENCE) if reference.is_none() => reference = Some(row.value()),
            Some(CCCD | REPORT_REFERENCE) => return Err(ErrorCode::UnsupportedHid),
            _ => {}
        }
    }
    let (id, kind) = reference
        .and_then(parse_report_reference)
        .ok_or(ErrorCode::UnsupportedHid)?;
    if kind == ReportType::Input && c.properties & 0x30 == 0
        || report_notifying(kind, c.properties) && cccd == 0
        || reports
            .iter()
            .any(|r| r.service == service && r.kind == kind && r.id == id)
    {
        return Err(ErrorCode::UnsupportedHid);
    }
    if reports.len() == LAYOUT_REPORTS {
        return Err(ErrorCode::Capacity);
    }
    reports.try_reserve(1).map_err(|_| ErrorCode::Capacity)?;
    reports.push(LayoutReport {
        service,
        kind,
        id,
        value: c.value,
        properties: c.properties,
        cccd,
    });
    Ok(())
}
