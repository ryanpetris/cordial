//! Saved HID layouts. Each bonded device's file is an optional cache that lets
//! a later connection admit input without rediscovering the device. A missing,
//! unreadable, or unusable file means the backend discovers the device instead.
use crate::bluetooth::{DatabaseHash, Layout, ReportMap};
use crate::gatt::{Attribute, MAX_ATTRIBUTES, Table};
use crate::model::identifiers::Transport;
use crate::storage::{self, Error, RecordKey, RecordStore, record_key};
use alloc::vec::Vec;
use cordial_protocol::storage as saved;
use prost::Message;

fn key(device: u64) -> RecordKey {
    record_key(5, device)
}

fn saved_attribute(row: &Attribute) -> saved::Attribute {
    let (handle, kind, value, end_handle) = row.stored_parts();
    saved::Attribute {
        handle,
        r#type: kind.into(),
        value: value.into(),
        end_handle,
    }
}

/// The saved form of `layout`. After the format field, report maps are written straight from the
/// layout, followed by the remaining fields.
pub fn encode(layout: &Layout) -> Result<Vec<u8>, Error> {
    let rest = saved::Layout {
        maps: Vec::new(),
        attributes: layout.table.as_ref().map_or_else(Vec::new, |table| {
            table.rows().iter().map(saved_attribute).collect()
        }),
        database_hash: layout.hash.map_or_else(Vec::new, |hash| hash.0.into()),
        ..saved::Layout::default()
    };
    let maps: usize = layout
        .maps
        .iter()
        .map(|map| prost::encoding::bytes::encoded_len(2, &map.0))
        .sum();
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(
            prost::encoding::uint32::encoded_len(1, &saved::CURRENT_FORMAT)
                + maps
                + rest.encoded_len(),
        )
        .map_err(|_| Error::Unavailable)?;
    prost::encoding::uint32::encode(1, &saved::CURRENT_FORMAT, &mut bytes);
    for map in &layout.maps {
        prost::encoding::bytes::encode(2, &map.0, &mut bytes);
    }
    rest.encode(&mut bytes).map_err(|_| Error::TooLarge)?;
    Ok(bytes)
}
/// The layout a saved file holds, not yet checked for use.
pub fn decode(bytes: &[u8]) -> Result<Layout, Error> {
    let saved: saved::Layout = storage::decode(bytes)?;
    let table = if saved.attributes.is_empty() {
        None
    } else {
        if saved.attributes.len() > MAX_ATTRIBUTES {
            return Err(Error::Corrupt);
        }
        let rows = saved
            .attributes
            .iter()
            .map(|row| Attribute::from_stored(row.handle, &row.r#type, &row.value, row.end_handle));
        Some(
            Table::new(rows.collect::<Result<_, _>>().map_err(|_| Error::Corrupt)?)
                .map_err(|_| Error::Corrupt)?,
        )
    };
    Ok(Layout {
        maps: saved.maps.into_iter().map(ReportMap).collect(),
        table,
        hash: match saved.database_hash.as_slice() {
            [] => None,
            hash => Some(DatabaseHash(storage::array(hash)?)),
        },
    })
}

pub(crate) fn change_handle(layout: &Layout) -> Option<u16> {
    layout
        .table
        .as_ref()?
        .service_changed()
        .map(|entry| entry.0)
}

pub(crate) async fn saved_change_handle<S: RecordStore>(
    store: &mut S,
    device: u64,
) -> Result<Option<u16>, Error> {
    let Some(bytes) = store.load_owned(key(device)).await? else {
        return Ok(None);
    };
    Ok(change_handle(&decode(&bytes)?))
}

/// The device's saved layout when it is usable for `transport`. A file that
/// does not decode or is unusable is removed.
pub async fn load<S: RecordStore>(
    store: &mut S,
    device: u64,
    transport: Transport,
) -> Option<Layout> {
    let bytes = store.load_owned(key(device)).await.ok()??;
    match decode(&bytes) {
        Ok(layout) if layout.valid(transport) => Some(layout),
        _ => {
            let _ = store.remove(key(device)).await;
            None
        }
    }
}

/// Saves a usable layout, keeping the space reserved for maintenance and for
/// pairing another device free. The store skips writing bytes equal to the
/// saved file. Returns whether the layout was saved.
pub async fn save<S: RecordStore>(
    store: &mut S,
    device: u64,
    transport: Transport,
    layout: &Layout,
) -> bool {
    if !layout.valid(transport) {
        return false;
    }
    let Ok(bytes) = encode(layout) else {
        return false;
    };
    store.available().await.is_ok_and(|available| {
        available >= crate::bonds::MAINTENANCE_BYTES + crate::bonds::PAIR_BYTES + bytes.len()
    }) && store.save(key(device), &bytes).await.is_ok()
}

/// A fingerprint of a layout's report maps. Layouts with equal maps differ at
/// most in their GATT table or hash, which the backend uses by itself.
pub fn maps(layout: &Layout) -> u64 {
    // FNV-1a over each map's length and bytes.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for map in &layout.maps {
        for byte in (map.0.len() as u32).to_le_bytes().iter().chain(&map.0) {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

pub async fn remove<S: RecordStore>(store: &mut S, device: u64) -> bool {
    matches!(
        store.remove(key(device)).await,
        Ok(()) | Err(Error::Missing)
    )
}
