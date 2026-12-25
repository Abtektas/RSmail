//! Content-addressed store for raw messages and attachments.
//!
//! A blob is keyed by the sha256 of its uncompressed bytes and stored
//! zstd-compressed at `<root>/ab/cd/<hash>`. Writes go to `<root>/tmp` first
//! and are renamed into place, so a crash never leaves a partial blob at
//! its final path.

use crate::{CoreError, Result};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const ZSTD_LEVEL: i32 = 3;

/// Lowercase hex sha256 of the uncompressed bytes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct BlobHash(pub String);

/// Cloning shares the same directory; only [`BlobStore::new`] cleans up.
#[derive(Clone)]
pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    /// Creates a store at `root`. Temp files left by an interrupted write
    /// are removed.
    pub fn new(root: PathBuf) -> BlobStore {
        // Best effort: a leftover temp file is harmless, only wasted space.
        let _ = std::fs::remove_dir_all(root.join("tmp"));
        BlobStore { root }
    }

    /// Opens `root` without the clean-up of [`BlobStore::new`], for a
    /// reader in another process: a temp file there may be a write the app
    /// is doing right now.
    pub fn open_readonly(root: PathBuf) -> BlobStore {
        BlobStore { root }
    }

    pub fn put(&self, bytes: &[u8]) -> Result<BlobHash> {
        let hash = BlobHash(hex(&Sha256::digest(bytes)));
        let path = self.path(&hash)?;
        // Used again: `unused_for` counts from now.
        if std::fs::File::open(&path).is_ok_and(|f| f.set_modified(SystemTime::now()).is_ok()) {
            return Ok(hash);
        }
        let compressed = zstd::bulk::compress(bytes, ZSTD_LEVEL)?;
        let tmp_dir = self.root.join("tmp");
        std::fs::create_dir_all(&tmp_dir)?;
        std::fs::create_dir_all(path.parent().expect("blob path has a parent"))?;
        let mut tmp = tempfile::NamedTempFile::new_in(&tmp_dir)?;
        tmp.write_all(&compressed)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&path).map_err(|e| CoreError::Io(e.error))?;
        Ok(hash)
    }

    pub fn get(&self, h: &BlobHash) -> Result<Vec<u8>> {
        let path = self.path(h)?;
        let file = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(CoreError::NotFound),
            Err(e) => return Err(e.into()),
        };
        Ok(zstd::stream::decode_all(file)?)
    }

    pub fn exists(&self, h: &BlobHash) -> bool {
        self.path(h).is_ok_and(|p| p.is_file())
    }

    /// How long ago a blob was last [`put`](Self::put). Zero if that is not
    /// known, and for a clock that went back.
    pub fn unused_for(&self, h: &BlobHash) -> Duration {
        let put = self.path(h).and_then(|p| Ok(p.metadata()?.modified()?));
        put.ok().and_then(|t| t.elapsed().ok()).unwrap_or_default()
    }

    /// Deletes a blob. One that is already gone is not an error.
    pub fn remove(&self, h: &BlobHash) -> Result<()> {
        match std::fs::remove_file(self.path(h)?) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// `<root>/ab/cd/<hash>`. Rejects anything that is not a sha256 hex
    /// string, so a hash can never escape the root.
    fn path(&self, h: &BlobHash) -> Result<PathBuf> {
        let s = h.0.as_str();
        if s.len() != 64 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(CoreError::Parse("invalid blob hash".into()));
        }
        Ok(Path::new(&self.root).join(&s[0..2]).join(&s[2..4]).join(s))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
