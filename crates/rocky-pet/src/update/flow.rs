//! The way of an update through the folder next to the exe: [`stage`] puts a verified
//! download there, [`boot`] finds it at the next start, [`hand_over`] starts the helper,
//! [`finish`] is the helper, and [`confirm`] is the new version saying "I run".
//!
//! Every function may be cut off after (or in the middle of) any single step. What makes
//! that safe:
//! * the exe is only ever changed by [`Machine::replace`], which is atomic;
//! * the journal is written before a step that needs it, and also atomically;
//! * nothing but a checksum decides which exe is which.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use rocky_core::update::journal::{Circumstances, MAX_STARTS};
use rocky_core::update::{Boot, Digest, Journal, Phase, UpdateState, Version, on_boot};

use super::machine::{Child, Machine};
use crate::release::version_line;

/// The helper's only argument.
pub const HELPER_FLAG: &str = "--finish-update";
/// Start the version that is there, install nothing.
pub const SKIP_FLAG: &str = "--skip-update";

/// How long to wait for a lock somebody holds for a moment.
const LOCK_PATIENCE_MS: u32 = 5_000;
/// How long Rocky waits for the helper to take over.
const HELPER_PATIENCE_MS: u32 = 5_000;
/// How long the helper waits for the old Rocky to end before the exe can be replaced.
const SWAP_PATIENCE_MS: u32 = 15_000;
/// Putting the old version back is worth more patience.
const RESTORE_PATIENCE_MS: u32 = 60_000;
/// The new version has this long to prove itself. Counted in pauses, not on the clock: a PC
/// that sleeps for a night in between has not used any of it.
const TRIAL_MS: u32 = 120_000;
/// It ended in an orderly way without proving anything (another Rocky was faster, or the
/// human quit at once): wait a little for that other Rocky's proof.
const TRIAL_AFTER_EXIT_MS: u32 = 20_000;
const STEP_MS: u32 = 250;

/// The exe and the folder next to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub exe: PathBuf,
    pub dir: PathBuf,
}

const DIR_SUFFIX: &str = ".update";
const HELPER_NAME: &str = "old.exe";

impl Paths {
    pub fn of(exe: &Path) -> Self {
        let mut dir = exe.as_os_str().to_owned();
        dir.push(DIR_SUFFIX);
        Self {
            exe: exe.to_owned(),
            dir: dir.into(),
        }
    }

    /// The helper finds the exe from where it lies itself. It takes no path as an argument,
    /// so `--finish-update` cannot be pointed at another file.
    pub fn of_helper(helper: &Path) -> Option<Self> {
        let dir = helper.parent()?;
        let name = dir.file_name()?.to_str()?.strip_suffix(DIR_SUFFIX)?;
        let is_helper = helper.file_name()?.eq_ignore_ascii_case(HELPER_NAME);
        (is_helper && !name.is_empty()).then(|| Self {
            exe: dir.with_file_name(name),
            dir: dir.to_owned(),
        })
    }

    pub fn candidate(&self) -> PathBuf {
        self.dir.join("candidate.exe")
    }
    pub fn new_exe(&self) -> PathBuf {
        self.dir.join("new.exe")
    }
    pub fn old_exe(&self) -> PathBuf {
        self.dir.join(HELPER_NAME)
    }
    pub fn restore(&self) -> PathBuf {
        self.dir.join("restore.exe")
    }
    pub fn journal(&self) -> PathBuf {
        self.dir.join("journal.json")
    }
    fn journal_tmp(&self) -> PathBuf {
        self.dir.join("journal.tmp")
    }
    pub fn lock_file(&self) -> PathBuf {
        self.dir.join("lock")
    }

    /// Somebody is at work in the folder right now.
    pub fn is_locked(&self) -> bool {
        File::open(self.lock_file())
            .is_ok_and(|f| matches!(f.try_lock(), Err(TryLockError::WouldBlock)))
    }

    /// Hold the folder until the returned file is dropped. Retries: [`Paths::is_locked`]
    /// holds the lock for a blink, too.
    fn lock(&self, m: &impl Machine) -> Option<File> {
        patiently(m, LOCK_PATIENCE_MS, || {
            let file = File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(self.lock_file())?;
            file.try_lock()?;
            Ok(file)
        })
        .map_err(|e| m.log(&format!("cannot lock {}: {e}", self.dir.display())))
        .ok()
    }

    /// The journal, if there is one that makes sense.
    pub fn load_journal(&self) -> Option<Journal> {
        Journal::parse(&fs::read_to_string(self.journal()).ok()?)
    }

    fn save_journal(&self, m: &impl Machine, journal: &Journal) -> io::Result<()> {
        let json = journal.to_json_pretty();
        m.write(&self.journal_tmp(), json.as_bytes())?;
        m.replace(&self.journal_tmp(), &self.journal())
    }

    /// [`Paths::save_journal`] where there is nothing better to do about a failure than to
    /// go on: every phase can also be told from the checksums.
    fn note(&self, m: &impl Machine, journal: &Journal) {
        if let Err(e) = self.save_journal(m, journal) {
            m.log(&format!("cannot write the journal: {e}"));
        }
    }

    /// The version that waits for the next start, if its file is still what was verified.
    pub fn staged(&self, m: &impl Machine, me: &Version) -> Option<Journal> {
        let journal = self.load_journal()?;
        let waits = journal.phase == Phase::Staged
            && me.wants(&journal.to)
            && is_file(m, &self.new_exe(), journal.new_sha256);
        waits.then_some(journal)
    }
}

/// `update.json`, the updater's memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateFile(pub PathBuf);

impl StateFile {
    pub fn load(&self) -> UpdateState {
        UpdateState::from_json_lossy(&fs::read_to_string(&self.0).unwrap_or_default())
    }

    pub fn save(&self, m: &impl Machine, state: &UpdateState) -> io::Result<()> {
        let tmp = self.0.with_extension("json.tmp");
        m.write(&tmp, state.to_json_pretty().as_bytes())?;
        m.replace(&tmp, &self.0)
    }
}

/// Try `f` again and again for up to `ms`.
fn patiently<T>(m: &impl Machine, ms: u32, mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut waited = 0;
    loop {
        match f() {
            Err(_) if waited < ms => {
                m.pause(STEP_MS);
                waited += STEP_MS;
            }
            result => return result,
        }
    }
}

fn digest_of(m: &impl Machine, path: &Path) -> Option<Digest> {
    m.sha256(&fs::read(path).ok()?).ok()
}

fn is_file(m: &impl Machine, path: &Path, digest: Digest) -> bool {
    digest_of(m, path) == Some(digest)
}

/// Write `bytes` and read them back from the disk: what counts is what is there.
fn write_verified(
    m: &impl Machine,
    path: &Path,
    bytes: &[u8],
    digest: Digest,
) -> Result<(), String> {
    m.write(path, bytes)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    if is_file(m, path, digest) {
        Ok(())
    } else {
        Err(format!("{} is not what was written", path.display()))
    }
}

// --------------------------------------------------------------------------- staging ----

/// Why a download was not staged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StageError {
    /// The folder or the disk; the download may be fine.
    Disk(String),
    /// The exe does not start, or is not the version it was published as.
    BadExe(String),
}

/// A download whose checksum is right.
#[derive(Clone, Copy)]
pub struct Download<'a> {
    pub version: &'a Version,
    pub bytes: &'a [u8],
    pub digest: Digest,
    /// What it has to print for `--version`.
    pub says: &'a str,
}

/// Put a download in place for the next start, if it runs and says the right thing. Nothing
/// of a failed attempt is left behind.
pub fn stage(
    m: &impl Machine,
    paths: &Paths,
    me: &Version,
    new: Download<'_>,
    requested: bool,
) -> Result<(), StageError> {
    let disk = |e: io::Error| StageError::Disk(e.to_string());
    m.make_folder(&paths.dir).map_err(disk)?;
    let Some(_lock) = paths.lock(m) else {
        return Err(StageError::Disk("the update folder is busy".to_owned()));
    };
    let candidate = paths.candidate();
    let result = (|| {
        write_verified(m, &candidate, new.bytes, new.digest).map_err(StageError::Disk)?;
        match m.ask_version(&candidate) {
            Ok(line) if line.trim_end() == new.says => {}
            Ok(line) => {
                let line: String = line.chars().take(80).collect();
                return Err(StageError::BadExe(format!("it says {line:?}")));
            }
            Err(e) => return Err(StageError::BadExe(format!("it does not run: {e}"))),
        }
        // An older update may have been waiting. Until the journal is replaced as well, its
        // checksum does not match, and that counts as no update.
        m.replace(&candidate, &paths.new_exe()).map_err(disk)?;
        let journal = Journal::staged(me.clone(), new.version.clone(), new.digest, requested);
        paths.save_journal(m, &journal).map_err(disk)
    })();
    if result.is_err() {
        let _ = m.remove(&candidate);
    }
    result
}

/// The human asked for the update that is already waiting: install it even with automatic
/// updates off.
pub fn request(m: &impl Machine, paths: &Paths, mut journal: Journal) {
    if !journal.requested {
        journal.requested = true;
        paths.note(m, &journal);
    }
}

// --------------------------------------------------------------------------- starting ---

/// How a start goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Booted {
    /// Normally. On trial, [`confirm`] is due once everything works.
    Run { on_trial: bool },
    /// [`hand_over`] and exit.
    HandOver,
    /// Exit: the helper is at work and starts Rocky when it is done.
    Yield,
}

/// How Rocky was started.
pub struct Start<'a> {
    pub me: &'a Version,
    pub auto: bool,
    pub skip: bool,
    /// His arguments, for the next Rocky.
    pub args: Vec<String>,
}

/// Look for a pending update, before any window exists. Costs one attempt to open a file
/// when there is none.
pub fn boot(m: &impl Machine, paths: &Paths, memory: &StateFile, start: Start<'_>) -> Booted {
    const NORMAL: Booted = Booted::Run { on_trial: false };
    let Some(journal) = paths.load_journal() else {
        // A journal that cannot be read, and a helper that waits for it to be deleted:
        // that is a trial, too.
        let on_trial = paths.journal().exists() && paths.is_locked();
        return Booted::Run { on_trial };
    };
    let verdict = on_boot(
        &journal,
        start.me,
        Circumstances {
            auto: start.auto,
            helper_active: paths.is_locked(),
            skip: start.skip,
        },
    );
    if let Some(failed) = verdict.failed {
        m.log(&format!("{failed} did not work here"));
        let mut state = memory.load();
        state.blame(failed);
        if let Err(e) = memory.save(m, &state) {
            // The journal is the only other record of it: leave it for the next start.
            m.log(&format!("cannot write update.json: {e}"));
            return NORMAL;
        }
    }
    if verdict.obsolete {
        let _ = m.remove(&paths.journal());
        return NORMAL;
    }
    match verdict.boot {
        Boot::Run => NORMAL,
        Boot::Trial => Booted::Run { on_trial: true },
        Boot::Yield => Booted::Yield,
        Boot::HandOver => {
            let on_trial = *start.me == journal.to;
            match prepare(m, paths, journal, start.me, start.args) {
                Ok(()) => Booted::HandOver,
                Err(e) => {
                    m.log(&format!("cannot install the update now: {e}"));
                    Booted::Run { on_trial }
                }
            }
        }
    }
}

/// Get everything ready for the helper: itself (`old.exe`), and the journal.
fn prepare(
    m: &impl Machine,
    paths: &Paths,
    mut journal: Journal,
    me: &Version,
    args: Vec<String>,
) -> Result<(), String> {
    if *me == journal.to {
        // The exe is the new version already; `old.exe` is the only copy of the old one.
        if !journal
            .old_sha256
            .is_some_and(|d| is_file(m, &paths.old_exe(), d))
        {
            return Err("the previous version is gone".to_owned());
        }
    } else {
        if !is_file(m, &paths.new_exe(), journal.new_sha256) {
            let _ = m.remove(&paths.journal());
            return Err("the download is damaged".to_owned());
        }
        let exe = fs::read(&paths.exe).map_err(|e| format!("cannot read the exe: {e}"))?;
        let digest = m.sha256(&exe).map_err(|e| e.to_string())?;
        write_verified(m, &paths.old_exe(), &exe, digest)?;
        journal.from = me.clone();
        journal.old_sha256 = Some(digest);
        // Not `enter`: failed attempts add up (`MAX_HANDOVERS`).
        journal.phase = Phase::Swapping;
    }
    journal.handovers += 1;
    journal.args = args;
    paths
        .save_journal(m, &journal)
        .map_err(|e| format!("cannot write the journal: {e}"))
}

/// Install the waiting update now, not at the next start. [`hand_over`] comes next.
pub fn prepare_now(m: &impl Machine, paths: &Paths, me: &Version) -> bool {
    let Some(journal) = paths.staged(m, me) else {
        return false;
    };
    prepare(m, paths, journal, me, Vec::new())
        .map_err(|e| m.log(&format!("cannot install the update now: {e}")))
        .is_ok()
}

/// [`hand_over`] did not work. Is this the new version, then, running without a watcher?
pub fn is_on_trial(paths: &Paths, me: &Version) -> bool {
    paths.load_journal().is_some_and(|j| j.to == *me)
}

/// Start the helper and wait until it holds the folder. Call it without the
/// single-instance mutex: the next Rocky needs that. False: it did not work; go on running.
pub fn hand_over(m: &impl Machine, paths: &Paths) -> bool {
    let mut helper = match m.start(&paths.old_exe(), &[HELPER_FLAG.to_owned()]) {
        Ok(child) => child,
        Err(e) => {
            m.log(&format!("cannot start the helper: {e}"));
            return false;
        }
    };
    let mut waited = 0;
    while waited < HELPER_PATIENCE_MS {
        if let Some(code) = helper.poll() {
            return code == 0;
        }
        if paths.is_locked() {
            return true;
        }
        m.pause(STEP_MS / 5);
        waited += STEP_MS / 5;
    }
    m.log("the helper does not respond");
    helper.kill();
    false
}

// --------------------------------------------------------------------------- helper -----

/// What the helper achieved (for the log and the tests).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finished {
    /// Nothing to do, or nothing that could be done; the exe was left (and started) as is.
    Nothing,
    /// The new version runs and said so.
    Proven,
    /// The new version runs or ran, but did not say so yet. The next start goes on.
    Open,
    /// The old version is back.
    RolledBack,
}

/// The helper process: replace the exe, start it, watch it, put the old one back if it dies.
pub fn finish<M: Machine>(m: &M, paths: &Paths) -> Finished {
    let Some(_lock) = paths.lock(m) else {
        return Finished::Nothing; // another helper is at it
    };
    let Some(journal) = paths.load_journal() else {
        launch(m, paths, &[]);
        return Finished::Nothing;
    };
    let helper = Helper { m, paths, journal };
    match helper.journal.phase {
        Phase::Swapping => helper.swap(),
        Phase::Trial => helper.try_out(),
        Phase::RollingBack => helper.roll_back(),
        Phase::Staged | Phase::RolledBack => helper.leave_it(),
    }
}

/// Start the exe. Nobody waits for it.
fn launch<M: Machine>(m: &M, paths: &Paths, args: &[String]) -> Option<M::Child> {
    m.start(&paths.exe, args)
        .map_err(|e| m.log(&format!("cannot start {}: {e}", paths.exe.display())))
        .ok()
}

/// What became of the new version on trial.
enum Trial {
    Proven,
    Open,
    Died(String),
}

struct Helper<'a, M: Machine> {
    m: &'a M,
    paths: &'a Paths,
    journal: Journal,
}

impl<M: Machine> Helper<'_, M> {
    fn exe_is(&self, digest: Option<Digest>) -> bool {
        digest.is_some() && digest_of(self.m, &self.paths.exe) == digest
    }

    fn swap(mut self) -> Finished {
        let (m, paths) = (self.m, self.paths);
        let new = self.journal.new_sha256;
        if self.exe_is(Some(new)) {
            return self.try_out(); // replaced already, before a crash
        }
        if paths.exe.exists() && !self.exe_is(self.journal.old_sha256) {
            m.log("somebody else replaced the exe; leaving it alone");
            return self.abandon();
        }
        if !is_file(m, &paths.new_exe(), new) {
            m.log("the download is damaged");
            return self.abandon();
        }
        let replaced = patiently(m, SWAP_PATIENCE_MS, || {
            m.replace(&paths.new_exe(), &paths.exe)
        });
        if let Err(e) = replaced {
            m.log(&format!("cannot replace the exe: {e}"));
            self.journal.phase = Phase::Staged; // with its count of attempts
            paths.note(m, &self.journal);
            return self.leave_it();
        }
        m.log(&format!(
            "replaced {} with {}",
            self.journal.from, self.journal.to
        ));
        self.try_out()
    }

    /// Drop the whole business and start whatever is there.
    fn abandon(self) -> Finished {
        let _ = self.m.remove(&self.paths.journal());
        launch(self.m, self.paths, &self.journal.args);
        Finished::Nothing
    }

    /// Start the exe as it is; the update can wait for another start.
    fn leave_it(self) -> Finished {
        let mut args = self.journal.args;
        args.push(SKIP_FLAG.to_owned());
        launch(self.m, self.paths, &args);
        Finished::Nothing
    }

    fn try_out(mut self) -> Finished {
        let (m, paths) = (self.m, self.paths);
        if !self.exe_is(Some(self.journal.new_sha256)) {
            m.log("somebody else replaced the exe; leaving it alone");
            return self.abandon();
        }
        if self.journal.starts >= MAX_STARTS {
            m.log("it never got through its trial");
            return self.roll_back();
        }
        if self.journal.phase != Phase::Trial {
            self.journal.enter(Phase::Trial);
        }
        self.journal.starts += 1;
        paths.note(m, &self.journal);
        let Some(child) = launch(m, paths, &self.journal.args) else {
            return self.roll_back();
        };
        match self.watch(child) {
            Trial::Proven => Finished::Proven,
            Trial::Open => Finished::Open,
            Trial::Died(how) => {
                m.log(&format!("{} {how}", self.journal.to));
                self.roll_back()
            }
        }
    }

    /// Wait until the new version deletes the journal ([`confirm`]), or dies.
    fn watch(&self, mut child: M::Child) -> Trial {
        let mut waited = 0;
        let mut until = TRIAL_MS;
        let mut running = true;
        loop {
            let ended = if running { child.poll() } else { None };
            if matches!(self.paths.journal().try_exists(), Ok(false)) {
                return Trial::Proven;
            }
            match ended {
                Some(0) => {
                    running = false;
                    until = until.min(waited + TRIAL_AFTER_EXIT_MS);
                }
                Some(_) if self.m.shutting_down() => return Trial::Open,
                Some(code) => return Trial::Died(format!("ended with code {code:#x}")),
                None => {}
            }
            if waited >= until {
                if running {
                    child.kill();
                    return Trial::Died("does not respond".to_owned());
                }
                return Trial::Open;
            }
            self.m.pause(STEP_MS);
            waited += STEP_MS;
        }
    }

    fn roll_back(mut self) -> Finished {
        let (m, paths) = (self.m, self.paths);
        if self.is_foreign() {
            m.log("somebody else replaced the exe during the trial; leaving it alone");
            return self.abandon();
        }
        if self.journal.phase != Phase::RollingBack {
            self.journal.enter(Phase::RollingBack);
            paths.note(m, &self.journal);
        }
        if !self.exe_is(self.journal.old_sha256)
            && let Err(e) = self.restore()
        {
            m.log(&format!("cannot put {} back: {e}", self.journal.from));
            return Finished::Open;
        }
        m.log(&format!("back to {}", self.journal.from));
        self.journal.phase = Phase::RolledBack;
        paths.note(m, &self.journal);
        launch(m, paths, &self.journal.args);
        Finished::RolledBack
    }

    /// The exe is a working RockyPet that this update has nothing to do with: the human
    /// ran the installer in the meantime. (Anything that does not work gets replaced.)
    fn is_foreign(&self) -> bool {
        !self.exe_is(Some(self.journal.new_sha256))
            && !self.exe_is(self.journal.old_sha256)
            && self
                .m
                .ask_version(&self.paths.exe)
                .is_ok_and(|line| line.starts_with(&version_line("")))
    }

    fn restore(&self) -> Result<(), String> {
        let (m, paths) = (self.m, self.paths);
        let digest = self.journal.old_sha256.ok_or("no checksum of it")?;
        let old = fs::read(paths.old_exe()).map_err(|e| e.to_string())?;
        if m.sha256(&old).ok() != Some(digest) {
            return Err("the copy of it is damaged".to_owned());
        }
        // All of it again and again: there is no Rocky until this works.
        patiently(m, RESTORE_PATIENCE_MS, || {
            write_verified(m, &paths.restore(), &old, digest).map_err(io::Error::other)?;
            m.replace(&paths.restore(), &paths.exe)
        })
        .map_err(|e| e.to_string())
    }
}

// --------------------------------------------------------------------------- settling ---

/// The new version works: the update is done. Deleting the journal is all it takes, and
/// what the helper is waiting for.
pub fn confirm(m: &impl Machine, paths: &Paths) -> bool {
    patiently(m, 1_000, || m.remove(&paths.journal()))
        .map_err(|e| m.log(&format!("cannot delete the journal: {e}")))
        .is_ok()
}

/// Delete everything in the folder that no journal needs any more, and the folder itself
/// when that was all. Waits for a helper that is just ending.
pub fn tidy(m: &impl Machine, paths: &Paths) {
    if !paths.dir.is_dir() {
        return;
    }
    let keep_new = match paths.load_journal() {
        None => false,
        Some(j) if j.phase == Phase::Staged => true,
        Some(_) => return, // a helper's business
    };
    let Some(lock) = paths.lock(m) else {
        return;
    };
    let mut garbage = vec![
        paths.candidate(),
        paths.old_exe(),
        paths.restore(),
        paths.journal_tmp(),
    ];
    if !keep_new {
        garbage.extend([paths.new_exe(), paths.journal()]);
    }
    for path in garbage {
        // The helper's own exe can be deleted once its process is gone.
        if let Err(e) = patiently(m, 2_000, || m.remove(&path)) {
            m.log(&format!("cannot delete {}: {e}", path.display()));
        }
    }
    drop(lock);
    if !keep_new {
        let _ = m.remove(&paths.lock_file());
        let _ = m.remove_folder(&paths.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helper_finds_the_exe_and_nothing_else() {
        let exe = Path::new("/apps/Rocky Pet/RockyPet.exe");
        let paths = Paths::of(exe);
        assert_eq!(paths.dir, Path::new("/apps/Rocky Pet/RockyPet.exe.update"));
        assert_eq!(Paths::of_helper(&paths.old_exe()), Some(paths.clone()));
        for other in [
            paths.exe.clone(),
            paths.new_exe(),
            paths.candidate(),
            PathBuf::from("/apps/old.exe"),
            PathBuf::from("/apps/.update/old.exe"),
            PathBuf::from("old.exe"),
        ] {
            assert_eq!(Paths::of_helper(&other), None, "{other:?}");
        }
        // A renamed portable copy keeps its name.
        let mine = Paths::of(Path::new("/usb/my rocky.exe"));
        assert_eq!(Paths::of_helper(&mine.old_exe()).unwrap().exe, mine.exe);
    }
}
