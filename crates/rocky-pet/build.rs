//! Embeds the icon, the application manifest (PerMonitorV2 DPI awareness, comctl32 v6) and
//! VERSIONINFO into RockyPet.exe. **Owned by W4.**
//!
//! `rocky.rc` must not `#include <winres.h>`, so it compiles with `llvm-rc` (msvc target),
//! `llvm-windres` / `x86_64-w64-mingw32-windres` (gnu target) and `rc.exe` alike.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=rocky.rc");
    println!("cargo:rerun-if-changed=rocky.manifest");
    println!("cargo:rerun-if-changed=../../assets/rocky.ico");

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
