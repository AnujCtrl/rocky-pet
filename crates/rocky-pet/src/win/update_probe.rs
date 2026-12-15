//! The selftest's `update` probe: one good and one broken update from download to proven
//! version (or back), with real files and real processes, on throwaway copies of this exe in
//! the selftest's temp folder. No network, no registry, and the real exe is only read.
//!
//! All copies are the same program, so each one gets a last line that says which version it
//! plays (bytes behind the end of an exe do not disturb Windows). As `--selftest-probe
//! update-run` such a copy does what `win::update::begin` does, minus the app.
//!
//! `--selftest-probe update-live` is for developers and not part of `--selftest`: it asks
//! the real GitHub, and only reads.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use rocky_core::update::{Digest, Source, Url, Version, pick_release};

use super::http::WinHttp;
use super::util::exe_path;
use super::{panic, paths, update::Pc};
use crate::release::{self, VERSION, version_line};
use crate::update::fetch::{Checker, Net, Reply, Trouble};
use crate::update::flow::{self, Booted, Download, Paths, Start, StateFile};
use crate::update::machine::Machine;

const OLD: &str = "0.0.1";
const NEW: &str = "0.0.2";
const GOOD: &str = "good";
const BROKEN: &str = "broken";
const MARK: &str = "\nrocky-update-probe ";
/// One update, start to finish. (The probe as a whole has 30 seconds.)
const PATIENCE: Duration = Duration::from_secs(13);
const ROLE: &str = "--selftest-probe=update-run";

/// Run the probe `name` if it is one of ours. Exit codes as in `selftest::run_probe`.
pub fn run(name: &str) -> Option<i32> {
    let probe = match name {
        "update" => update,
        "update-run" => return Some(play_rocky()),
        "update-live" => live,
        _ => return None,
    };
    panic::install(paths::data_paths().crash_log, true);
    let (code, detail) = match probe() {
        Ok(detail) if release::source() == Source::GitHub => (0, detail),
        Ok(detail) => (2, format!("TEST BUILD, not for release: {detail}")),
        Err(why) => (1, why),
    };
    println!("{detail}");
    Some(code)
}

fn v(s: &str) -> Version {
    Version::parse(s).expect("a constant")
}

/// GitHub, played by three byte strings.
struct Canned<'a> {
    sum: String,
    exe: &'a [u8],
}

impl Net for Canned<'_> {
    fn get(&self, url: &Url, _: usize) -> Result<Reply, String> {
        let body = if url.path.ends_with(".sha256") {
            self.sum.clone().into_bytes()
        } else {
            self.exe.to_vec()
        };
        Ok(Reply {
            status: 200,
            length: Some(body.len() as u64),
            body,
            ..Default::default()
        })
    }
}

fn update() -> Result<String, String> {
    let root = paths::data_paths().dir;
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let pc = Pc::new(root.join("update.log"));

    let abc = pc.sha256(b"abc").map_err(|e| e.to_string())?.to_string();
    if abc != "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad" {
        return Err(format!("SHA-256(\"abc\") = {abc}"));
    }
    let me = exe_path().ok_or("cannot find RockyPet.exe")?;
    let exe = fs::read(me).map_err(|e| format!("cannot read RockyPet.exe: {e}"))?;
    let good = one_update(&pc, &root, &exe, GOOD)?;
    let broken = one_update(&pc, &root, &exe, BROKEN)?;
    Ok(format!(
        "sha256=ok tampered=refused {OLD}->{NEW} ok in {} ms, broken {NEW} rolled back in {} ms; \
         this is {} and updates from {}",
        good.as_millis(),
        broken.as_millis(),
        release::identity().map_or("no release".to_owned(), |v| v.tag()),
        release::source().releases_url(),
    ))
}

/// The whole life of an update whose new version is `health`.
fn one_update(pc: &Pc, root: &Path, exe: &[u8], health: &str) -> Result<Duration, String> {
    let started = Instant::now();
    let dir = root.join(health);
    let data = dir.join("data");
    fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    let copy = |version: &str, health: &str| {
        let mut bytes = exe.to_vec();
        bytes.extend(format!("{MARK}{version} {health}").bytes());
        bytes
    };
    let (old, new) = (copy(OLD, GOOD), copy(NEW, health));
    let paths = Paths::of(&dir.join("RockyPet.exe"));
    pc.write(&paths.exe, &old).map_err(|e| e.to_string())?;
    if !pc.may_replace(&paths.exe, &paths.dir) {
        return Err("the temp folder is not writable for updates".to_owned());
    }

    // Download: the published checksum decides.
    let digest = pc.sha256(&new).map_err(|e| e.to_string())?;
    let (me, to) = (v(OLD), v(NEW));
    let download = |published: Digest| {
        let net = Canned {
            sum: format!("{published}  RockyPet.exe\n"),
            exe: &new,
        };
        let checker = Checker {
            m: pc,
            net: &net,
            source: Source::GitHub,
            paths: &paths,
            me: &me,
            cancel: &AtomicBool::new(false),
        };
        checker.download(&rocky_core::update::Release {
            version: to.clone(),
            exe_size: new.len() as u64,
            exe_digest: None,
        })
    };
    let tampered = download(Digest([0xab; 32]));
    if !matches!(tampered, Err(Trouble::Rejected(_))) {
        return Err("a wrong checksum was not rejected".to_owned());
    }
    let (bytes, digest) = download(digest).map_err(|e| format!("download: {e:?}"))?;
    let new_version = Download {
        version: &to,
        bytes: &bytes,
        digest,
        says: &version_line(VERSION),
    };
    flow::stage(pc, &paths, &me, new_version, false).map_err(|e| format!("stage: {e:?}"))?;

    // Start the old version and watch what happens.
    Command::new(&paths.exe)
        .arg(ROLE)
        .env(paths::DATA_DIR_ENV, &data)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start the old version: {e}"))?;
    let (expected, bytes) = if health == GOOD {
        (NEW, &new)
    } else {
        (OLD, &old)
    };
    let trace = || fs::read_to_string(data.join("trace.txt")).unwrap_or_default();
    let done = format!("{expected} settled\n");
    while !trace().ends_with(&done) || paths.dir.exists() {
        if started.elapsed() > PATIENCE {
            return Err(format!(
                "{health}: stuck after {:?}; leftovers: {}; log: {}",
                trace(),
                paths.dir.exists(),
                fs::read_to_string(data.join("update.log")).unwrap_or_default(),
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let trace = trace();
    if fs::read(&paths.exe).ok().as_ref() != Some(bytes) {
        return Err(format!("{health}: the wrong exe is installed; {trace:?}"));
    }
    if !trace.contains(&format!("{NEW} runs on_trial=true")) {
        return Err(format!("{health}: {NEW} never ran; {trace:?}"));
    }
    let blamed = StateFile(data.join("update.json")).load().failed_version;
    if blamed != (health != GOOD).then_some(to) {
        return Err(format!("{health}: failed_version is {blamed:?}"));
    }
    Ok(started.elapsed())
}

/// `update-run`: be the Rocky that the last line of this exe says.
fn play_rocky() -> i32 {
    let data = paths::data_paths().dir;
    panic::install(data.join("crash.log"), false);
    let Some(exe) = exe_path() else { return 90 };
    let bytes = fs::read(&exe).unwrap_or_default();
    let tail = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(64)..]).into_owned();
    let Some((version, health)) = tail
        .rsplit_once(MARK)
        .and_then(|(_, line)| line.split_once(' '))
    else {
        return 91; // started by hand
    };
    let Some(me) = Version::parse(version) else {
        return 91;
    };
    let trace = |what: &str| {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(data.join("trace.txt"));
        let _ = file.and_then(|mut f| writeln!(f, "{version} {what}"));
    };
    let pc = Pc::new(data.join("update.log"));
    let paths = Paths::of(&exe);
    let memory = StateFile(data.join("update.json"));
    let start = Start {
        me: &me,
        auto: true,
        skip: false,
        args: vec![ROLE.to_owned()],
    };
    match flow::boot(&pc, &paths, &memory, start) {
        Booted::HandOver => {
            let ok = flow::hand_over(&pc, &paths);
            trace(&format!("hands over ok={ok}"));
        }
        Booted::Yield => trace("yields"),
        Booted::Run { on_trial } => {
            trace(&format!("runs on_trial={on_trial}"));
            if health == BROKEN {
                return 3;
            }
            if on_trial {
                flow::confirm(&pc, &paths);
            }
            flow::tidy(&pc, &paths);
            trace("settled");
        }
    }
    0
}

/// `update-live`: what would Rocky make of the real releases? Only GETs; the exe is verified
/// in memory and thrown away.
fn live() -> Result<String, String> {
    let dir = paths::data_paths().dir;
    let pc = Pc::new(dir.join("update-live.log"));
    let agent = format!("RockyPet/{VERSION}");
    let net = WinHttp::open(&agent, Arc::default())?;
    let paths = Paths::of(&dir.join("RockyPet.exe"));
    let mut lines = Vec::new();
    // Older than everything: a preview build, then a stable one.
    for me in ["0.0.1-rc.1", "0.0.1"] {
        let me = v(me);
        let checker = Checker {
            m: &pc,
            net: &net,
            source: Source::GitHub,
            paths: &paths,
            me: &me,
            cancel: &AtomicBool::new(false),
        };
        let list = checker.release_list().map_err(|e| format!("{e:?}"))?;
        let Some(release) = pick_release(&list, &me, None)? else {
            lines.push(format!("{me}: nothing newer"));
            continue;
        };
        let (exe, digest) = checker.download(&release).map_err(|e| format!("{e:?}"))?;
        lines.push(format!(
            "{me} -> {}: {} bytes, sha256 {digest} verified",
            release.version,
            exe.len()
        ));
    }
    Ok(lines.join("; "))
}
