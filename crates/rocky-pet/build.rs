//! Embeds the icon, the application manifest (PerMonitorV2 DPI awareness, comctl32 v6) and
//! VERSIONINFO into RockyPet.exe, and tells it which release it is (see `src/release.rs`).
//! **Owned by W4.**
//!
//! `rocky.rc` must not `#include <winres.h>`, so it compiles with `llvm-rc` (msvc target),
//! `llvm-windres` / `x86_64-w64-mingw32-windres` (gnu target) and `rc.exe` alike.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=rocky.rc");
    println!("cargo:rerun-if-changed=rocky.manifest");
    println!("cargo:rerun-if-changed=../../assets/rocky.ico");
    release_identity();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if !cfg!(windows) {
        // Cross-compiling from Linux: fill in LLVM tools where the defaults fall short.
        match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            // embed-resource preprocesses the .rc for llvm-rc with whatever C compiler `cc`
            // finds; the host gcc works but makes `cc` warn "GNU compiler is not supported".
            Ok("msvc") => default_tool("CC", "clang-cl", None),
            // embed-resource looks for `<arch>-w64-mingw32-windres` (mingw-w64-gcc);
            // LLVM's drop-in does the same job when that package is not installed.
            Ok("gnu") => {
                let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
                default_tool(
                    "RC",
                    "llvm-windres",
                    Some(&format!("{arch}-w64-mingw32-windres")),
                );
            }
            _ => {}
        }
    }
    match embed_resource::compile("rocky.rc", embed_resource::NONE).manifest_required() {
        Ok(()) => {}
        // A non-Windows host without a resource compiler can still `cargo check`/`clippy`
        // the Windows target; only a real build there needs the resources.
        Err(err) if !cfg!(windows) => println!("cargo:warning={err}"),
        Err(err) => panic!("{err}"),
    }
}

/// `ROCKYPET_RELEASE_TAG` -> the compile-time `ROCKYPET_VERSION`; without a tag it is
/// `<crate version>+dev`. A tag that does not belong to this source tree stops the build:
/// an exe with the wrong identity would update itself to the wrong thing, or never.
fn release_identity() {
    let set = |name: &str| {
        println!("cargo:rerun-if-env-changed={name}");
        std::env::var(name).ok().filter(|v| !v.is_empty())
    };
    let krate = std::env::var("CARGO_PKG_VERSION").expect("cargo sets CARGO_PKG_VERSION");
    let version = match set("ROCKYPET_RELEASE_TAG") {
        None => format!("{krate}+dev"),
        Some(tag) => {
            let version = tag.strip_prefix('v').unwrap_or_default();
            let pre = version.strip_prefix(&krate);
            assert!(
                pre.is_some_and(|p| p.is_empty() || p.strip_prefix('-').is_some_and(is_prerelease)),
                "ROCKYPET_RELEASE_TAG is {tag:?}, but this is crate version {krate}: expected \
                 v{krate} or v{krate}-<prerelease>"
            );
            version.to_owned()
        }
    };
    println!("cargo:rustc-env=ROCKYPET_VERSION={version}");

    // Only for crates/rocky-pet/tests/update-e2e: take updates from this port of 127.0.0.1.
    if let Some(port) = set("ROCKYPET_UPDATE_TEST_PORT") {
        let port: u16 = port
            .parse()
            .expect("ROCKYPET_UPDATE_TEST_PORT is a port number");
        println!("cargo:rustc-env=ROCKYPET_TEST_PORT={port}");
        println!("cargo:warning=test build: updates come from 127.0.0.1:{port}, not GitHub");
    }
}

/// `rc.1`: dot-separated, not empty, letters, digits and hyphens, numbers without leading
/// zeros (what `rocky_core::update::Version` accepts).
fn is_prerelease(pre: &str) -> bool {
    pre.split('.').all(|part| {
        let numeric = part.bytes().all(|b| b.is_ascii_digit());
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !(numeric && part.len() > 1 && part.starts_with('0'))
    })
}

/// Point `<KIND>_<target>` at `tool` for this build script, unless the user already chose
/// one (`<KIND>_<target>`, `TARGET_<KIND>` or `<KIND>`), the `default` tool is installed,
/// or `tool` is not on PATH.
fn default_tool(kind: &str, tool: &str, default: Option<&str>) {
    let target = std::env::var("TARGET").unwrap_or_default();
    let var = format!("{kind}_{}", target.replace('-', "_"));
    let chosen = [
        var.clone(),
        format!("{kind}_{target}"),
        format!("TARGET_{kind}"),
        kind.into(),
    ]
    .iter()
    .any(|v| std::env::var_os(v).is_some());
    if chosen || default.is_some_and(on_path) || !on_path(tool) {
        return;
    }
    // SAFETY: the build script is single-threaded; nothing reads the environment
    // concurrently.
    unsafe { std::env::set_var(var, tool) };
}

fn on_path(exe: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|dir| dir.join(exe).is_file()))
}
