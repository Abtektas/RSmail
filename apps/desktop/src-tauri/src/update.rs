//! Updates: the window asks for a newer version, and after a click Roligmail
//! puts it in the place of this one and starts it. Only the Mac app replaces
//! itself. On Linux the package manager owns the files, so the window offers the
//! download page there.
//!
//! The app is replaced while it quits, not before: macOS checks the files of a
//! running app when that uses the Keychain.

use crate::autostart::running_from_bundle;
use crate::commands::CmdResult;
use crate::platform;
use roligmail_core::update::{MAC_APP, Release, Source, Version};
use serde::Serialize;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::async_runtime::spawn_blocking;
use tauri::{AppHandle, Emitter, Manager, State};
use tempfile::TempDir;

/// The folder beside the app that holds the new version, and after the update
/// the old one until the new one has started.
const FOLDER: &str = ".roligmail-update-";
const APP: &str = "Roligmail.app";

/// The argument that prints the version and ends, before anything is opened.
pub const VERSION: &str = "--version";

/// A new version that is checked and waits for the quit.
struct Ready {
    /// The app that runs now.
    app: PathBuf,
    /// Holds [`APP`]. Dropping it deletes it.
    folder: TempDir,
}

#[derive(Default)]
pub struct Updates {
    busy: AtomicBool,
    ready: Mutex<Option<Ready>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewVersion {
    version: String,
    /// Whether [`install_update`] can install it; otherwise the user does, from `page`.
    installs: bool,
    page: String,
}

/// Whether this build looks for new versions at all.
pub fn possible() -> bool {
    Source::of_this_build().is_some() && running_from_bundle()
}

async fn newest() -> CmdResult<(Source, Option<Release>)> {
    let source = Source::of_this_build().ok_or("This build of Roligmail does not update itself")?;
    let found = source.newer_than(Version::current()).await;
    let found = found.map_err(|e| {
        tracing::warn!(error = %e, "no answer about a new version");
        format!("Roligmail could not look for a new version: {e}.")
    })?;
    Ok((source, found))
}

/// `null`: this is the newest version.
#[tauri::command]
pub async fn new_version() -> CmdResult<Option<NewVersion>> {
    let (source, found) = newest().await?;
    Ok(found.map(|release| NewVersion {
        version: release.version.to_string(),
        installs: cfg!(target_os = "macos"),
        page: source.page(release.version),
    }))
}

/// Downloads the newest version and restarts into it. Sends `update-progress`
/// with the percent. After an error everything is as before.
#[tauri::command]
pub async fn install_update(app: AppHandle, updates: State<'_, Updates>) -> CmdResult<()> {
    if updates.busy.swap(true, Ordering::SeqCst) {
        return Err("Roligmail is being updated already.".into());
    }
    let ready = prepare(&app).await;
    match ready {
        Ok(ready) => *updates.ready.lock().unwrap() = Some(ready),
        Err(e) => {
            updates.busy.store(false, Ordering::SeqCst);
            tracing::warn!("not updated");
            return Err(format!("Roligmail was not updated: {e}."));
        }
    }
    // The normal quit: the window saves its drafts first.
    let handle = app.clone();
    app.run_on_main_thread(move || platform::quit::quit(&handle))
        .map_err(|e| e.to_string())
}

async fn prepare(handle: &AppHandle) -> CmdResult<Ready> {
    if !cfg!(target_os = "macos") {
        return Err("on this system, install the new package".into());
    }
    let text = |e: io::Error| e.to_string();
    let program = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(text)?;
    let app = app_of(&program)?;
    let (source, release) = newest().await?;
    let release = release.ok_or("this is the newest version")?;

    // Beside the app, because only there is a move one single step.
    let folder = tempfile::Builder::new()
        .prefix(FOLDER)
        .tempdir_in(app.parent().unwrap_or(Path::new("/")))
        .map_err(|e| format!("the folder of the app cannot be changed ({e})"))?;
    let zip = folder.path().join(MAC_APP);
    source
        .download(&release, MAC_APP, &zip, |percent| {
            let _ = handle.emit_to("main", "update-progress", percent);
        })
        .await
        .map_err(|e| e.to_string())?;
    let name = program.file_name().unwrap_or_default().to_owned();
    let version = release.version.to_string();
    let folder = spawn_blocking(move || {
        unpack(&zip, folder.path())?;
        check(&folder.path().join(APP), &name, &version).map(|()| folder)
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(Ready { app, folder })
}

/// The app that `program` is in.
fn app_of(program: &Path) -> CmdResult<PathBuf> {
    // macOS runs a download from a hidden folder that nobody can change.
    if program
        .components()
        .any(|c| c.as_os_str() == "AppTranslocation")
    {
        return Err("move Roligmail to the Applications folder and open it there first".into());
    }
    program
        .ancestors()
        .find(|p| p.extension() == Some(OsStr::new("app")))
        .map(Path::to_owned)
        .ok_or_else(|| "it does not run from an app bundle".into())
}

fn unpack(zip: &Path, to: &Path) -> CmdResult<()> {
    let run = |command: &mut Command| command.output().is_ok_and(|o| o.status.success());
    let unpacked = run(Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .args([zip, to]));
    let whole = unpacked
        && run(Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(to.join(APP)));
    let _ = std::fs::remove_file(zip);
    whole
        .then_some(())
        .ok_or_else(|| "the new version is damaged".into())
}

/// Asks the new app for its version, which also shows that it runs on this Mac.
fn check(app: &Path, program: &OsStr, version: &str) -> CmdResult<()> {
    let answer = Command::new(app.join("Contents/MacOS").join(program))
        .arg(VERSION)
        .stdin(Stdio::null())
        .output();
    match answer {
        Ok(o) if o.status.success() && o.stdout.trim_ascii() == version.as_bytes() => Ok(()),
        _ => Err("the new version does not run on this computer".into()),
    }
}

/// Call at `RunEvent::Exit`. Replaces the app if a new version waits, and starts
/// the app that is there then as soon as this one has ended.
pub fn finish(app: &AppHandle) {
    let Some(ready) = app.state::<Updates>().ready.lock().unwrap().take() else {
        return;
    };
    match swap(&ready.folder.path().join(APP), &ready.app) {
        Ok(()) => {
            tracing::info!("updated");
            // The old version stays until the new one has started.
            let _ = ready.folder.keep();
        }
        Err(e) => tracing::warn!(class = roligmail_core::error::io_class(&e), "not updated"),
    }
    if start_after(std::process::id(), &ready.app).is_err() {
        tracing::warn!("Roligmail does not start again by itself");
    }
}

/// Exchanges two folders in one step, so there is an app at every moment.
#[cfg(target_os = "macos")]
fn swap(new: &Path, old: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = |p: &Path| CString::new(p.as_os_str().as_bytes());
    let (new, old) = (path(new)?, path(old)?);
    // SAFETY: both are strings that end with a zero and outlive the call.
    match unsafe { libc::renamex_np(new.as_ptr(), old.as_ptr(), libc::RENAME_SWAP) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(target_os = "macos"))]
fn swap(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Starts `app` once the process `pid` has ended. Before that, the new one would
/// take itself for a second start and quit.
fn start_after(pid: u32, app: &Path) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    Command::new("/bin/sh")
        .args([
            "-c",
            r#"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; exec /usr/bin/open "$2""#,
            "sh",
            &pid.to_string(),
        ])
        .arg(app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // After "Open at login", launchd ends the whole group with the app.
        .process_group(0)
        .spawn()
        .map(drop)
}

/// Deletes what an update left behind. Call when the app has started.
pub fn clean_up() {
    let app = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .ok()
        .and_then(|p| app_of(&p).ok());
    if let Some(parent) = app.as_deref().and_then(Path::parent) {
        clean(parent);
    }
}

fn clean(parent: &Path) {
    for entry in std::fs::read_dir(parent).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(FOLDER)
            && std::fs::remove_dir_all(entry.path()).is_err()
        {
            tracing::warn!("the old version is not deleted");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An app whose program prints `version`.
    fn make_app(at: &Path, version: &str) {
        use std::os::unix::fs::PermissionsExt;
        let dir = at.join("Contents/MacOS");
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("roligmail-desktop");
        std::fs::write(&program, format!("#!/bin/sh\necho {version}\n")).unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
    }

    #[test]
    fn the_app_of_a_program_is_found() {
        let of = |p: &str| app_of(Path::new(p));
        assert_eq!(
            of("/Applications/My Mail.app/Contents/MacOS/roligmail-desktop"),
            Ok("/Applications/My Mail.app".into())
        );
        assert!(of("/src/target/release/roligmail-desktop").is_err());
        let hidden =
            "/private/var/folders/x/T/AppTranslocation/1-2/d/Roligmail.app/Contents/MacOS/r";
        assert!(of(hidden).unwrap_err().contains("Applications folder"));
    }

    #[test]
    fn a_new_app_must_run_and_have_the_version_of_its_release() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join(APP);
        make_app(&app, "0.2.0");
        let check = |program: &str, version| check(&app, OsStr::new(program), version);
        assert_eq!(check("roligmail-desktop", "0.2.0"), Ok(()));
        assert!(check("roligmail-desktop", "0.3.0").is_err());
        assert!(check("other", "0.2.0").is_err());
    }

    #[test]
    fn only_the_folders_of_an_update_are_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let [old, other] = [".roligmail-update-a1", "Other.app"].map(|n| dir.path().join(n));
        make_app(&old.join(APP), "0.1.0");
        make_app(&other, "0.1.0");
        clean(dir.path());
        assert!(!old.exists() && other.exists());
    }

    /// All of an update but the download and the start.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_packed_app_takes_the_place_of_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let run = |command: &mut Command| assert!(command.status().unwrap().success());
        let made = dir.path().join("made").join(APP);
        make_app(&made, "0.2.0");
        // codesign wants a real program in a bundle.
        let program = made.join("Contents/MacOS/roligmail-desktop");
        std::fs::copy("/bin/echo", &program).unwrap();
        std::fs::write(
            made.join("Contents/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
            <key>CFBundleExecutable</key><string>roligmail-desktop</string>
            <key>CFBundleIdentifier</key><string>test.roligmail</string>
            <key>CFBundlePackageType</key><string>APPL</string></dict></plist>"#,
        )
        .unwrap();
        run(Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&made));
        let zip = dir.path().join(MAC_APP);
        let pack = || {
            run(Command::new("ditto")
                .args(["-c", "-k", "--keepParent"])
                .args([&made, &zip]))
        };
        pack();

        let folder = dir.path().join("my apps");
        let old = folder.join("My Mail.app");
        make_app(&old, "0.1.0");
        let fresh = folder.join(".roligmail-update-x");
        std::fs::create_dir(&fresh).unwrap();
        unpack(&zip, &fresh).unwrap();
        swap(&fresh.join(APP), &old).unwrap();
        assert!(old.join("Contents/_CodeSignature").exists());
        assert!(!fresh.join(APP).join("Contents/_CodeSignature").exists());
        clean(&folder);
        assert!(!fresh.exists() && old.exists());

        // Changed after it was signed.
        std::fs::write(made.join("Contents/Info.plist"), "<plist/>").unwrap();
        pack();
        std::fs::create_dir(&fresh).unwrap();
        assert!(unpack(&zip, &fresh).is_err());
    }
}
