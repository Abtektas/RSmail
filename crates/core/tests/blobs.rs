use roligmail_core::blobs::{BlobHash, BlobStore};

fn store() -> (tempfile::TempDir, BlobStore) {
    let dir = tempfile::tempdir().unwrap();
    let s = BlobStore::new(dir.path().to_path_buf());
    (dir, s)
}

fn files_under(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p)
            } else {
                out.push(p)
            }
        }
    }
    out
}

#[test]
fn roundtrip() {
    let (_d, s) = store();
    let data = b"From: a@example.com\r\n\r\nhello".repeat(100);
    let h = s.put(&data).unwrap();
    assert!(s.exists(&h));
    assert_eq!(s.get(&h).unwrap(), data);
}

#[test]
fn same_bytes_same_hash_single_file() {
    let (d, s) = store();
    let a = s.put(b"same").unwrap();
    let b = s.put(b"same").unwrap();
    assert_eq!(a, b);
    assert_eq!(files_under(d.path()).len(), 1);
}

#[test]
fn path_is_sharded() {
    let (d, s) = store();
    let h = s.put(b"abc").unwrap();
    // sha256("abc")
    assert_eq!(
        h.0,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert!(d.path().join("ba").join("78").join(&h.0).is_file());
}

#[test]
fn crash_leaves_no_partial_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = BlobStore::new(dir.path().to_path_buf());
    let h = s.put(b"abc").unwrap();
    std::fs::remove_file(dir.path().join("ba/78").join(&h.0)).unwrap();
    // A put killed before its rename leaves only a temp file behind.
    std::fs::write(dir.path().join("tmp").join("partial"), b"\x28\xb5").unwrap();
    assert!(!s.exists(&h));
    assert!(s.get(&h).is_err());
    // On the next start the leftover is cleaned up, and a new put works.
    let s = BlobStore::new(dir.path().to_path_buf());
    assert!(!dir.path().join("tmp").join("partial").exists());
    s.put(b"abc").unwrap();
    assert_eq!(s.get(&h).unwrap(), b"abc");
}

#[test]
fn remove_deletes_the_file_and_tolerates_a_missing_one() {
    let (d, s) = store();
    let h = s.put(b"abc").unwrap();
    s.remove(&h).unwrap();
    assert!(!s.exists(&h));
    assert!(files_under(d.path()).is_empty());
    s.remove(&h).unwrap();
}

#[test]
fn rejects_non_hash_paths() {
    let (_d, s) = store();
    let evil = BlobHash("../../etc/passwd".into());
    assert!(!s.exists(&evil));
    assert!(s.get(&evil).is_err());
}
