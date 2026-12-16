//! A PC that loses power at the worst moments, to run whole updates on. The files are real
//! (in a temp folder), the processes are not: an "exe" is a short text that says which
//! version it is and how healthy.
//!
//! The rule every test here enforces: the file at the exe's path is always a complete old or
//! new version, and every start that is not itself cut short ends with a running Rocky.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use rocky_core::update::{Digest, Phase, Source, UpdateState, Url, Version};

use super::fetch::{Checker, Found, Net, Reply, Trouble};
use super::flow::{
    self, Booted, Download, HELPER_FLAG, Paths, SKIP_FLAG, StageError, Start, StateFile,
};
use super::machine::{Child, Machine};
use crate::release::version_line;

const V1: &str = "0.1.0-rc.1";
const V2: &str = "0.1.0-rc.2";
const V3: &str = "0.1.0-rc.3";

/// How the process behind an "exe" behaves once it is the installed one.
const GOOD: &str = "good";
/// Dies while it creates its windows, or soon after.
const CRASHES: &str = "crashes";
/// Dies before it even gets to [`flow::boot`], a few lines into the program.
const STILLBORN: &str = "stillborn";
const HANGS: &str = "hangs";
const WONT_START: &str = "wont-start";
const QUITS: &str = "quits";

fn exe(version: &str, health: &str) -> Vec<u8> {
    format!("MZ {version} {health} {} end", "x".repeat(200)).into_bytes()
}

/// `(version, health)` of a complete exe.
fn read_exe(bytes: &[u8]) -> Option<(String, String)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut words = text.strip_suffix(" end")?.split(' ');
    (words.next()? == "MZ").then_some(())?;
    Some((words.next()?.to_owned(), words.next()?.to_owned()))
}

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

/// Good enough to tell files apart.
fn digest(bytes: &[u8]) -> Digest {
    let mut out = [0; 32];
    for (lane, chunk) in out.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let mut h = 0xcbf2_9ce4_8422_2325_u64 ^ lane as u64;
        for &b in bytes {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        chunk.copy_from_slice(&h.to_le_bytes());
    }
    Digest(out)
}

/// When the power goes: at the `op`-th change to the disk, and how far that one gets
/// (0 = not at all, 1 = halfway if it can be, 2 = completely). 3 = no power cut, but a disk
/// that writes half of the file and says it was all.
#[derive(Clone, Copy, Debug)]
struct Cut {
    op: u32,
    how_far: u8,
}

struct Inner {
    root: PathBuf,
    paths: Paths,
    memory: StateFile,
    cut: Cell<Option<Cut>>,
    dead: Cell<bool>,
    ops: Cell<u32>,
    /// The version of the Rocky on screen.
    on_screen: RefCell<Option<String>>,
    /// The exe cannot be replaced this many more times (a virus scanner has it open).
    busy: Cell<u32>,
    writable: Cell<bool>,
    auto: Cell<bool>,
    paused_ms: Cell<u64>,
    log: RefCell<Vec<String>>,
    started_with: RefCell<Vec<String>>,
    /// Processes started by the updater: "helper", or the version of the exe.
    started: RefCell<Vec<String>>,
}

#[derive(Clone)]
struct Pc(Rc<Inner>);

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Pc {
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "rockypet-update-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let app = root.join("app");
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("RockyPet.exe"), exe(V1, GOOD)).unwrap();
        Self(Rc::new(Inner {
            paths: Paths::of(&app.join("RockyPet.exe")),
            memory: StateFile(root.join("update.json")),
            root,
            cut: Cell::new(None),
            dead: Cell::new(false),
            ops: Cell::new(0),
            on_screen: RefCell::new(None),
            busy: Cell::new(0),
            writable: Cell::new(true),
            auto: Cell::new(true),
            paused_ms: Cell::new(0),
            log: RefCell::new(Vec::new()),
            started_with: RefCell::new(Vec::new()),
            started: RefCell::new(Vec::new()),
        }))
    }

    fn paths(&self) -> &Paths {
        &self.0.paths
    }

    /// Count a change to the disk. `Ok(None)`: do it. `Ok(Some(n))`: the power goes now,
    /// after `n`. `Err`: it is gone already.
    fn op(&self) -> io::Result<Option<u8>> {
        if self.0.dead.get() {
            return Err(io::Error::other("no power"));
        }
        self.0.ops.set(self.0.ops.get() + 1);
        Ok(match self.0.cut.get() {
            Some(cut) if cut.op == self.0.ops.get() => {
                self.0.dead.set(cut.how_far < 3);
                Some(cut.how_far)
            }
            _ => None,
        })
    }

    /// A change that either happens or does not.
    fn atomic(&self, f: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        match self.op()? {
            None | Some(3) => f(),
            Some(2) => f().and(Err(io::Error::other("power cut"))),
            Some(_) => Err(io::Error::other("power cut")),
        }
    }

    /// The exe at the path that matters. Panics when it is not a complete one.
    fn installed(&self) -> (String, String) {
        let bytes = fs::read(&self.paths().exe).expect("there is always an exe");
        read_exe(&bytes).expect("the exe is always complete")
    }

    fn on_screen(&self) -> Option<String> {
        self.0.on_screen.borrow().clone()
    }

    fn logged(&self, text: &str) -> bool {
        self.0.log.borrow().iter().any(|l| l.contains(text))
    }

    /// Somebody starts the exe: the human, the Run key or the helper.
    fn run_exe(&self, args: &[String]) -> Process {
        *self.0.started_with.borrow_mut() = args.to_vec();
        let (version, health) = self.installed();
        let mut process = Process {
            pc: self.clone(),
            on_trial: false,
            health,
            polls: 0,
            exit: None,
            is_helper: false,
        };
        if process.health == STILLBORN {
            process.exit = Some(0xC000_0005);
            return process;
        }
        let me = v(&version);
        let skip = args.iter().any(|a| a == SKIP_FLAG);
        let start = Start {
            me: &me,
            auto: self.0.auto.get(),
            skip,
            args: args.iter().filter(|a| *a != SKIP_FLAG).cloned().collect(),
        };
        match flow::boot(self, self.paths(), &self.0.memory, start) {
            Booted::Run { on_trial } => {
                process.on_trial = on_trial;
                match process.health.as_str() {
                    QUITS => process.exit = Some(0),
                    CRASHES => process.exit = Some(0xC000_0409),
                    _ => *self.0.on_screen.borrow_mut() = Some(version),
                }
            }
            Booted::Yield => process.exit = Some(0),
            Booted::HandOver => {
                if flow::hand_over(self, self.paths()) {
                    process.exit = Some(0);
                } else {
                    process.on_trial = flow::is_on_trial(self.paths(), &me);
                    *self.0.on_screen.borrow_mut() = Some(version);
                }
            }
        }
        process
    }

    /// The human signs in: Rocky starts and stays for a while.
    fn start_rocky(&self) {
        *self.0.on_screen.borrow_mut() = None;
        let mut process = self.run_exe(&["--autostart".to_owned()]);
        for _ in 0..5 {
            process.poll();
        }
        if self.on_screen().is_some() {
            flow::tidy(self, self.paths());
        }
    }

    fn reboot(&self) {
        *self.0.on_screen.borrow_mut() = None;
        self.0.dead.set(false);
        self.0.cut.set(None);
    }

    fn stage(&self, bytes: &[u8]) -> Result<(), StageError> {
        self.stage_as(&read_exe(bytes).unwrap().0, bytes)
    }

    fn stage_as(&self, version: &str, bytes: &[u8]) -> Result<(), StageError> {
        let new = Download {
            version: &v(version),
            bytes,
            digest: digest(bytes),
            says: &version_line(version),
        };
        flow::stage(self, self.paths(), &v(&self.installed().0), new, false)
    }

    fn blamed(&self) -> Option<String> {
        let state = self.0.memory.load();
        state.failed_version.map(|v| v.to_string())
    }

    fn is_clean(&self) -> bool {
        !self.paths().dir.exists()
    }
}

struct Process {
    pc: Pc,
    on_trial: bool,
    health: String,
    polls: u32,
    exit: Option<u32>,
    is_helper: bool,
}

impl Child for Process {
    fn poll(&mut self) -> Option<u32> {
        if self.pc.0.dead.get() {
            return Some(1);
        }
        if self.is_helper {
            flow::finish(&self.pc, self.pc.paths());
            return Some(0);
        }
        if self.exit.is_none() {
            self.polls += 1;
            if self.health == GOOD && self.on_trial && self.polls == 3 {
                flow::confirm(&self.pc, self.pc.paths());
            }
        }
        self.exit
    }

    fn kill(&mut self) {
        self.exit = Some(1);
        *self.pc.0.on_screen.borrow_mut() = None;
    }
}

impl Machine for Pc {
    type Child = Process;

    fn sha256(&self, bytes: &[u8]) -> io::Result<Digest> {
        Ok(digest(bytes))
    }

    fn make_folder(&self, dir: &Path) -> io::Result<()> {
        self.atomic(|| fs::create_dir_all(dir))
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        assert_ne!(path, self.paths().exe, "nobody writes into the exe");
        match self.op()? {
            None => fs::write(path, bytes),
            Some(0) => Err(io::Error::other("power cut")),
            Some(1) => {
                fs::write(path, &bytes[..bytes.len() / 2]).and(Err(io::Error::other("power cut")))
            }
            Some(3) => fs::write(path, &bytes[..bytes.len() / 2]),
            Some(_) => fs::write(path, bytes).and(Err(io::Error::other("power cut"))),
        }
    }

    fn replace(&self, from: &Path, to: &Path) -> io::Result<()> {
        if to == self.paths().exe {
            if self.0.busy.get() > 0 {
                self.0.busy.set(self.0.busy.get() - 1);
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            assert_eq!(self.on_screen(), None, "a running exe is never replaced");
        }
        self.atomic(|| fs::rename(from, to))
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        assert_ne!(path, self.paths().exe, "nobody deletes the exe");
        if !path.exists() && !self.0.dead.get() {
            return Ok(());
        }
        self.atomic(|| fs::remove_file(path))
    }

    fn remove_folder(&self, dir: &Path) -> io::Result<()> {
        self.atomic(|| fs::remove_dir(dir))
    }

    fn may_replace(&self, _: &Path, dir: &Path) -> bool {
        self.0.writable.get() && self.make_folder(dir).is_ok()
    }

    fn start(&self, path: &Path, args: &[String]) -> io::Result<Process> {
        if self.0.dead.get() {
            return Err(io::Error::other("no power"));
        }
        let is_helper = path == self.paths().old_exe();
        if is_helper {
            assert_eq!(args, [HELPER_FLAG]);
            let (version, _) = read_exe(&fs::read(path)?).expect("a complete helper");
            self.0.started.borrow_mut().push("helper".to_owned());
            return Ok(Process {
                pc: self.clone(),
                on_trial: false,
                health: version,
                polls: 0,
                exit: None,
                is_helper,
            });
        }
        assert_eq!(path, self.paths().exe);
        self.0.started.borrow_mut().push(self.installed().0);
        if self.installed().1 == WONT_START {
            return Err(io::Error::other("not a valid Win32 application"));
        }
        Ok(self.run_exe(args))
    }

    fn ask_version(&self, path: &Path) -> io::Result<String> {
        let bytes = fs::read(path)?;
        let (version, _) = read_exe(&bytes).ok_or(io::ErrorKind::InvalidData)?;
        Ok(format!("{}\r\n", version_line(&version)))
    }

    fn pause(&self, ms: u32) {
        self.0.paused_ms.set(self.0.paused_ms.get() + u64::from(ms));
    }

    fn shutting_down(&self) -> bool {
        self.0.dead.get()
    }

    fn log(&self, text: &str) {
        self.0.log.borrow_mut().push(text.to_owned());
    }
}

// ------------------------------------------------------------------------ the swap -------

#[test]
fn the_next_start_runs_the_new_version() {
    let pc = Pc::new();
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V1));
    assert!(pc.is_clean(), "no update, no folder");
    pc.stage(&exe(V2, GOOD)).unwrap();
    assert_eq!(pc.installed().0, V1, "nothing changes while he runs");
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V2));
    assert_eq!(pc.installed().0, V2);
    assert_eq!(*pc.0.started_with.borrow(), ["--autostart"]);
    assert!(pc.is_clean(), "nothing is left behind");
    assert_eq!(pc.blamed(), None);
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V2));
}

#[test]
fn on_demand_works_the_same_way() {
    let pc = Pc::new();
    pc.start_rocky();
    assert!(!flow::prepare_now(&pc, pc.paths(), &v(V1)), "nothing waits");
    pc.stage(&exe(V2, GOOD)).unwrap();
    *pc.0.on_screen.borrow_mut() = None; // Rocky quits
    assert!(flow::prepare_now(&pc, pc.paths(), &v(V1)));
    assert!(flow::hand_over(&pc, pc.paths()));
    assert_eq!(pc.on_screen().as_deref(), Some(V2));
    assert!(pc.0.started_with.borrow().is_empty());
}

#[test]
fn a_bad_version_is_rolled_back_by_itself_and_not_tried_again() {
    for health in [CRASHES, STILLBORN, HANGS, WONT_START] {
        let pc = Pc::new();
        pc.stage(&exe(V2, health)).unwrap();
        pc.start_rocky();
        assert_eq!(pc.on_screen().as_deref(), Some(V1), "{health}");
        assert_eq!(pc.installed(), (V1.into(), GOOD.into()), "{health}");
        assert_eq!(pc.blamed().as_deref(), Some(V2), "{health}");
        assert!(pc.is_clean(), "{health}");
    }
}

#[test]
fn a_version_that_just_quits_gets_three_chances() {
    let pc = Pc::new();
    pc.stage(&exe(V2, QUITS)).unwrap();
    for _ in 0..3 {
        pc.start_rocky();
        assert_eq!(pc.installed().0, V2);
    }
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V1));
    assert_eq!(pc.blamed().as_deref(), Some(V2));
}

#[test]
fn updates_off_keep_what_is_staged_but_leave_it_alone() {
    let pc = Pc::new();
    pc.stage(&exe(V2, GOOD)).unwrap();
    pc.0.auto.set(false);
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V1));
    let journal = pc.paths().staged(&pc, &v(V1)).expect("still there");
    flow::request(&pc, pc.paths(), journal);
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V2));
}

#[test]
fn a_busy_exe_is_worth_waiting_for_but_not_forever() {
    let pc = Pc::new();
    pc.stage(&exe(V2, GOOD)).unwrap();
    pc.0.busy.set(20);
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V2), "5 seconds later");

    let pc = Pc::new();
    pc.stage(&exe(V2, GOOD)).unwrap();
    pc.0.busy.set(u32::MAX);
    for _ in 0..3 {
        pc.start_rocky();
        assert_eq!(pc.on_screen().as_deref(), Some(V1));
        assert_eq!(pc.blamed(), None);
        assert_eq!(pc.0.started_with.borrow().last().unwrap(), SKIP_FLAG);
    }
    let before = pc.0.paused_ms.get();
    pc.start_rocky();
    assert_eq!(pc.0.paused_ms.get(), before, "no more waiting at sign-in");
    assert_eq!(pc.on_screen().as_deref(), Some(V1));
    assert_eq!(pc.blamed().as_deref(), Some(V2));
    assert!(pc.is_clean());
}

#[test]
fn damaged_files_are_never_installed() {
    let pc = Pc::new();
    pc.stage(&exe(V2, GOOD)).unwrap();
    fs::write(pc.paths().new_exe(), b"MZ bit rot").unwrap();
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V1));
    assert_eq!(pc.blamed(), None, "the version cannot help it");
    assert!(pc.is_clean());
    assert!(pc.0.started.borrow().is_empty(), "not worth a restart");

    let pc = Pc::new();
    pc.stage(&exe(V2, GOOD)).unwrap();
    fs::write(pc.paths().journal(), b"{\"schema\": 1, \"phase\": \"tri").unwrap();
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V1));
    assert!(pc.is_clean());
}

/// A PC that went down right after the exe was replaced.
fn cut_off_on_trial(health: &str, phase: Phase) -> Pc {
    let pc = Pc::new();
    pc.stage(&exe(V2, health)).unwrap();
    assert!(flow::prepare_now(&pc, pc.paths(), &v(V1)));
    fs::rename(pc.paths().new_exe(), &pc.paths().exe).unwrap();
    let mut journal = pc.paths().load_journal().unwrap();
    journal.enter(phase);
    journal.starts = 1;
    fs::write(pc.paths().journal(), journal.to_json_pretty()).unwrap();
    pc
}

#[test]
fn a_rollback_that_was_cut_short_is_finished_without_another_try() {
    let pc = cut_off_on_trial(CRASHES, Phase::RollingBack);
    pc.start_rocky();
    assert_eq!(*pc.0.started.borrow(), ["helper", V1]);
    assert_eq!(pc.on_screen().as_deref(), Some(V1));
    assert_eq!(pc.blamed().as_deref(), Some(V2));
    // The note that a rollback has begun is what makes the difference.
    let ops = life_with_power_cuts(CRASHES, &[]);
    let noted = (1..=ops).any(|op| {
        let pc = Pc::new();
        pc.stage(&exe(V2, CRASHES)).unwrap();
        pc.0.ops.set(0);
        pc.0.cut.set(Some(Cut { op, how_far: 0 }));
        pc.start_rocky();
        let journal = pc.paths().load_journal();
        pc.installed().0 == V2 && journal.is_some_and(|j| j.phase == Phase::RollingBack)
    });
    assert!(noted);
}

#[test]
fn without_the_old_version_the_new_one_just_runs() {
    for damage in [(|p| fs::remove_file(p).unwrap()) as fn(PathBuf), |p| {
        fs::write(p, b"MZ bit rot").unwrap()
    }] {
        let pc = cut_off_on_trial(GOOD, Phase::Trial);
        damage(pc.paths().old_exe());
        pc.start_rocky();
        assert!(pc.0.started.borrow().is_empty(), "no helper to start");
        assert_eq!(pc.on_screen().as_deref(), Some(V2));
        assert!(pc.is_clean());
    }
}

#[test]
fn an_installer_in_the_meantime_wins() {
    // Before the swap.
    let pc = Pc::new();
    pc.stage(&exe(V2, GOOD)).unwrap();
    fs::write(&pc.paths().exe, exe(V3, GOOD)).unwrap();
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V3));
    assert!(pc.is_clean());

    // While the new version was on trial, and looked as if it had died.
    let pc = Pc::new();
    pc.stage(&exe(V2, CRASHES)).unwrap();
    assert!(flow::prepare_now(&pc, pc.paths(), &v(V1)));
    let mut journal = pc.paths().load_journal().unwrap();
    journal.enter(Phase::RollingBack);
    fs::write(pc.paths().journal(), journal.to_json_pretty()).unwrap();
    fs::write(&pc.paths().exe, exe(V3, GOOD)).unwrap();
    flow::finish(&pc, pc.paths());
    assert_eq!(pc.installed().0, V3);
    assert_eq!(pc.on_screen().as_deref(), Some(V3));
}

#[test]
fn staging_replaces_an_older_waiting_update_and_leaves_nothing_of_a_failed_one() {
    let pc = Pc::new();
    pc.stage(&exe(V2, GOOD)).unwrap();
    pc.stage(&exe(V3, GOOD)).unwrap();
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V3));

    let pc = Pc::new();
    let result = pc.stage_as(V3, &exe(V2, GOOD));
    assert!(matches!(result, Err(StageError::BadExe(_))), "{result:?}");
    assert!(!pc.paths().candidate().exists() && !pc.paths().new_exe().exists());
    assert!(pc.paths().load_journal().is_none());
}

/// One whole life of an update with the power going at `cuts` (counted from the previous
/// reboot). Returns how many disk operations the first leg had, to know when to stop.
fn life_with_power_cuts(health: &str, cuts: &[Cut]) -> u32 {
    let pc = Pc::new();
    let what = format!("{health} {cuts:?}");
    let mut cuts = cuts.iter();
    let mut arm = || {
        pc.0.ops.set(0);
        pc.0.cut.set(cuts.next().copied());
    };
    arm();
    let mut first_leg = 0;
    let mut rounds = 0;
    loop {
        rounds += 1;
        assert!(rounds < 12, "no end in sight: {what}: {:?}", pc.0.log);
        // The human uses the PC for a day: Rocky starts, finds the update, starts again.
        pc.start_rocky();
        first_leg = first_leg.max(pc.0.ops.get());
        if !pc.0.dead.get() {
            assert!(pc.on_screen().is_some(), "no Rocky: {what}");
            let tried = pc.blamed().is_some() || pc.installed().0 == V2;
            if tried {
                break;
            }
            if pc.paths().staged(&pc, &v(V1)).is_none() {
                let _ = pc.stage(&exe(V2, health));
            }
        }
        first_leg = first_leg.max(pc.0.ops.get());
        pc.installed(); // panics unless complete
        if pc.0.dead.get() {
            pc.reboot();
            arm();
        }
    }
    pc.reboot();
    pc.start_rocky();
    let expected = if health == GOOD { V2 } else { V1 };
    assert_eq!(pc.installed().0, expected, "{what}: {:?}", pc.0.log);
    assert_eq!(pc.on_screen().as_deref(), Some(expected), "{what}");
    assert!(pc.is_clean(), "leftovers: {what}");
    first_leg
}

#[test]
fn a_power_cut_at_any_moment_never_bricks_rocky() {
    for health in [GOOD, CRASHES, HANGS] {
        let ops = life_with_power_cuts(health, &[]);
        assert!(ops > 10, "{health}: only {ops} steps?");
        for op in 1..=ops + 1 {
            for how_far in 0..3 {
                life_with_power_cuts(health, &[Cut { op, how_far }]);
            }
        }
    }
}

#[test]
fn not_even_a_second_power_cut_during_the_recovery() {
    // Some ten thousand lives. Windows takes its time over small files, so there (in CI) it
    // is every seventh; Linux does them all.
    let every = if cfg!(windows) { 7 } else { 1 };
    for health in [GOOD, CRASHES] {
        let ops = life_with_power_cuts(health, &[]);
        for op in 1..=ops {
            for second in 1..=ops {
                for how_far in 0..9 {
                    if !(op + second + u32::from(how_far)).is_multiple_of(every) {
                        continue;
                    }
                    let cuts = [
                        Cut {
                            op,
                            how_far: how_far / 3,
                        },
                        Cut {
                            op: second,
                            how_far: how_far % 3,
                        },
                    ];
                    life_with_power_cuts(health, &cuts);
                }
            }
        }
    }
}

#[test]
fn a_disk_that_lies_never_bricks_rocky_either() {
    for health in [GOOD, CRASHES] {
        let ops = life_with_power_cuts(health, &[]);
        for op in 1..=ops {
            life_with_power_cuts(health, &[Cut { op, how_far: 3 }]);
        }
    }
}

// ---------------------------------------------------------------------- the check --------

/// GitHub as a table of answers.
#[derive(Default)]
struct Web {
    pages: HashMap<String, Reply>,
    asked: RefCell<Vec<String>>,
}

const LIST: &str = "https://api.github.com:443/repos/AnujCtrl/rocky-pet/releases";

fn asset(version: &str, name: &str) -> String {
    format!("https://github.com:443/AnujCtrl/rocky-pet/releases/download/v{version}/{name}")
}

fn cdn(version: &str, name: &str) -> String {
    format!("https://release-assets.githubusercontent.com:443/{version}/{name}")
}

fn page(body: &[u8]) -> Reply {
    Reply {
        status: 200,
        location: None,
        length: Some(body.len() as u64),
        body: body.to_vec(),
    }
}

fn redirect(to: &str) -> Reply {
    Reply {
        status: 302,
        location: Some(to.to_owned()),
        ..Default::default()
    }
}

impl Web {
    /// GitHub with a list of `(version, exe)` releases, assets behind a redirect.
    fn with(releases: &[(&str, &[u8])]) -> Self {
        let mut web = Self::default();
        let mut list = Vec::new();
        for (version, exe) in releases {
            let sum = format!("{}  RockyPet.exe\n", digest(exe));
            list.push(format!(
                r#"{{"tag_name":"v{version}","draft":false,"prerelease":true,"assets":[
                    {{"name":"RockyPet.exe","state":"uploaded","size":{},"digest":"sha256:{}"}},
                    {{"name":"RockyPet.exe.sha256","state":"uploaded","size":79}}]}}"#,
                exe.len(),
                digest(exe),
            ));
            for (name, body) in [
                ("RockyPet.exe", *exe),
                ("RockyPet.exe.sha256", sum.as_bytes()),
            ] {
                let signed = format!("{}?sig=abc", cdn(version, name));
                web.pages.insert(asset(version, name), redirect(&signed));
                web.pages.insert(cdn(version, name), page(body));
            }
        }
        let list = format!("[{}]", list.join(","));
        web.pages.insert(LIST.to_owned(), page(list.as_bytes()));
        web
    }

    fn set(&mut self, url: &str, reply: Reply) {
        self.pages.insert(url.to_owned(), reply);
    }
}

impl Net for Web {
    fn get(&self, url: &Url, limit: usize) -> Result<Reply, String> {
        let url = url.to_string();
        self.asked.borrow_mut().push(url.clone());
        let reply = self.pages.get(&url).ok_or("offline")?.clone();
        if reply.body.len() > limit {
            return Err("too long".to_owned());
        }
        Ok(reply)
    }
}

fn check(pc: &Pc, web: &Web, manual: bool) -> (Result<Found, Trouble>, UpdateState) {
    let me = v(&pc.installed().0);
    let mut state = pc.0.memory.load();
    let checker = Checker {
        m: pc,
        net: web,
        source: Source::GitHub,
        paths: pc.paths(),
        me: &me,
        cancel: &AtomicBool::new(false),
    };
    let result = checker.check(manual, &mut state);
    pc.0.memory.save(pc, &state).unwrap();
    (result, state)
}

/// Nothing that could be mistaken for a good update, and still the old Rocky.
fn assert_untouched(pc: &Pc, what: &str) {
    assert!(pc.paths().load_journal().is_none(), "{what}");
    assert!(!pc.paths().dir.exists(), "{what}: leftovers");
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V1), "{what}");
    assert!(pc.is_clean(), "{what}");
}

#[test]
fn from_the_release_list_to_the_new_rocky() {
    let pc = Pc::new();
    let (new, newer) = (exe(V2, GOOD), exe(V3, GOOD));
    let web = Web::with(&[(V2, &new), (V1, &exe(V1, GOOD))]);
    assert_eq!(check(&pc, &web, false).0, Ok(Found::Ready(v(V2))));
    let asked = web.asked.borrow().len();
    assert_eq!(asked, 5, "the list, and two files behind a redirect each");
    // The next day: it is still waiting, nothing is downloaded twice.
    assert_eq!(check(&pc, &web, false).0, Ok(Found::Ready(v(V2))));
    assert_eq!(web.asked.borrow().len(), asked + 1);
    // Another release before Rocky ever restarted.
    let web = Web::with(&[(V3, &newer), (V2, &new)]);
    assert_eq!(check(&pc, &web, false).0, Ok(Found::Ready(v(V3))));
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V3));
    assert_eq!(check(&pc, &web, false).0, Ok(Found::UpToDate));
}

#[test]
fn a_wrong_checksum_is_rejected() {
    let good = exe(V2, GOOD);
    let mut bad = good.clone();
    bad[20] ^= 1;
    // The exe was tampered with.
    let mut web = Web::with(&[(V2, &good)]);
    web.set(&cdn(V2, "RockyPet.exe"), page(&bad));
    let pc = Pc::new();
    let (result, state) = check(&pc, &web, false);
    assert!(matches!(result, Err(Trouble::Rejected(_))), "{result:?}");
    assert_eq!(state.failed_version, None, "it may be repaired tomorrow");
    assert_untouched(&pc, "bad exe");

    // Exe and .sha256 were both replaced, but GitHub knows better.
    let mut web = Web::with(&[(V2, &good)]);
    let sum = format!("{}  RockyPet.exe\n", digest(&bad));
    web.set(&cdn(V2, "RockyPet.exe"), page(&bad));
    web.set(&cdn(V2, "RockyPet.exe.sha256"), page(sum.as_bytes()));
    let pc = Pc::new();
    let result = check(&pc, &web, false).0;
    assert!(matches!(result, Err(Trouble::Rejected(_))), "{result:?}");
    assert_untouched(&pc, "two bad files");

    // No usable checksum at all.
    let mut web = Web::with(&[(V2, &good)]);
    web.set(&cdn(V2, "RockyPet.exe.sha256"), page(b"<html>"));
    let pc = Pc::new();
    let result = check(&pc, &web, false).0;
    assert!(matches!(result, Err(Trouble::Rejected(_))), "{result:?}");
    assert_untouched(&pc, "no checksum");
}

#[test]
fn a_download_that_is_cut_off_is_thrown_away() {
    let good = exe(V2, GOOD);
    let half = &good[..good.len() / 2];
    for length in [Some(good.len() as u64), Some(half.len() as u64), None] {
        let mut web = Web::with(&[(V2, &good)]);
        let cut = Reply {
            length,
            ..page(half)
        };
        web.set(&cdn(V2, "RockyPet.exe"), cut);
        let pc = Pc::new();
        let result = check(&pc, &web, false).0;
        assert!(matches!(result, Err(Trouble::Unreachable(_))), "{result:?}");
        assert_untouched(&pc, "half an exe");
    }
}

#[test]
fn a_failed_download_does_not_cost_the_update_that_is_already_waiting() {
    let pc = Pc::new();
    let (new, newer) = (exe(V2, GOOD), exe(V3, GOOD));
    check(&pc, &Web::with(&[(V2, &new)]), false).0.unwrap();
    let mut web = Web::with(&[(V3, &newer), (V2, &new)]);
    web.set(&cdn(V3, "RockyPet.exe"), page(&newer[..newer.len() / 2]));
    let result = check(&pc, &web, false).0;
    assert!(matches!(result, Err(Trouble::Unreachable(_))), "{result:?}");
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V2));
    assert!(pc.is_clean());
}

#[test]
fn only_github_over_https() {
    let good = exe(V2, GOOD);
    for target in [
        "http://release-assets.githubusercontent.com/x",
        "http://github.com/x",
        "https://evil.example/RockyPet.exe",
        "https://githubusercontent.com.evil.example/x",
        "https://github.com:8443/x",
        "http://127.0.0.1:8099/x",
        "file:///C:/x",
        "/relative",
        "",
    ] {
        let mut web = Web::with(&[(V2, &good)]);
        web.set(&asset(V2, "RockyPet.exe"), redirect(target));
        let pc = Pc::new();
        let result = check(&pc, &web, false).0;
        assert!(matches!(result, Err(Trouble::Unreachable(_))), "{target}");
        let asked = web.asked.borrow();
        assert!(
            asked.iter().all(|u| u.starts_with("https://api.github.com")
                || u.starts_with("https://github.com:443/AnujCtrl/rocky-pet/")
                || u.starts_with("https://release-assets.githubusercontent.com")),
            "{asked:?}"
        );
        assert_untouched(&pc, target);
    }
    // Round and round.
    let mut web = Web::with(&[(V2, &good)]);
    let url = asset(V2, "RockyPet.exe");
    web.set(&url, redirect(&url));
    let pc = Pc::new();
    assert!(check(&pc, &web, false).0.is_err());
    assert!(web.asked.borrow().len() < 12);
}

#[test]
fn offline_and_rate_limits_are_normal() {
    let pc = Pc::new();
    let result = check(&pc, &Web::default(), false).0;
    assert!(matches!(result, Err(Trouble::Unreachable(_))));
    for status in [403, 404, 429, 500, 503] {
        let mut web = Web::default();
        let reply = Reply {
            status,
            ..Default::default()
        };
        web.set(LIST, reply);
        let result = check(&pc, &web, true).0;
        assert!(matches!(result, Err(Trouble::Unreachable(_))), "{status}");
    }
    let mut web = Web::default();
    web.set(LIST, page(b"<html>a hotel's sign-in page</html>"));
    let result = check(&pc, &web, false).0;
    assert!(matches!(result, Err(Trouble::Unreachable(_))));
    assert_untouched(&pc, "offline");
}

#[test]
fn a_folder_that_is_not_ours_gets_no_download() {
    let pc = Pc::new();
    pc.0.writable.set(false);
    let web = Web::with(&[(V2, &exe(V2, GOOD))]);
    assert_eq!(check(&pc, &web, true).0, Ok(Found::ByHand(v(V2))));
    assert_eq!(web.asked.borrow().len(), 1, "only the list");
    assert_untouched(&pc, "read-only folder");
}

#[test]
fn a_version_that_failed_is_skipped_until_there_is_a_newer_one_or_the_human_asks() {
    let pc = Pc::new();
    let bad = exe(V2, CRASHES);
    let web = Web::with(&[(V2, &bad)]);
    assert_eq!(check(&pc, &web, false).0, Ok(Found::Ready(v(V2))));
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V1));
    assert_eq!(check(&pc, &web, false).0, Ok(Found::UpToDate));
    assert_eq!(check(&pc, &web, true).0, Ok(Found::Ready(v(V2))));
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V1), "rolled back again");
    let web = Web::with(&[(V3, &exe(V3, GOOD)), (V2, &bad)]);
    assert_eq!(check(&pc, &web, false).0, Ok(Found::Ready(v(V3))));
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V3));
}

#[test]
fn an_exe_of_another_version_is_blamed() {
    let pc = Pc::new();
    let web = Web::with(&[(V2, &exe(V3, GOOD))]);
    let (result, state) = check(&pc, &web, false);
    assert!(matches!(result, Err(Trouble::Rejected(_))), "{result:?}");
    assert_eq!(state.failed_version, Some(v(V2)));
    assert_untouched(&pc, "mislabelled");
    assert_eq!(check(&pc, &web, false).0, Ok(Found::UpToDate));
}

#[test]
fn a_withdrawn_release_is_dropped() {
    let pc = Pc::new();
    let web = Web::with(&[(V2, &exe(V2, GOOD))]);
    check(&pc, &web, false).0.unwrap();
    let web = Web::with(&[(V1, &exe(V1, GOOD))]);
    assert_eq!(check(&pc, &web, false).0, Ok(Found::UpToDate));
    assert!(pc.logged("withdrawn"));
    assert_untouched(&pc, "withdrawn");
}

#[test]
fn a_manual_check_installs_even_with_updates_off() {
    let pc = Pc::new();
    pc.0.auto.set(false);
    let web = Web::with(&[(V2, &exe(V2, GOOD))]);
    check(&pc, &web, true).0.unwrap();
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V2));
    // Found in the background before updates were switched off, then asked for.
    let pc = Pc::new();
    check(&pc, &web, false).0.unwrap();
    pc.0.auto.set(false);
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V1));
    check(&pc, &web, true).0.unwrap();
    pc.start_rocky();
    assert_eq!(pc.on_screen().as_deref(), Some(V2));
}

#[test]
fn quitting_stops_a_check() {
    let pc = Pc::new();
    let web = Web::with(&[(V2, &exe(V2, GOOD))]);
    let checker = Checker {
        m: &pc,
        net: &web,
        source: Source::GitHub,
        paths: pc.paths(),
        me: &v(V1),
        cancel: &AtomicBool::new(true),
    };
    let result = checker.check(false, &mut UpdateState::default());
    assert!(matches!(result, Err(Trouble::Unreachable(_))));
    assert!(web.asked.borrow().is_empty());
}
