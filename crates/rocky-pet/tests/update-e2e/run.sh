#!/usr/bin/env bash
# End-to-end test of the updater: real exes under Wine, updating themselves from a stand-in
# for GitHub on 127.0.0.1. Run it with `just update-e2e [scenario...]`. Takes about five
# minutes, shows nothing on your desktop (Xvfb), plays nothing on your speakers
# (no-sound.conf), and everything it writes goes to target/update-e2e: logs, screenshots,
# one folder per scenario. However it ends, it takes all its processes with it.
#
# The exes are special builds: only they know the test server (see build.rs), and they look
# for updates after 15 seconds instead of 3 minutes. Never release one.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../../.." && pwd)"
work="$root/target/update-e2e"
port=48613
crate="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)"
old="$crate-rc.2" new="$crate-rc.3"
all="next_start on_demand tampered cut_off short broken power_cut read_only offline"

# ------------------------------------------------------------------------- processes -----

# Wine's processes leave the process group and outlive whoever started them, so they are
# found by a variable that every process of this run inherits, and no other process has.
ours() { env -u E2E_RUN grep -lszx "E2E_RUN=$1" /proc/[0-9]*/environ | tr -dc '0-9\n' || true; }
reap() {
    local pids
    for _ in 1 2 3 4 5; do
        pids="$(ours "$1")"
        [ -n "$pids" ] || return 0
        # shellcheck disable=SC2086
        kill -9 $pids 2>/dev/null || true
        sleep 0.2
    done
}
# The watchdog (see below): run.sh --reap <pid of run.sh> <run>.
if [ "${1:-}" = --reap ]; then
    tail --pid="$2" -f /dev/null
    reap "$3"
    exit
fi

# ---------------------------------------------------------------------------- build ------

mkdir -p "$work/exe"
built="$root/target/x86_64-pc-windows-gnu/release/RockyPet.exe"
# A test build must not stay where `just win` leaves the real ones.
trap 'rm -f "$built"' EXIT
for version in "$old" "$new"; do
    ROCKYPET_UPDATE_TEST_PORT=$port just --justfile "$root/justfile" win "v$version"
    mv "$built" "$work/exe/$version.exe"
done
just --justfile "$root/justfile" _rustc-win "$here/drive.rs" "$work/exe/drive.exe"
ROCKYPET_VERSION="$new" \
    just --justfile "$root/justfile" _rustc-win "$here/broken.rs" "$work/exe/broken.exe"
rm -f "$built"

# ----------------------------------------------------------------------- environment -----

# First of all: `wineserver -k` below must never mean anybody else's Wine.
unset WAYLAND_DISPLAY DISPLAY
export WINEPREFIX="$work/wineprefix" WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml="
# Wine has a sound device, and it leads nowhere.
export PULSE_SERVER=unix:/nonexistent ALSA_CONFIG_PATH="$here/../no-sound.conf"

run="$$-$(date +%s)"
server=""
stop() {
    [ -z "$server" ] || kill "$server" 2>/dev/null || true
    server=""
    wineserver -k 2>/dev/null || true
    wineserver -w 2>/dev/null || true
}
trap 'stop; reap "$run"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP
# Traps do not run on `kill -9`; somebody has to clean up then, too.
setsid "$0" --reap $$ "$run" </dev/null >/dev/null 2>&1 &
export E2E_RUN="$run"

rm -f "$work/display"
Xvfb -displayfd 1 -screen 0 1920x1080x24 -nolisten tcp >"$work/display" 2>/dev/null &
disown
for _ in {1..50}; do [ -s "$work/display" ] && break || sleep 0.1; done
DISPLAY=":$(cat "$work/display")"
export DISPLAY

# --------------------------------------------------------------------------- helpers -----

say() { printf '   %s\n' "$*"; }
sha() { sha256sum "$1" | cut -d' ' -f1; }
log() { cat "$data/update.log" 2>/dev/null || true; }
fail() {
    printf 'FAILED: %s\n--- update.log\n%s\n--- folder\n' "$*" "$(log)"
    ls -la "$app" "$app/RockyPet.exe.update" 2>/dev/null || true
    shot failed
    exit 1
}
shot() { import -window root "$dir/$1.png" 2>/dev/null || true; }

# wait_for <seconds> <what> <command...>: until the command succeeds.
wait_for() {
    local until=$((SECONDS + $1)) what=$2
    shift 2
    until "$@"; do
        [ $SECONDS -lt $until ] || fail "waited in vain: $what"
        sleep 0.3
    done
    say "$what"
}
logged() { log | grep -qF -- "$1"; }
is_exe() { [ "$(sha "$app/RockyPet.exe")" = "$(sha "$work/exe/$1.exe")" ]; }
clean() { [ ! -e "$app/RockyPet.exe.update" ]; }
check_is_done() { grep -q '"last_check_s": [1-9]' "$data/update.json" 2>/dev/null; }
requests() { cat "$dir/requests.jsonl" 2>/dev/null || true; }
downloads() { requests | grep -c '"/storage/RockyPet.exe?' || true; }

wine_processes() {
    local pid
    for pid in $(ours "$run"); do
        case "$(readlink "/proc/$pid/exe")" in */wine*) echo "$pid" ;; esac
    done
}
# The menu ends with: Settings, Check for updates, (the update, if there is one,) Quit.
drive() { wine "$work/exe/drive.exe" "$@" 2>/dev/null | tr -d '\r'; }
# Rocky runs, from the one place he is supposed to run from.
runs() {
    local from
    from="$(drive path)" || return 1
    [ "$from" = "$(winepath -w "$app/RockyPet.exe" 2>/dev/null | tr -d '\r')" ] \
        || fail "he runs from $from"
}
gone() { ! drive path >/dev/null; }
# Nothing of Wine's may reach the sound server of whoever runs this.
silent() { ! env -u PULSE_SERVER pactl list sink-inputs 2>/dev/null | grep -qiE '"[^"]*(rocky|wine)[^"]*"'; }

# scenario <name>: an old Rocky in a fresh folder.
scenario() {
    stop
    dir="$work/$1" app="$work/$1/my apps" data="$work/$1/data"
    [ ! -d "$dir" ] || chmod -R u+w "$dir"
    rm -rf "$dir"
    mkdir -p "$app" "$data"
    cp "$work/exe/$old.exe" "$app/RockyPet.exe"
    export ROCKYPET_DATA_DIR="$(winepath -w "$data" 2>/dev/null | tr -d '\r')"
    printf '\n== %s\n' "$2"
}
# serve <exe> <mode>: publish it as the new version.
serve() {
    python3 "$here/server.py" $port "v$new" "$work/exe/$1" "$2" "$dir/requests.jsonl" &
    server=$!
    wait_for 5 "the server publishes v$new ($2)" \
        curl -fs -o /dev/null "http://127.0.0.1:$port/repos/AnujCtrl/rocky-pet/releases?per_page=30"
    rm "$dir/requests.jsonl"
}
start() {
    wine "$app/RockyPet.exe" "$@" >/dev/null 2>&1 &
    wait_for 20 "Rocky runs" runs
    silent || fail "he can be heard"
}
quit() {
    drive quit
    wait_for 10 "Rocky has quit" gone
}
version_at_path() { wine "$app/RockyPet.exe" --version 2>/dev/null | tr -d '\r'; }

# The old Rocky is what he was, and nothing of the download is left.
still_old() {
    is_exe "$old" || fail "the exe changed"
    clean || fail "something is left of the download"
    runs || fail "Rocky is gone"
    say "the exe is untouched, the folder is clean, Rocky still runs"
    quit
    start
    is_exe "$old" || fail "the exe changed at the next start"
    say "the next start is an ordinary one: $(version_at_path)"
}

# ------------------------------------------------------------------------- scenarios -----

next_start() {
    scenario next_start "finds, downloads and verifies $new; the next start installs it"
    # As if Setup had installed this copy: "Installed apps" has to follow.
    local key='HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{E9F02025-675F-4E78-A628-B35EC756285A}_is1'
    wine reg add "$key" /v "Inno Setup: App Path" /d "$(winepath -w "$app" 2>/dev/null)" /f >/dev/null 2>&1
    wine reg add "$key" /v DisplayVersion /d "$old" /f >/dev/null 2>&1

    serve "$new.exe" good
    start
    wait_for 40 "$new is downloaded and verified, in the background" logged "$new is ready for the next start"
    is_exe "$old" || fail "the exe changed while Rocky ran"
    runs || fail "Rocky is gone"
    say "nothing else happened: same exe, same Rocky"
    # What did GitHub get to see?
    python3 - "$dir/requests.jsonl" "$old" <<'PY'
import json, sys
seen = [json.loads(line) for line in open(sys.argv[1])]
for r in seen:
    print(f"   {r['method']} {r['path']} -> {r['status']}")
    extra = {k.lower() for k in r["headers"]} - {"host", "user-agent", "accept", "connection", "x-github-api-version"}
    assert r["method"] == "GET" and not extra, (r, extra)
    assert r["headers"]["User-Agent"] == f"RockyPet/{sys.argv[2]}", r
print("   only anonymous GETs; headers:", seen[0]["headers"])
PY
    quit
    is_exe "$old" || fail "quitting installed something"
    start --autostart
    wait_for 20 "the exe at the same path is $new now" is_exe "$new"
    wait_for 20 "Rocky runs" runs
    wait_for 30 "he has proven himself: no old exe, no journal, no folder" clean
    sleep 1.5
    shot updated
    logged "$new works" || fail "nothing about it in update.log"
    [ "$(version_at_path)" = "RockyPet $new" ] || fail "--version says $(version_at_path)"
    say "--version: $(version_at_path)"
    local shown
    shown="$(wine reg query "$key" /v DisplayVersion 2>/dev/null | tr -d '\r' | awk '/DisplayVersion/ {print $3}')"
    [ "$shown" = "$new" ] || fail "Installed apps shows $shown"
    say "Installed apps shows $shown"
    wine reg delete "$key" /f >/dev/null 2>&1
}

on_demand() {
    scenario on_demand "automatic updates off; the menu checks, and installs without a manual restart"
    echo '{"auto_update": false}' >"$data/settings.json"
    serve "$new.exe" good
    start
    for _ in {1..25}; do
        sleep 1
        [ -z "$(requests)" ] || fail "he asked GitHub although he must not: $(requests)"
        silent || fail "he can be heard"
    done
    say "25 s without a single request"
    drive menu 2
    wait_for 40 "menu > Check for updates: $new is ready" logged "$new is ready for the next start"
    sleep 1
    shot ready
    (sleep 1.2 && shot menu) &
    drive menu 2
    wait_for 30 "menu > Update: the exe at the same path is $new now" is_exe "$new"
    wait_for 20 "Rocky is back" runs
    wait_for 30 "he has proven himself" clean
    [ "$(version_at_path)" = "RockyPet $new" ] || fail "--version says $(version_at_path)"
    drive menu 3
    sleep 2
    shot settings
}

tampered() {
    scenario tampered "wrong checksum"
    serve "$new.exe" tampered
    start
    wait_for 40 "the check is over" check_is_done
    logged "$new rejected: SHA-256 is" || fail "not rejected"
    say "$(log | tail -1)"
    still_old
}

cut_off() {
    scenario cut_off "the download is cut off part-way"
    serve "$new.exe" cut-off
    start
    wait_for 60 "the check is over" check_is_done
    logged "check failed: http://127.0.0.1:$port/storage/RockyPet.exe:" || fail "not noticed"
    say "$(log | tail -1)"
    still_old
}

short() {
    scenario short "the same, and the server does not even say how much is missing"
    serve "$new.exe" short
    start
    wait_for 60 "the check is over" check_is_done
    logged "bytes of RockyPet.exe" || fail "not noticed"
    say "$(log | tail -1)"
    still_old
}

broken() {
    scenario broken "$new passes every check, gets installed, and dies at once"
    serve broken.exe good
    start
    wait_for 40 "it is downloaded and verified" logged "$new is ready for the next start"
    quit
    wine "$app/RockyPet.exe" >/dev/null 2>&1 &
    wait_for 30 "installed; it died" logged "$new ended with code 0x3"
    wait_for 30 "rolled back" logged "back to $old"
    is_exe "$old" || fail "the old version is not back"
    wait_for 20 "Rocky runs" runs
    [ "$(version_at_path)" = "RockyPet $old" ] || fail "--version says $(version_at_path)"
    wait_for 30 "the folder is clean" clean
    say "--version: $(version_at_path); $(tr -d ' \n' <"$data/update.json")"
    # A day later: the same release is still the newest one.
    quit
    local before
    before="$(downloads)"
    sed -i 's/"last_check_s": [0-9]*/"last_check_s": 1/' "$data/update.json"
    start
    asked_again() { ! grep -q '"last_check_s": 1,' "$data/update.json"; }
    wait_for 40 "a day later he asks again" asked_again
    [ "$(downloads)" = "$before" ] || fail "he downloaded it again"
    clean || fail "he staged it again"
    say "and leaves the broken $new alone ($before download in all)"
}

power_cut() {
    scenario power_cut "the power fails right after the exe was replaced"
    serve "$new.exe" good
    start
    wait_for 40 "$new is ready" logged "$new is ready for the next start"
    quit
    wine "$app/RockyPet.exe" >/dev/null 2>&1 &
    wait_for 30 "the exe is replaced" logged "replaced $old with $new"
    # shellcheck disable=SC2046
    kill -9 $(wine_processes)
    sleep 0.5
    [ -z "$(wine_processes)" ] || fail "something survived the power cut"
    clean && fail "too late for this test: the update was over already"
    say "power cut: every process is gone, $(ls "$app/RockyPet.exe.update" | tr '\n' ' ')is left"
    start
    wait_for 60 "the next start goes on and finishes" clean
    is_exe "$new" || fail "the wrong version is there"
    runs || fail "Rocky is gone"
    say "--version: $(version_at_path)"
}

read_only() {
    scenario read_only "a folder this user must not write to"
    serve "$new.exe" good
    chmod a-w "$app/RockyPet.exe" "$app"
    start
    wait_for 40 "he finds $new" logged "cannot be replaced by this user"
    [ "$(downloads)" = 0 ] || fail "he downloaded it anyway"
    drive menu 3
    sleep 4
    shot by_hand
    (sleep 1.2 && shot menu) &
    drive menu 0
    is_exe "$old" && clean && runs || fail "something changed"
    say "no download, no elevation; the menu has a link instead"
    chmod u+w "$app" "$app/RockyPet.exe"
}

offline() {
    scenario offline "no network"
    start
    wait_for 60 "the check is over" check_is_done
    say "$(log | tail -1)"
    still_old
}

# A fresh one: the last run may have been interrupted at any point.
rm -rf "$WINEPREFIX"
wineboot -i >/dev/null 2>&1
for name in ${*:-$all}; do
    "$name"
done
stop
printf '\nall scenarios passed: %s\n' "${*:-$all}"
