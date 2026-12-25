//! Compiles `swift/bridge.swift` into a static library and tells the linker
//! where the Swift libraries are. Needs the macOS 26 SDK (Xcode 26) or later;
//! the result still starts on older systems. For another system there is nothing
//! to compile: `src/stand_in.rs` answers there.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const SOURCE: &str = "swift/bridge.swift";
const CONCURRENCY: &str = "libswift_Concurrency.tbd";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={SOURCE}");
    for var in ["MACOSX_DEPLOYMENT_TARGET", "DEVELOPER_DIR", "SDKROOT"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    if os != "macos" {
        return;
    }

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64".to_owned(),
        other => other.to_owned(),
    };
    let sdk = PathBuf::from(run(Command::new("xcrun").args([
        "--sdk",
        "macosx",
        "--show-sdk-path",
    ])));
    let swiftc = PathBuf::from(run(
        Command::new("xcrun").args(["--sdk", "macosx", "--find", "swiftc"])
    ));
    run(Command::new(&swiftc)
        .args([
            "-emit-library",
            "-static",
            "-parse-as-library",
            "-wmo",
            "-O",
        ])
        .args([
            "-swift-version",
            "5",
            "-module-name",
            "RoligmailAppleBridge",
        ])
        .arg("-target")
        .arg(format!("{arch}-apple-macosx{}", deployment_target()))
        .arg("-sdk")
        .arg(&sdk)
        .arg("-o")
        .arg(out.join("libroligmail_apple_bridge_swift.a"))
        .arg(SOURCE));

    let sdk_swift = sdk.join("usr/lib/swift");
    link_system_concurrency(&sdk_swift, &out);
    println!("cargo:rustc-link-lib=static=roligmail_apple_bridge_swift");
    // `out` first: its Concurrency library must win over the one of the SDK.
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-search=native={}", sdk_swift.display());
    // Swift's small static compatibility libraries, next to the compiler.
    let toolchain = swiftc.ancestors().nth(2).unwrap().join("lib/swift/macosx");
    println!("cargo:rustc-link-search=native={}", toolchain.display());
}

/// The oldest macOS this build is for, as rustc and Tauri set it. The Swift
/// library asks for at least 11.0, the first system on Apple silicon.
fn deployment_target() -> String {
    let rustc = env::var_os("RUSTC").unwrap();
    let answer = run(Command::new(rustc)
        .args(["--print", "deployment-target", "--target"])
        .arg(env::var("TARGET").unwrap()));
    // `MACOSX_DEPLOYMENT_TARGET=11.0`, or only the number in older versions.
    let version = answer.rsplit('=').next().unwrap().trim().to_owned();
    let major: u32 = version.split('.').next().unwrap().parse().unwrap();
    if major < 11 { "11.0".into() } else { version }
}

/// For apps that also run on macOS 11, the SDK makes the linker look for the
/// Concurrency library in `@rpath`, where nothing is unless the app brings
/// it. The library is part of macOS from 12.0 on, and the bridge only needs
/// it on 26.0, so this links to the system's path: a copy of the SDK's
/// description of the library without the `@rpath` rule. The link is weak
/// (see `bridge.swift`), so macOS 11 starts the app without it.
fn link_system_concurrency(sdk_swift: &Path, out: &Path) {
    let from = sdk_swift.join(CONCURRENCY);
    let text = std::fs::read_to_string(&from)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", from.display()));
    let text = text.replace("$ld$previous$@rpath/", "$roligmail$unused$@rpath/");
    assert!(
        text.contains("'/usr/lib/swift/libswift_Concurrency.dylib'"),
        "unexpected contents of {}",
        from.display()
    );
    std::fs::write(out.join(CONCURRENCY), text).unwrap();
}

/// Runs a tool and returns what it printed. A failure stops the build.
fn run(command: &mut Command) -> String {
    let out = command
        .output()
        .unwrap_or_else(|e| panic!("cannot run {command:?}: {e}; is Xcode 26 installed?"));
    assert!(
        out.status.success(),
        "{command:?} failed; this needs Xcode 26 or later:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}
