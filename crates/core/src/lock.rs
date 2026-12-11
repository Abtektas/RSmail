//! One syncing process per data dir. The lock is an OS file lock, so a
//! crashed process never leaves it behind.

use crate::{CoreError, Result};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;

pub struct SyncLock(#[allow(dead_code)] File);

impl SyncLock {
    /// Takes `<data_dir>/sync.lock`; [`CoreError::SyncBusy`] if another
    /// process (or handle) holds it.
    pub fn acquire(data_dir: &Path) -> Result<SyncLock> {
        std::fs::create_dir_all(data_dir)?;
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
