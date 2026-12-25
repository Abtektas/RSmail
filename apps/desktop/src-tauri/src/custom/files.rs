//! Reads the user's files from the data directory, and only if nobody else
//! can have written them.

use roligmail_core::lock::private_dir;
use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

/// Far more than a file written by hand needs.
const MAX_BYTES: u64 = 256 * 1024;

/// The text of `name` in `dir`; `None` if there is no such file. The error
/// is a sentence for the user.
pub fn read(dir: &Path, name: &str) -> Result<Option<String>, String> {
    let dir = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
    {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(not_opened("the settings folder", &e)),
    };
    only_ours(&dir, "the settings folder")?;

    let c_name = CString::new(name).expect("a fixed file name");
    // SAFETY: the name is NUL-terminated and outlives the call. Relative to
    // the open folder, so the folder that was checked is the one used.
    // `O_NONBLOCK`: a FIFO must not hold up the app.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        let e = io::Error::last_os_error();
        return match e.kind() {
            io::ErrorKind::NotFound => Ok(None),
            _ => Err(not_opened(name, &e)),
        };
    }
    // SAFETY: a new descriptor that nothing else owns.
    let file = unsafe { File::from_raw_fd(fd) };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(format!("{name} is not a regular file"));
    }
    only_ours(&file, name)?;

    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{name} could not be read: {e}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("{name} is larger than {} KB", MAX_BYTES / 1024));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| format!("{name} is not UTF-8 text"))
}

/// Writes a new file and renames it over the old one, so a crash cannot
/// leave half a file.
pub fn replace(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    private_dir(dir)?;
    let tmp = dir.join(format!("{name}.tmp"));
    // Left by a crash. `create_new` below follows no link.
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(tmp, dir.join(name))
}

fn not_opened(what: &str, e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(libc::ELOOP | libc::ENOTDIR) => {
            format!(
                "{what} is a symbolic link or not what it should be; Roligmail does not follow it"
            )
        }
        _ => format!("{what} could not be opened: {e}"),
    }
}

/// Checks the open file, not its path, so it cannot be swapped in between.
fn only_ours(file: &File, what: &str) -> Result<(), String> {
    let meta = file
        .metadata()
        .map_err(|e| format!("{what} could not be checked: {e}"))?;
    // SAFETY: no arguments, cannot fail.
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err(format!("{what} belongs to another user"));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(format!(
            "{what} can be changed by other users; take that right away with chmod go-w"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::Permissions;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;

    const NAME: &str = "commands.toml";

    fn folder() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(NAME);
        std::fs::write(&file, "text").unwrap();
        std::fs::set_permissions(&file, Permissions::from_mode(0o644)).unwrap();
        (dir, file)
    }

    #[test]
    fn an_own_file_is_read_and_a_missing_one_is_no_error() {
        let (dir, _) = folder();
        assert_eq!(read(dir.path(), NAME), Ok(Some("text".into())));
        assert_eq!(read(dir.path(), "theme.toml"), Ok(None));
        assert_eq!(read(&dir.path().join("missing"), NAME), Ok(None));
    }

    #[test]
    fn a_file_others_can_write_is_refused() {
        let (dir, file) = folder();
        for mode in [0o664, 0o646, 0o666] {
            std::fs::set_permissions(&file, Permissions::from_mode(mode)).unwrap();
            let e = read(dir.path(), NAME).unwrap_err();
            assert!(e.contains("other users"), "{mode:o}: {e}");
        }
    }

    #[test]
    fn a_folder_others_can_write_is_refused() {
        let (dir, _) = folder();
        for mode in [0o770, 0o707, 0o777] {
            std::fs::set_permissions(dir.path(), Permissions::from_mode(mode)).unwrap();
            let e = read(dir.path(), NAME).unwrap_err();
            assert!(e.contains("settings folder"), "{mode:o}: {e}");
        }
    }

    #[test]
    fn links_are_refused() {
        let (dir, file) = folder();
        symlink(&file, dir.path().join("theme.toml")).unwrap();
        let e = read(dir.path(), "theme.toml").unwrap_err();
        assert!(e.contains("symbolic link"), "{e}");

        let other = tempfile::tempdir().unwrap();
        let link = other.path().join("data");
        symlink(dir.path(), &link).unwrap();
        let e = read(&link, NAME).unwrap_err();
        assert!(e.contains("symbolic link"), "{e}");
    }

    #[test]
    fn a_fifo_or_a_folder_is_refused_without_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join(NAME);
        let c = CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        std::fs::create_dir(dir.path().join("theme.toml")).unwrap();
        for name in [NAME, "theme.toml"] {
            let e = read(dir.path(), name).unwrap_err();
            assert!(e.contains("not a regular file"), "{e}");
        }
    }

    #[test]
    fn a_replaced_file_is_private_and_can_be_read_back() {
        let (dir, _) = folder();
        let elsewhere = dir.path().join("elsewhere");
        symlink(&elsewhere, dir.path().join("commands.toml.tmp")).unwrap();
        replace(dir.path(), NAME, b"new").unwrap();
        assert_eq!(read(dir.path(), NAME), Ok(Some("new".into())));
        assert!(!elsewhere.exists());
        let mode = std::fs::metadata(dir.path().join(NAME)).unwrap().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_huge_or_binary_file_is_refused() {
        let (dir, file) = folder();
        std::fs::write(&file, vec![b'#'; MAX_BYTES as usize + 1]).unwrap();
        assert!(read(dir.path(), NAME).unwrap_err().contains("larger"));
        std::fs::write(&file, [0xff, 0xfe]).unwrap();
        assert!(read(dir.path(), NAME).unwrap_err().contains("UTF-8"));
    }
}
