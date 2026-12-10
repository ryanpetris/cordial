use super::{Error, Result, ready, storage_error};
use cordial_core::{
    migration::{self as core, Dataset},
    storage::{self, FileType},
};
use cordial_protocol as p;
use std::{collections::BTreeMap, sync::Arc};

pub(super) const ROOT: &str = "/format.pb";
pub(super) const SCRATCH: &str = "/.file-upload";
// Includes the serial frame buffer, decoded inventory, map nodes, and bounded transfer buffers.
const FIXED_MEMORY: usize = 96 * 1024 * 1024;

#[derive(Clone)]
enum Contents {
    File(Arc<Vec<u8>>),
    Directory,
}

/// A complete immutable RAM dataset, including unknown and empty files and directories.
#[derive(Clone, Default)]
pub(super) struct Snapshot {
    entries: BTreeMap<String, Contents>,
}
impl Snapshot {
    pub(super) fn file(&self, path: &str) -> Option<&[u8]> {
        match self.entries.get(path) {
            Some(Contents::File(bytes)) => Some(bytes),
            _ => None,
        }
    }
    fn files(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.entries.iter().filter_map(|(path, value)| match value {
            Contents::File(bytes) => Some((path.as_str(), bytes.as_slice())),
            Contents::Directory => None,
        })
    }
    /// Adds a file without copying its payload. Paths and memory limits are checked first.
    pub(super) fn insert(&mut self, path: String, bytes: Vec<u8>) -> Result<()> {
        valid_path(&path)?;
        self.check_add(&path, bytes.capacity())?;
        self.entries.insert(path, Contents::File(Arc::new(bytes)));
        Ok(())
    }
    pub(super) fn directory(&mut self, path: String) -> Result<()> {
        valid_path(&path)?;
        self.check_add(&path, 0)?;
        if matches!(self.entries.get(&path), Some(Contents::File(_))) {
            return Err(Error::new("file and directory paths conflict"));
        }
        self.entries.insert(path, Contents::Directory);
        Ok(())
    }
    fn check_add(&self, path: &str, bytes: usize) -> Result<()> {
        if self.entries.len() >= 2 * p::STORAGE_MIGRATION_MAX_FILES
            && !self.entries.contains_key(path)
        {
            return Err(Error::new("too many dataset entries"));
        }
        memory(self.memory()?.checked_add(bytes).ok_or_else(limit)?, 0)
    }
    pub(super) fn memory(&self) -> Result<usize> {
        self.entries
            .iter()
            .try_fold(0usize, |sum, (path, value)| {
                let bytes = match value {
                    Contents::File(bytes) => bytes.capacity(),
                    _ => 0,
                };
                sum.checked_add(bytes)?
                    .checked_add(path.capacity())?
                    .checked_add(160)
            })
            .ok_or_else(limit)
    }
    fn max_record(&self) -> usize {
        self.files()
            .filter(|(path, _)| {
                core::classify_path(path, FileType::File)
                    .is_ok_and(|kind| matches!(kind, core::Path::Root | core::Path::Record(_)))
            })
            .map(|(_, bytes)| bytes.len())
            .max()
            .unwrap_or(0)
    }
    fn input_bytes(&self) -> Result<usize> {
        let mut count = 0usize;
        let mut total = 0usize;
        for (_, bytes) in self.files() {
            count = count.checked_add(1).ok_or_else(limit)?;
            total = total.checked_add(bytes.len()).ok_or_else(limit)?;
            if count > p::STORAGE_MIGRATION_MAX_FILES
                || total > p::STORAGE_MIGRATION_MAX_INPUT_BYTES
            {
                return Err(Error::new(
                    "migration dataset exceeds the file or byte limit",
                ));
            }
        }
        Ok(total)
    }
    fn dataset(&self) -> RamDataset<'_> {
        RamDataset {
            snapshot: self,
            entries: self.entries.iter(),
        }
    }
}

pub(super) fn limit() -> Error {
    Error::new("migration exceeds the RAM safety limit")
}
pub(super) fn memory(resident: usize, largest: usize) -> Result<()> {
    // Core inspection can own the read copy, a conversion, and a candidate historical grammar.
    let total = largest
        .checked_mul(3)
        .and_then(|work| resident.checked_add(work))
        .and_then(|n| n.checked_add(FIXED_MEMORY))
        .ok_or_else(limit)?;
    if total > p::STORAGE_MIGRATION_MAX_MEMORY_BYTES {
        return Err(limit());
    }
    Ok(())
}
pub(super) fn valid_path(path: &str) -> Result<()> {
    if path.len() > p::STORAGE_MIGRATION_PATH_BYTES
        || !path.starts_with('/')
        || path == "/"
        || path.ends_with('/')
        || path.split('/').skip(1).any(|part| {
            part.is_empty()
                || part == "."
                || part == ".."
                || part.bytes().any(|b| b < 32 || b == 127 || b == b'\\')
        })
    {
        return Err(Error::new("invalid dataset path"));
    }
    Ok(())
}

struct RamDataset<'a> {
    snapshot: &'a Snapshot,
    entries: std::collections::btree_map::Iter<'a, String, Contents>,
}
impl core::Dataset for RamDataset<'_> {
    fn rewind(&mut self) {
        self.entries = self.snapshot.entries.iter();
    }
    async fn next_entry(&mut self) -> std::result::Result<Option<core::Entry>, storage::Error> {
        Ok(self.entries.next().map(|(path, value)| core::Entry {
            path: path.clone(),
            kind: match value {
                Contents::File(_) => FileType::File,
                _ => FileType::Directory,
            },
            size: match value {
                Contents::File(bytes) => bytes.len(),
                _ => 0,
            },
        }))
    }
    async fn read(&mut self, path: &str) -> std::result::Result<Option<Vec<u8>>, storage::Error> {
        self.snapshot
            .file(path)
            .map(|bytes| {
                let mut copy = Vec::new();
                copy.try_reserve_exact(bytes.len())
                    .map_err(|_| storage::Error::Unavailable)?;
                copy.extend_from_slice(bytes);
                Ok(copy)
            })
            .transpose()
    }
}

/// File changes in installation order. Each replacement updates an existing v1 record.
pub(super) struct Conversion {
    pub replacements: Vec<(String, Arc<Vec<u8>>)>,
    pub deletions: Vec<String>,
    pub root: Arc<Vec<u8>>,
}

/// Returns no changes for a validated v2 root. A v1 root may cover a mix of v1 and v2 records.
pub(super) fn plan(source: &Snapshot) -> Result<Option<Conversion>> {
    let mut prefix_bytes = source.input_bytes()?;
    let resident = source.memory()?;
    let largest = source.max_record();
    memory(resident, largest)?;
    let root = source
        .file(ROOT)
        .ok_or_else(|| Error::new("unsupported or missing storage root"))?;
    match core::classify_root(Some(root)).map_err(storage_error)? {
        core::Root::Current { .. } => {
            ready(core::validate_target_dataset(&mut source.dataset())).map_err(storage_error)?;
            return Ok(None);
        }
        core::Root::Legacy { .. } => {}
        _ => return Err(Error::new("unsupported or missing storage root")),
    }

    // Each v1 record can grow by two bytes. Budget for both snapshots and the largest
    // converted record's work buffers before validation or conversion allocates them.
    let bound = resident
        .checked_mul(2)
        .and_then(|n| n.checked_add(source.entries.len().checked_mul(2)?))
        .ok_or_else(limit)?;
    memory(bound, largest.checked_add(2).ok_or_else(limit)?)?;
    let mut dataset = source.dataset();
    ready(core::validate_dataset(&mut dataset)).map_err(storage_error)?;
    dataset.rewind();
    let mut target = source.clone();
    let mut replacements = Vec::new();
    let mut deletions = Vec::new();
    while let Some(entry) = ready(dataset.next_entry()).map_err(storage_error)? {
        match ready(core::inspect_entry(&mut dataset, 1, &entry)).map_err(storage_error)? {
            core::Disposition::Record(record) if record.source == core::RecordFormat::Legacy => {
                // All replacements precede deletions. Each prefix must fit a fresh download.
                prefix_bytes = (prefix_bytes - entry.size)
                    .checked_add(record.bytes.len())
                    .ok_or_else(limit)?;
                if prefix_bytes > p::STORAGE_MIGRATION_MAX_INPUT_BYTES {
                    return Err(Error::new(
                        "a migration prefix exceeds the file or byte limit",
                    ));
                }
                let bytes = Arc::new(record.bytes);
                target
                    .entries
                    .insert(entry.path.clone(), Contents::File(bytes.clone()));
                replacements.push((entry.path, bytes));
            }
            core::Disposition::Obsolete(_) => {
                target.entries.remove(&entry.path);
                deletions.push(entry.path);
            }
            _ => {}
        }
    }
    let root = Arc::new(core::convert_root(root).map_err(storage_error)?);
    target
        .entries
        .insert(ROOT.into(), Contents::File(root.clone()));
    target.input_bytes()?;
    memory(
        resident.checked_add(target.memory()?).ok_or_else(limit)?,
        target.max_record(),
    )?;
    ready(core::validate_target_dataset(&mut target.dataset())).map_err(storage_error)?;
    Ok(Some(Conversion {
        replacements,
        deletions,
        root,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opaque_file_at_the_input_limit_needs_no_grammar_work_buffers() {
        let mut snapshot = Snapshot::default();
        snapshot.insert(ROOT.into(), vec![8, 1]).unwrap();
        snapshot
            .insert(
                "/opaque".into(),
                vec![0; p::STORAGE_MIGRATION_MAX_INPUT_BYTES - 2],
            )
            .unwrap();
        let conversion = plan(&snapshot).unwrap().unwrap();
        assert!(conversion.replacements.is_empty());
        assert!(conversion.deletions.is_empty());
        assert_eq!(*conversion.root, [8, 2]);
        snapshot.insert("/one-byte".into(), vec![0]).unwrap();
        assert!(plan(&snapshot).is_err());
    }

    #[test]
    fn a_replacement_must_fit_before_obsolete_files_are_deleted() {
        use prost::Message;

        let mut snapshot = Snapshot::default();
        snapshot.insert(ROOT.into(), vec![8, 1]).unwrap();
        let adapter = p::storage::v1::Adapter {
            name: Some("Fixture".into()),
            ..Default::default()
        };
        snapshot
            .insert("/adapter.pb".into(), adapter.encode_to_vec())
            .unwrap();
        snapshot
            .insert("/devices/1/settings.pb".into(), vec![0; 8])
            .unwrap();
        let remaining = p::STORAGE_MIGRATION_MAX_INPUT_BYTES - snapshot.input_bytes().unwrap();
        snapshot
            .insert("/opaque".into(), vec![0; remaining])
            .unwrap();
        assert!(matches!(plan(&snapshot), Err(e) if e.reason.contains("migration prefix")));
    }

    #[test]
    fn a_legacy_conversion_must_fit_alongside_its_source_and_work_buffers() {
        let mut snapshot = Snapshot::default();
        snapshot.insert(ROOT.into(), vec![8, 1]).unwrap();
        snapshot
            .insert("/opaque".into(), vec![0; 40 * 1024 * 1024])
            .unwrap();
        snapshot
            .insert("/devices/1/settings.pb".into(), vec![0; 20 * 1024 * 1024])
            .unwrap();
        assert!(matches!(plan(&snapshot), Err(e) if e == limit()));
    }
}
