//! One syncing process per data dir. The lock is an OS file lock, so a
//! crashed process never leaves it behind.

use crate::{CoreError, Result};
use std::fs::{File, OpenOptions, TryLockError};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

/// Creates `dir`, and what is missing above it, for this user only. One that
/// exists stays as it is.
pub(crate) fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

pub struct SyncLock(#[allow(dead_code)] File);

impl SyncLock {
    /// Takes `<data_dir>/sync.lock`; [`CoreError::SyncBusy`] if another
    /// process (or handle) holds it.
    pub fn acquire(data_dir: &Path) -> Result<SyncLock> {
        private_dir(data_dir)?;
        let f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(data_dir.join("sync.lock"))?;
        match f.try_lock() {
            Ok(()) => Ok(SyncLock(f)),
            Err(TryLockError::WouldBlock) => Err(CoreError::SyncBusy),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_new_data_folder_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let new = dir.path().join("a/b");
        private_dir(&new).unwrap();
        private_dir(&new).unwrap();
        let mode = std::fs::metadata(&new).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
