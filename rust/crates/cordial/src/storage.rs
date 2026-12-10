//! Saving downloaded adapter files. A download is written to a private temporary file and
//! published only once complete, never replacing a local file unless asked to.
use crate::error::{Error, Result};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use tempfile::{NamedTempFile, PersistError};

/// The error for an existing destination that was not to be replaced.
pub const EXISTS: &str = "the local file already exists";

/// Checks a local destination before a download starts.
pub fn check_destination(local: &Path, overwrite: bool) -> Result<()> {
    if local.file_name().is_none() {
        return Err(Error::new("invalid local filename"));
    }
    match fs::metadata(local) {
        Ok(m) if m.is_dir() => Err(Error::new("the local destination is a directory")),
        Ok(_) if !overwrite => Err(Error::new(EXISTS)),
        _ => Ok(()),
    }
}

/// Writes a downloaded file to `local` and returns its length.
pub fn save(local: &Path, overwrite: bool, data: &[u8]) -> Result<u64> {
    check_destination(local, overwrite)?;
    let parent = local
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = NamedTempFile::new_in(parent)?;
    temp.write_all(data)?;
    temp.as_file().sync_all()?;
    if overwrite {
        temp.persist(local).map_err(io::Error::from)?;
    } else {
        publish_new(temp, local)?;
    }
    Ok(data.len() as u64)
}

fn publish_new(temp: NamedTempFile, local: &Path) -> Result<()> {
    temp.persist_noclobber(local)
        .map(drop)
        .or_else(|error| retry_with_hard_link(error, local))
        .map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => Error::new(EXISTS),
            _ => Error::new(format!(
                "couldn't save without risking replacing a local file: {e}"
            )),
        })
}

fn retry_with_hard_link(error: PersistError, local: &Path) -> io::Result<()> {
    // tempfile 3.27.0 falls back to a hard link on EINVAL and ENOSYS, but not EOPNOTSUPP.
    if error.error.raw_os_error() == Some(rustix::io::Errno::OPNOTSUPP.raw_os_error()) {
        fs::hard_link(error.file.path(), local)
    } else {
        Err(error.error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::io::Errno;

    #[test]
    fn a_competing_destination_is_kept_and_the_temporary_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("out");
        check_destination(&local, false).unwrap();
        let mut temp = NamedTempFile::new_in(dir.path()).unwrap();
        temp.write_all(b"new").unwrap();
        let temp_path = temp.path().to_owned();

        fs::write(&local, b"appeared").unwrap();
        assert_eq!(publish_new(temp, &local).unwrap_err().message, EXISTS);
        assert_eq!(fs::read(&local).unwrap(), b"appeared");
        assert!(!temp_path.exists());

        assert_eq!(save(&local, true, b"new").unwrap(), 3);
        assert_eq!(fs::read(&local).unwrap(), b"new");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_publication_leaves_no_destination_or_temporary() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("missing/out");
        let temp = NamedTempFile::new_in(dir.path()).unwrap();
        let temp_path = temp.path().to_owned();

        let error = publish_new(temp, &local).unwrap_err();
        assert!(error.message.starts_with("couldn't save without risking"));
        assert!(!local.exists());
        assert!(!temp_path.exists());
    }

    #[test]
    fn hard_link_fallback_is_non_replacing_and_requires_unsupported_rename() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("out");
        let failure = |error: Errno| {
            let mut file = NamedTempFile::new_in(dir.path()).unwrap();
            file.write_all(b"new").unwrap();
            PersistError {
                error: error.into(),
                file,
            }
        };
        let error = retry_with_hard_link(failure(Errno::ACCESS), &local).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(!local.exists());

        fs::write(&local, b"appeared").unwrap();
        let error = retry_with_hard_link(failure(Errno::OPNOTSUPP), &local).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&local).unwrap(), b"appeared");

        fs::remove_file(&local).unwrap();
        retry_with_hard_link(failure(Errno::OPNOTSUPP), &local).unwrap();
        assert_eq!(fs::read(&local).unwrap(), b"new");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
