//! Allocation-free checks before Prost allocates inventory entries.
use cordial_protocol::{STORAGE_MIGRATION_MAX_FILES, STORAGE_MIGRATION_PATH_BYTES};
use prost::encoding::{DecodeContext, WireType, decode_key, skip_field};

fn length_delimited<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
    let length = prost::decode_length_delimiter(&mut *bytes).ok()?;
    let (value, rest) = bytes.split_at_checked(length)?;
    *bytes = rest;
    Some(value)
}

fn fields(mut bytes: &[u8], mut visit: impl FnMut(u32, &[u8]) -> Option<()>) -> Option<()> {
    while !bytes.is_empty() {
        let (tag, wire) = decode_key(&mut bytes).ok()?;
        if wire == WireType::LengthDelimited {
            visit(tag, length_delimited(&mut bytes)?)?;
        } else {
            skip_field(wire, tag, &mut bytes, DecodeContext::default()).ok()?;
        }
    }
    Some(())
}

fn counts_as_file(mut entry: &[u8], scratch_available: &mut bool) -> Option<bool> {
    let mut directory = false;
    let mut name = &[][..];
    while !entry.is_empty() {
        let (tag, wire) = decode_key(&mut entry).ok()?;
        match (tag, wire) {
            (1, WireType::LengthDelimited) => {
                name = length_delimited(&mut entry)?;
                if name.len() > STORAGE_MIGRATION_PATH_BYTES {
                    return None;
                }
            }
            (2, _) => {
                prost::encoding::bool::merge(
                    wire,
                    &mut directory,
                    &mut entry,
                    DecodeContext::default(),
                )
                .ok()?;
            }
            _ => skip_field(wire, tag, &mut entry, DecodeContext::default()).ok()?,
        }
    }
    // Only one entry can be the root upload scratch file.
    if !directory && *scratch_available && name == &super::plan::SCRATCH.as_bytes()[1..] {
        *scratch_available = false;
        return Some(false);
    }
    Some(!directory)
}

pub(crate) fn check_file_lists(
    bytes: &[u8],
    is_root_listing: impl FnOnce() -> bool,
) -> Result<(), ()> {
    let mut entries = 0usize;
    let mut files = 0usize;
    let mut scratch_available = true;
    fields(bytes, |tag, response| {
        if tag == 1 {
            fields(response, |tag, list| {
                if tag == 10 {
                    fields(list, |tag, entry| {
                        if tag == 1 {
                            entries = entries.checked_add(1)?;
                            if entries > 2 * STORAGE_MIGRATION_MAX_FILES {
                                return None;
                            }
                            files += usize::from(counts_as_file(entry, &mut scratch_available)?);
                            if files > STORAGE_MIGRATION_MAX_FILES {
                                return None;
                            }
                        }
                        Some(())
                    })?;
                }
                Some(())
            })?;
        }
        Some(())
    })
    .ok_or(())?;
    // At the file limit, the extra entry is exempt only if the request listed the root.
    if files == STORAGE_MIGRATION_MAX_FILES && !scratch_available && !is_root_listing() {
        return Err(());
    }
    Ok(())
}

fn final_response(mut bytes: &[u8]) -> Result<Option<&[u8]>, ()> {
    let mut response = None;
    while !bytes.is_empty() {
        let start = bytes;
        let (tag, wire) = decode_key(&mut bytes).map_err(|_| ())?;
        match tag {
            1 | 2 => {
                if wire != WireType::LengthDelimited || length_delimited(&mut bytes).is_none() {
                    return Err(());
                }
                if tag == 1 {
                    response.get_or_insert(start);
                } else {
                    response = None;
                }
            }
            _ => skip_field(wire, tag, &mut bytes, DecodeContext::default()).map_err(|_| ())?,
        }
    }
    Ok(response)
}

/// Returns the final run of matching response fields for Prost to merge without decoding
/// events or superseded responses. An acknowledgement requires an empty Response.
pub(crate) fn migration_response(bytes: &[u8]) -> Result<Option<&[u8]>, ()> {
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(());
    }
    let Some(bytes) = final_response(bytes)? else {
        return Ok(None);
    };
    let mut response_has_fields = false;
    let mut result_seen = false;
    let mut nonlist_bytes = 0usize;
    fields(bytes, |tag, response| {
        if tag == 1 {
            response_has_fields |= !response.is_empty();
            fields(response, |tag, value| {
                match tag {
                    1 | 2 | 11 => {
                        nonlist_bytes = nonlist_bytes.checked_add(value.len())?;
                        if nonlist_bytes > 4096 {
                            return None;
                        }
                    }
                    10 => {}
                    // Device, profile, and feature results can contain unbounded lists.
                    3..=9 | 12 => return None,
                    _ => return Some(()),
                }
                result_seen = true;
                Some(())
            })?;
        }
        Some(())
    })
    .ok_or(())?;
    if response_has_fields && !result_seen {
        return Err(());
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cordial_protocol as p;
    use prost::Message;

    fn list(entries: &[u8]) -> Vec<u8> {
        let mut response = vec![];
        prost::encoding::bytes::encode(10, &entries.to_vec(), &mut response);
        let mut message = vec![];
        prost::encoding::bytes::encode(1, &response, &mut message);
        message
    }

    #[test]
    fn inventory_cap_counts_entries_across_merged_envelopes_before_decoding() {
        let limit = p::STORAGE_MIGRATION_MAX_FILES;
        let mut bytes = list(&[0x0a, 0].repeat(limit));
        // The last directory value wins, including nonzero protobuf booleans.
        let directory = [0x0a, 4, 0x10, 0, 0x10, 2];
        bytes.extend(list(&directory.repeat(limit)));
        assert_eq!(check_file_lists(&bytes, || false), Ok(()));
        bytes.extend(list(&directory));
        assert_eq!(check_file_lists(&bytes, || false), Err(()));
    }

    #[test]
    fn a_full_file_inventory_can_include_one_scratch_file() {
        let mut bytes = list(&[0x0a, 0].repeat(p::STORAGE_MIGRATION_MAX_FILES));
        let scratch = list(
            &p::FileList {
                entries: vec![p::FileEntry {
                    name: ".file-upload".into(),
                    ..Default::default()
                }],
            }
            .encode_to_vec(),
        );
        bytes.extend(&scratch);
        assert_eq!(check_file_lists(&bytes, || true), Ok(()));
        bytes.extend(&scratch);
        assert_eq!(check_file_lists(&bytes, || true), Err(()));
    }

    #[test]
    fn path_lengths_are_checked_before_file_entry_allocation() {
        let message = p::Message {
            kind: Some(p::message::Kind::Response(p::Response {
                result: Some(p::response::Result::Files(p::FileList {
                    entries: vec![p::FileEntry {
                        name: "x".repeat(p::STORAGE_MIGRATION_PATH_BYTES + 1),
                        ..Default::default()
                    }],
                })),
            })),
        }
        .encode_to_vec();
        assert_eq!(check_file_lists(&message, || false), Err(()));
    }

    #[test]
    fn unsolicited_events_are_skipped_without_decoding_their_payloads() {
        let mut bytes = vec![];
        prost::encoding::bytes::encode(2, &vec![0xff; 100_000], &mut bytes);
        assert_eq!(migration_response(&bytes), Ok(None));
        assert_eq!(migration_response(&[0x0a, 0]), Ok(Some(&[0x0a, 0][..])));
    }
}
