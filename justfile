# RockyPet developer recipes (https://just.systems). `just` lists them.
#
#   just test      unit + golden tests (Linux)
#   just clippy    rustfmt check + clippy for Linux and the Windows MSVC target
#   just win       cross-build target/x86_64-pc-windows-gnu/release/RockyPet.exe
#   just win v0.1.0-rc.2   ...as that release (an untagged build never updates itself)
#   just smoke     `just win`, then `RockyPet.exe --selftest` under wine in a 1080p Xvfb
#   just wine      `just win`, then run Rocky under wine on your desktop
#   just update-e2e   Rocky updates himself under wine from a local stand-in for GitHub
#   just scene     render rocky-core's scene snapshots to PNG
#
# `just win` needs no sudo: with mingw-w64-gcc installed it is a plain cargo build;
# without it, a private sysroot is assembled once under target/gnu-sysroot from the
# rustup std for x86_64-pc-windows-gnu plus the official rust-mingw import libraries,
# and the exe is linked with clang + lld (llvm-dlltool / llvm-windres stand in for the
# mingw binutils). Wine always runs in target/wineprefix, never in ~/.wine.

set shell := ["bash", "-euo", "pipefail", "-c"]

gnu := "x86_64-pc-windows-gnu"
msvc := "x86_64-pc-windows-msvc"
root := justfile_directory()
exe := root / "target" / gnu / "release" / "RockyPet.exe"
sysroot := root / "target" / "gnu-sysroot"
wineprefix := root / "target" / "wineprefix"
no_sound := root / "crates" / "rocky-pet" / "tests" / "no-sound.conf"

# List the recipes.
default:
    @just --list --unsorted

# Unit and golden tests for the whole workspace (runs on Linux).
test:
    cargo test --workspace --locked

# rustfmt check, then clippy (warnings are errors) for Linux and for the Windows target.
clippy:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    rustup target add {{ msvc }} >/dev/null 2>&1 || true
    cargo clippy --workspace --all-targets --locked --target {{ msvc }} -- -D warnings

# The Python tool tests (tools/ and the legacy app), if a Python env with pytest exists.
pytest:
    python3 -m pytest -q

# Cross-build RockyPet.exe (release, x86_64-pc-windows-gnu) for wine; `tag` makes it that release.
win tag="": _gnu-toolchain
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ root }}"
    export ROCKYPET_RELEASE_TAG="{{ tag }}"
    if command -v x86_64-w64-mingw32-gcc >/dev/null; then
        cargo build --release --locked -p rocky-pet --target {{ gnu }}
    else
        PATH="{{ sysroot }}/shim:$PATH" \
        RC_x86_64_pc_windows_gnu=llvm-windres \
        AR_x86_64_pc_windows_gnu=llvm-ar \
        CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=clang \
        CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="--sysroot {{ sysroot }} -C link-self-contained=yes -C link-arg=--target=x86_64-w64-mingw32 -C link-arg=-fuse-ld=lld -C link-arg=-nostartfiles" \
        cargo build --release --locked -p rocky-pet --target {{ gnu }}
    fi
    ls -l "{{ exe }}"

# Headless smoke test: `RockyPet.exe --selftest` under wine inside Xvfb (exit code = result).
# The virtual screen is 1920x1080 (xvfb-run's default 640x480 is too small for Blip-A's
# hull at 2x plus the head room Rocky needs on its roof). The sound goes nowhere: Xvfb only
# hides windows, and wine would play Rocky's voice on your speakers.
smoke: win
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p "{{ wineprefix }}"
    env -u WAYLAND_DISPLAY -u DISPLAY \
        PULSE_SERVER=unix:/nonexistent ALSA_CONFIG_PATH="{{ no_sound }}" \
        WINEPREFIX="{{ wineprefix }}" WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml=" \
        xvfb-run -a -s "-screen 0 1920x1080x24" sh -c 'wineboot -i >/dev/null 2>&1; wine "$1" --selftest; rc=$?; wineserver -k; exit $rc' sh "{{ exe }}" \
        2> >(grep -v "^ALSA lib" >&2)

# End-to-end test of the updater under wine (crates/rocky-pet/tests/update-e2e/run.sh).
update-e2e *scenarios: _gnu-toolchain
    "{{ root }}/crates/rocky-pet/tests/update-e2e/run.sh" {{ scenarios }}

# Run Rocky under wine on this desktop (Ctrl+C or the tray menu's Quit to stop).
wine: win
    WINEPREFIX="{{ wineprefix }}" WINEDEBUG=-all wine "{{ exe }}"

# Render everything rocky-core draws over a mock desktop: target/scene/scene.png + crops/.
scene:
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ root }}"
    if [ ! -f crates/rocky-core/examples/render_scene.rs ]; then
        echo "crates/rocky-core/examples/render_scene.rs is missing (it comes with rocky-core's gfx)." >&2
        exit 1
    fi
    mkdir -p target/scene/crops
    cargo run --release --locked -p rocky-core --example render_scene -- target/scene/scene.png target/scene/crops
    echo "wrote {{ root }}/target/scene/scene.png and target/scene/crops/"

# Compile one .rs file for Windows with the same toolchain as `just win`.
_rustc-win src out: _gnu-toolchain
    #!/usr/bin/env bash
    set -euo pipefail
    args=(--edition 2024 --target {{ gnu }} -O -C strip=symbols -o "{{ out }}" "{{ src }}")
    if ! command -v x86_64-w64-mingw32-gcc >/dev/null; then
        export PATH="{{ sysroot }}/shim:$PATH"
        args+=(--sysroot "{{ sysroot }}" -C linker=clang -C link-self-contained=yes
            -C link-arg=--target=x86_64-w64-mingw32 -C link-arg=-fuse-ld=lld -C link-arg=-nostartfiles)
    fi
    rustc "${args[@]}"

# Assemble the no-sudo mingw sysroot once (skipped when mingw-w64-gcc is installed).
_gnu-toolchain:
    #!/usr/bin/env bash
    set -euo pipefail
    rustup target add {{ gnu }} >/dev/null 2>&1 || true
    if command -v x86_64-w64-mingw32-gcc >/dev/null; then
        exit 0
    fi
    for tool in clang ld.lld llvm-dlltool llvm-windres llvm-ar; do
        command -v "$tool" >/dev/null || { echo "missing $tool (install clang, lld and llvm)" >&2; exit 1; }
    done
    ver="$(rustc --version | cut -d' ' -f2)"
    lib="{{ sysroot }}/lib/rustlib/{{ gnu }}/lib"
    if [ "$(cat "{{ sysroot }}/rustc-version" 2>/dev/null || true)" != "$ver" ] \
        || [ ! -f "$lib/self-contained/libmingw32.a" ]; then
        echo "assembling {{ sysroot }} for rustc $ver ..."
        rm -rf "{{ sysroot }}"
        mkdir -p "$lib"
        tmp="$(mktemp -d)"
        trap 'rm -rf "$tmp"' EXIT
        curl -fsSL "https://static.rust-lang.org/dist/rust-mingw-$ver-{{ gnu }}.tar.xz" | tar -xJ -C "$tmp"
        cp -a "$(rustc --print sysroot)/lib/rustlib/{{ gnu }}/lib/." "$lib/"
        cp -a "$tmp"/rust-mingw-*/rust-mingw/lib/rustlib/{{ gnu }}/lib/self-contained/. "$lib/self-contained/"
        echo "$ver" > "{{ sysroot }}/rustc-version"
    fi
    mkdir -p "{{ sysroot }}/shim"
    ln -sf "$(command -v llvm-dlltool)" "{{ sysroot }}/shim/x86_64-w64-mingw32-dlltool"
