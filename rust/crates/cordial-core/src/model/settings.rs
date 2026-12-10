use crate::model::hidpp::{FeatureId, FeatureRevision};
use alloc::{string::String, vec::Vec};
use serde::{Deserialize, Serialize};

/// The settings the firmware knows, each saved and serialized by its name.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
#[repr(u8)]
pub enum SettingKey {
    FnRowDefault = 7,
    BacklightEnabled = 8,
    BacklightMode = 9,
    BacklightLevel = 10,
    BacklightDelayHandsOut = 11,
    BacklightDelayHandsIn = 12,
    BacklightDelayPowered = 13,
    PointerDpi0 = 14,
    PointerDpi1 = 15,
    WheelMode = 16,
    WheelThreshold = 17,
    WheelInvert = 18,
    ThumbwheelInvert = 19,
    BacklightPowerOn = 22,
    BacklightCrown = 23,
    BacklightPowerSave = 24,
    BacklightEffect = 25,
    BacklightCurrentLevel = 26,
    BacklightStatus = 27,
    WheelInfo = 28,
    KeyboardPlatform = 29,
    PowerAutoOff = 30,
}
impl Serialize for SettingKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}
impl<'de> Deserialize<'de> for SettingKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = <&str>::deserialize(deserializer)?;
        Self::from_name(name).ok_or_else(|| serde::de::Error::custom("unknown setting key"))
    }
}

impl SettingKey {
    pub const ALL: [Self; 22] = [
        Self::FnRowDefault,
        Self::BacklightEnabled,
        Self::BacklightMode,
        Self::BacklightLevel,
        Self::BacklightDelayHandsOut,
        Self::BacklightDelayHandsIn,
        Self::BacklightDelayPowered,
        Self::PointerDpi0,
        Self::PointerDpi1,
        Self::WheelMode,
        Self::WheelThreshold,
        Self::WheelInvert,
        Self::ThumbwheelInvert,
        Self::BacklightPowerOn,
        Self::BacklightCrown,
        Self::BacklightPowerSave,
        Self::BacklightEffect,
        Self::BacklightCurrentLevel,
        Self::BacklightStatus,
        Self::WheelInfo,
        Self::KeyboardPlatform,
        Self::PowerAutoOff,
    ];
    pub fn from_name(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.name() == value)
    }
    /// The name a saved preference stores the setting by.
    pub fn name(self) -> &'static str {
        use SettingKey::*;
        match self {
            FnRowDefault => "fn.row_default",
            BacklightEnabled => "backlight.enabled",
            BacklightMode => "backlight.mode",
            BacklightLevel => "backlight.level",
            BacklightDelayHandsOut => "backlight.delay.hands_out",
            BacklightDelayHandsIn => "backlight.delay.hands_in",
            BacklightDelayPowered => "backlight.delay.powered",
            PointerDpi0 => "pointer.dpi.0",
            PointerDpi1 => "pointer.dpi.1",
            WheelMode => "wheel.mode",
            WheelThreshold => "wheel.threshold",
            WheelInvert => "wheel.invert",
            ThumbwheelInvert => "thumbwheel.invert",
            BacklightPowerOn => "backlight.power_on",
            BacklightCrown => "backlight.crown",
            BacklightPowerSave => "backlight.power_save",
            BacklightEffect => "backlight.effect",
            BacklightCurrentLevel => "backlight.current_level",
            BacklightStatus => "backlight.status",
            WheelInfo => "wheel.info",
            KeyboardPlatform => "keyboard.platform",
            PowerAutoOff => "power.auto_off",
        }
    }
    pub fn kind(self) -> SettingType {
        use SettingKey::*;
        match self {
            WheelInfo => SettingType::Text,
            FnRowDefault | KeyboardPlatform | BacklightMode | BacklightEffect | BacklightStatus
            | WheelMode => SettingType::Enum,
            BacklightEnabled | BacklightPowerOn | BacklightCrown | BacklightPowerSave
            | WheelInvert | ThumbwheelInvert => SettingType::Bool,
            _ => SettingType::Integer,
        }
    }
    pub fn writable_feature(self, feature: FeatureId, revision: FeatureRevision) -> bool {
        use SettingKey::*;
        match self {
            FnRowDefault => matches!(
                feature,
                FeatureId::FN_INVERSION
                    | FeatureId::FN_INVERSION_LEGACY
                    | FeatureId::FN_INVERSION_MULTI_HOST
            ),
            KeyboardPlatform => matches!(
                feature,
                FeatureId::DUAL_PLATFORM | FeatureId::MULTI_PLATFORM
            ),
            PowerAutoOff => feature == FeatureId::ADC_MEASUREMENT && revision.0 >= 2,
            BacklightEnabled | BacklightPowerOn | BacklightCrown => feature == FeatureId::BACKLIGHT,
            BacklightPowerSave => feature == FeatureId::BACKLIGHT && revision.0 >= 1,
            BacklightEffect => feature == FeatureId::BACKLIGHT && revision.0 >= 2,
            BacklightMode
            | BacklightLevel
            | BacklightDelayHandsOut
            | BacklightDelayHandsIn
            | BacklightDelayPowered => feature == FeatureId::BACKLIGHT && revision.0 >= 3,
            PointerDpi0 | PointerDpi1 => feature == FeatureId::ADJUSTABLE_DPI,
            WheelMode | WheelThreshold => feature == FeatureId::SMART_SHIFT,
            WheelInvert => feature == FeatureId::HIRES_WHEEL,
            ThumbwheelInvert => feature == FeatureId::THUMBWHEEL,
            _ => false,
        }
    }
    pub fn enum_values(self) -> &'static [&'static str] {
        use SettingKey::*;
        match self {
            KeyboardPlatform => &[
                "windows",
                "windows_embedded",
                "linux",
                "chrome_os",
                "android",
                "mac",
                "ios",
                "webos",
                "tizen",
            ],
            FnRowDefault => &["function_keys", "special_actions"],
            BacklightMode => &["none", "automatic", "temporary_manual", "permanent_manual"],
            BacklightEffect => &[
                "static",
                "none",
                "breathing",
                "contrast",
                "reaction",
                "random",
                "waves",
            ],
            BacklightStatus => &[
                "disabled",
                "battery",
                "automatic",
                "saturated",
                "manual",
                "permanent_manual",
            ],
            WheelMode => &["freespin", "ratchet"],
            _ => &[],
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(untagged, from = "Option<SettingScalar>")]
pub enum SettingValue {
    #[default]
    Null,
    Bool(bool),
    Integer(i64),
    Text(String),
}

// Option handles null without treating an empty map as an untagged unit variant.
#[derive(Deserialize)]
#[serde(untagged)]
enum SettingScalar {
    Bool(bool),
    Integer(i64),
    Text(String),
}

impl From<Option<SettingScalar>> for SettingValue {
    fn from(value: Option<SettingScalar>) -> Self {
        match value {
            None => Self::Null,
            Some(SettingScalar::Bool(value)) => Self::Bool(value),
            Some(SettingScalar::Integer(value)) => Self::Integer(value),
            Some(SettingScalar::Text(value)) => Self::Text(value),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingType {
    Bool,
    Integer,
    Enum,
    Text,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingScope {
    Device,
    CurrentHost,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingState {
    #[default]
    Unmanaged,
    Pending,
    Applying,
    Applied,
    ChangedOnDevice,
    Unsupported,
    Error,
    Uncertain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationSource {
    Read,
    Event,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingOutcome {
    Read,
    Applied,
    Unchanged,
    Unsupported,
    Failed,
    Uncertain,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    pub key: SettingKey,
    #[serde(rename = "type")]
    pub kind: SettingType,
    pub writable: bool,
    pub feature: FeatureId,
    pub feature_version: FeatureRevision,
    pub scope: SettingScope,
    pub choices: Vec<SettingValue>,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub step: Option<i64>,
    pub managed: bool,
    pub desired: SettingValue,
    pub observed: SettingValue,
    pub fresh: bool,
    pub observed_at_ms: Option<u64>,
    pub observation_source: Option<ObservationSource>,
    pub state: SettingState,
    pub error: Option<crate::model::errors::ErrorCode>,
}

impl Setting {
    pub fn accepts(&self, value: &SettingValue) -> bool {
        if !self.writable {
            return false;
        }
        let typed = matches!(
            (self.kind, value),
            (SettingType::Bool, SettingValue::Bool(_))
                | (SettingType::Integer, SettingValue::Integer(_))
                | (SettingType::Enum, SettingValue::Text(_))
        );
        if !typed {
            return false;
        }
        if !self.choices.is_empty() {
            return self.choices.contains(value);
        }
        match value {
            SettingValue::Bool(_) => true,
            SettingValue::Integer(n) => {
                let (Some(min), Some(max), Some(step)) = (self.min, self.max, self.step) else {
                    return false;
                };
                step > 0
                    && min <= *n
                    && *n <= max
                    && (i128::from(*n) - i128::from(min)) % i128::from(step) == 0
            }
            _ => false,
        }
    }
    /// None means no current comparison is available.
    pub fn differs_from_saved(&self) -> Option<bool> {
        (self.managed
            && self.fresh
            && self.observed != SettingValue::Null
            && self.desired != SettingValue::Null)
            .then(|| self.observed != self.desired)
    }
}
