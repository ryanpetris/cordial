//! Source-neutral, volatile device observations. Null explicitly clears a field.
use crate::model::settings::SettingValue;
use serde::{Deserialize, Serialize};

pub const MAX_TEXT: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InfoKey {
    Name,
    Kind,
    Manufacturer,
    Model,
    Serial,
    Firmware,
    Hardware,
    Software,
    VendorIdNamespace,
    VendorId,
    ProductId,
    ProductVersion,
    BatteryPercent,
    BatteryCharging,
}
impl InfoKey {
    pub const ALL: [Self; 14] = [
        Self::Name,
        Self::Kind,
        Self::Manufacturer,
        Self::Model,
        Self::Serial,
        Self::Firmware,
        Self::Hardware,
        Self::Software,
        Self::VendorIdNamespace,
        Self::VendorId,
        Self::ProductId,
        Self::ProductVersion,
        Self::BatteryPercent,
        Self::BatteryCharging,
    ];
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InfoField {
    pub key: InfoKey,
    pub instance: u8,
    pub value: SettingValue,
    pub available: bool,
    pub fresh: bool,
}
impl InfoField {
    pub fn unknown(key: InfoKey, instance: u8) -> Self {
        Self {
            key,
            instance,
            value: SettingValue::Null,
            available: false,
            fresh: false,
        }
    }
}
