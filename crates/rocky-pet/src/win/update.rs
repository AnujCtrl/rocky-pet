//! The updater's Windows side: [`Pc`] does what `update::flow` asks for with Win32 calls,
//! [`Updater`] hangs the whole thing into the [`App`], and [`begin`] / [`Updater::end`] are
//! the two moments at which an update is installed, before the first and after the last
//! window.
//!
//! Nothing here runs on the UI thread for longer than a lock-free look at a channel: the
//! worker thread does the waiting and reports back with `WM_APP_UPDATE`. (That message is
//! only a nudge. `App::on_poll` looks at the channel as well, so a lost one costs a second.)

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

use rocky_core::update::{Digest, Source, UpdateState, Version};
use rocky_core::{Input, Settings, UpdateNews};
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_HIDDEN, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW, SetFileAttributesW,
};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, PostMessageW, SM_SHUTTINGDOWN, SW_SHOWNORMAL,
};
use windows_sys::core::{PCWSTR, w};

use super::app::App;
use super::http::WinHttp;
use super::process::{self, Process};
use super::single_instance::{self, Instance, InstanceGuard};
use super::util::{debug_log, exe_path, from_wide, wide};
use super::windows::WM_APP_UPDATE;
use crate::cli::Opts;
use crate::crashlog::utc_timestamp;
use crate::persist::DataPaths;
use crate::release;
use crate::timing::unix_ms;
use crate::update::agent::{Act, Agent, Done, Job, JobResult, Offer, SETTLED_AT_EXIT_MS};
use crate::update::fetch::{Checker, Found, Trouble};
use crate::update::flow::{self, Booted, Paths, SKIP_FLAG, Start, StateFile};
use crate::update::machine::{Child, Machine};

/// `exe --version` takes a blink; a virus scanner may want to look at a new file first.
const ASK_PATIENCE_MS: u32 = 20_000;
/// `update.log` starts over at this size.
const LOG_LIMIT: u64 = 64 * 1024;

/// Must equal `AppId` in `installer/RockyPet.iss` (plus Inno Setup's `_is1`).
const UNINSTALL_KEY: PCWSTR = w!(
    "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{E9F02025-675F-4E78-A628-B35EC756285A}_is1"
);

fn now_s() -> u64 {
    unix_ms(SystemTime::now()) / 1000
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

// -------------------------------------------------------------------------- this PC ------

/// This PC, for `update::flow`.
#[derive(Clone, Debug)]
pub struct Pc {
    log: PathBuf,
}

impl Pc {
    pub fn new(log: PathBuf) -> Self {
        Self { log }
    }
}

impl Machine for Pc {
    type Child = Process;

    fn sha256(&self, bytes: &[u8]) -> io::Result<Digest> {
        let mut out = [0u8; 32];
        let len = u32::try_from(bytes.len()).map_err(|_| io::ErrorKind::FileTooLarge)?;
        // SAFETY: both buffers are valid for the given lengths; the algorithm is a
        // pseudo-handle (Windows 10).
        let status = unsafe {
            BCryptHash(
                BCRYPT_SHA256_ALG_HANDLE,
                null(),
                0,
                bytes.as_ptr(),
                len,
                out.as_mut_ptr(),
                out.len() as u32,
            )
        };
        if status < 0 {
            return Err(io::Error::other(format!("BCryptHash: {status:#x}")));
        }
        Ok(Digest(out))
    }

    fn make_folder(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let name = wide_path(dir);
        // SAFETY: a NUL-terminated path. Hidden is a courtesy; visible is fine, too.
        unsafe { SetFileAttributesW(name.as_ptr(), FILE_ATTRIBUTE_HIDDEN) };
        Ok(())
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut file = File::create(path)?;
        file.write_all(bytes)?;
        file.sync_all()
    }

    fn replace(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (wide_path(from), wide_path(to));
        // SAFETY: NUL-terminated paths. On one NTFS volume this is a single metadata
        // transaction: after a power cut, `to` is the old file or the new one.
        let ok = unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn remove_folder(&self, dir: &Path) -> io::Result<()> {
        fs::remove_dir(dir)
    }

    fn may_replace(&self, exe: &Path, dir: &Path) -> bool {
        // Opening with DELETE access is what replacing a file takes, and works on a running
        // exe; nothing happens to it.
        let mine = fs::metadata(exe).is_ok_and(|m| !m.permissions().readonly())
            && OpenOptions::new()
                .access_mode(DELETE)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
                .open(exe)
                .is_ok();
        if !mine || self.make_folder(dir).is_err() {
            return false;
        }
        let probe = dir.join("probe");
        let writable = self.write(&probe, b"?").is_ok();
        let _ = self.remove(&probe);
        if !writable {
            let _ = self.remove_folder(dir);
        }
        writable
    }

    fn start(&self, exe: &Path, args: &[String]) -> io::Result<Process> {
        process::start(exe, args, None)
    }

    fn ask_version(&self, exe: &Path) -> io::Result<String> {
        let (reader, writer) = io::pipe()?;
        let mut child = process::start(exe, &["--version".to_owned()], Some(&writer))?;
        drop(writer);
        // One line fits into the pipe, so the exe never waits for a reader.
        let Some(code) = child.wait(ASK_PATIENCE_MS) else {
            child.kill();
            return Err(io::ErrorKind::TimedOut.into());
        };
        if code != 0 {
            return Err(io::Error::other(format!("exit code {code:#x}")));
        }
        let mut text = String::new();
        reader.take(1024).read_to_string(&mut text)?;
        Ok(text)
    }

    fn pause(&self, ms: u32) {
        std::thread::sleep(Duration::from_millis(u64::from(ms)));
    }

    fn shutting_down(&self) -> bool {
        // SAFETY: a plain query.
        unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
    }

    fn log(&self, text: &str) {
        debug_log(&format!("update: {text}"));
        if fs::metadata(&self.log).is_ok_and(|m| m.len() > LOG_LIMIT) {
            let _ = fs::remove_file(&self.log);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.log) {
            let time = utc_timestamp(now_s());
            let _ = writeln!(f, "[{time}] {} {text}", release::VERSION);
        }
    }
}

// ------------------------------------------------------------------- start and end -------

/// Everything an update needs to know about this Rocky.
#[derive(Clone, Debug)]
struct Context {
    pc: Pc,
    me: Version,
    paths: Paths,
    memory: StateFile,
    /// Rocky ran on this PC before: what `state.json` said at the start.
    ran_before: bool,
}

/// The updater inside the [`App`]. The default one does nothing: developer builds and the
/// selftest's sessions never ask GitHub and never touch the exe.
#[derive(Default)]
pub struct Updater {
    live: Option<Live>,
    /// Waiting for the app to be free.
    acts: Vec<Act>,
}

struct Live {
    ctx: Context,
    agent: Agent,
    started: Instant,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    cancel: Arc<AtomicBool>,
    restart: bool,
}

/// Before any window exists: install a waiting update, or find out that this is one. `None`:
/// exit now, the helper starts the next Rocky.
pub fn begin(
    opts: &Opts,
    data: &DataPaths,
    instance: &mut Option<InstanceGuard>,
) -> Option<Updater> {
    let (Some(me), Some(exe)) = (release::identity(), exe_path()) else {
        return Some(Updater::default());
    };
    let _ = fs::create_dir_all(&data.dir);
    let read = |path: &Path| fs::read_to_string(path).unwrap_or_default();
    let ctx = Context {
        pc: Pc::new(data.dir.join("update.log")),
        paths: Paths::of(&exe),
        memory: StateFile(data.dir.join("update.json")),
        ran_before: data.state.exists(),
        me,
    };
    let start = Start {
        me: &ctx.me,
        auto: Settings::from_json_lossy(&read(&data.settings)).auto_update,
        skip: opts.skip_update,
        args: Vec::from_iter(opts.autostart.then(|| "--autostart".to_owned())),
    };
    let on_trial = match flow::boot(&ctx.pc, &ctx.paths, &ctx.memory, start) {
        Booted::Run { on_trial } => on_trial,
        Booted::Yield => return None,
        Booted::HandOver => {
            *instance = None; // the next Rocky needs the mutex
            if flow::hand_over(&ctx.pc, &ctx.paths) {
                return None;
            }
            match single_instance::acquire() {
                Instance::First(guard) => *instance = Some(guard),
                Instance::AlreadyRunning => return None,
                Instance::Unknown(_) => {}
            }
            flow::is_on_trial(&ctx.paths, &ctx.me)
        }
    };
    let (tx, rx) = mpsc::channel();
    let agent = Agent::new(
        ctx.me.clone(),
        release::source(),
        ctx.memory.load(),
        on_trial,
    );
    Some(Updater {
        live: Some(Live {
            ctx,
            agent,
            started: Instant::now(),
            tx,
            rx,
            cancel: Arc::default(),
            restart: false,
        }),
        acts: Vec::new(),
    })
}

impl Updater {
    /// What the menu offers.
    pub fn offer(&self) -> Option<&Offer> {
        self.live.as_ref()?.agent.offer()
    }

    /// After the last window is gone: install the update if the human asked for it.
    ///
    /// A check that is still running just dies with the process; like after a power cut,
    /// the next run cleans up.
    pub fn end(self, instance: &mut Option<InstanceGuard>) {
        let Some(live) = self.live else {
            return;
        };
        live.cancel.store(true, Ordering::Relaxed);
        let ctx = &live.ctx;
        if live.agent.is_on_trial() && live.up_ms() >= SETTLED_AT_EXIT_MS {
            flow::confirm(&ctx.pc, &ctx.paths);
        }
        if live.restart {
            let ready = flow::prepare_now(&ctx.pc, &ctx.paths, &ctx.me);
            *instance = None; // the next Rocky needs the mutex
            if !ready || !flow::hand_over(&ctx.pc, &ctx.paths) {
                // The human clicked "restarts Rocky": so at least that.
                let args = [SKIP_FLAG.to_owned()];
                if let Err(e) = ctx.pc.start(&ctx.paths.exe, &args) {
                    ctx.pc.log(&format!("cannot start Rocky again: {e}"));
                }
            }
        }
    }
}

/// The helper process (`--finish-update`), started as `RockyPet.exe.update\old.exe`.
pub fn run_helper(data: &DataPaths) -> i32 {
    let pc = Pc::new(data.dir.join("update.log"));
    let Some(paths) = exe_path().and_then(|me| Paths::of_helper(&me)) else {
        pc.log("--finish-update is for the updater's helper only");
        return 1;
    };
    let finished = flow::finish(&pc, &paths);
    pc.log(&format!("helper: {finished:?}"));
    0
}

// --------------------------------------------------------------------- while he runs -----

impl Live {
    fn up_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn spawn(&self, job: Job, app: HWND) {
        let (ctx, tx, cancel) = (self.ctx.clone(), self.tx.clone(), self.cancel.clone());
        let app = app as isize;
        let work = move || {
            let _ = tx.send(ctx.run(job, &cancel));
            nudge(app as HWND);
        };
        let thread = std::thread::Builder::new().name("update".to_owned());
        if let Err(e) = thread.spawn(work) {
            self.ctx.pc.log(&format!("no worker thread: {e}"));
        }
    }
}

fn nudge(app: HWND) {
    // SAFETY: a message without pointers; a window that is gone makes it fail harmlessly.
    unsafe { PostMessageW(app, WM_APP_UPDATE, 0, 0) };
}

impl Context {
    /// The worker thread.
    fn run(&self, job: Job, cancel: &Arc<AtomicBool>) -> Done {
        let mut state = self.memory.load();
        let before = state.clone();
        let result = match job {
            Job::Settle { on_trial } => {
                if on_trial && flow::confirm(&self.pc, &self.paths) {
                    self.pc.log(&format!("{} works", self.me));
                }
                flow::tidy(&self.pc, &self.paths);
                sync_installed_version(&self.paths.exe, &self.me);
                JobResult::Settled {
                    news: state.woke_up_as(&self.me, self.ran_before),
                    waiting: self.paths.staged(&self.pc, &self.me).map(|j| j.to),
                }
            }
            Job::Check { manual } => {
                let result = self.check(manual, &mut state, cancel);
                state.checked(now_s(), result.is_ok());
                JobResult::Checked(result)
            }
        };
        if state != before
            && let Err(e) = self.memory.save(&self.pc, &state)
        {
            self.pc.log(&format!("cannot write update.json: {e}"));
        }
        Done { state, result }
    }

    fn check(
        &self,
        manual: bool,
        state: &mut UpdateState,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Found, Trouble> {
        let agent = format!("RockyPet/{}", self.me);
        let net = WinHttp::open(&agent, cancel.clone()).map_err(Trouble::Unreachable)?;
        Checker {
            m: &self.pc,
            net: &net,
            source: release::source(),
            paths: &self.paths,
            me: &self.me,
            cancel,
        }
        .check(manual, state)
    }
}

impl App {
    /// Once a second, from `on_poll`.
    pub(super) fn poll_updates(&mut self) {
        let auto = self.settings.auto_update;
        if let Some(live) = &mut self.updater.live {
            let act = live.agent.poll(live.up_ms(), now_s(), auto);
            self.updater.acts.extend(act);
        }
        self.on_update_message();
    }

    /// `WM_APP_UPDATE`: something is waiting in the channel or in `acts`.
    pub(super) fn on_update_message(&mut self) {
        if let Some(live) = &mut self.updater.live {
            while let Ok(done) = live.rx.try_recv() {
                self.updater.acts.extend(live.agent.done(done));
            }
        }
        for act in std::mem::take(&mut self.updater.acts) {
            match act {
                Act::Tell(news) => self.feed(Input::UpdateNews(news)),
                Act::OpenPage(version) => open_page(&version),
                Act::Start(job) => {
                    if let Some(live) = &self.updater.live {
                        live.spawn(job, self.ctl);
                    }
                }
                Act::Restart => {
                    if let Some(live) = &mut self.updater.live {
                        live.restart = true;
                    }
                    self.feed(Input::QuitRequested);
                }
            }
        }
    }

    /// `Output::CheckForUpdates`. The act waits for its own message: the outputs after this
    /// one (Rocky's "one moment") come first.
    pub(super) fn check_for_updates(&mut self) {
        let act = match &mut self.updater.live {
            Some(live) => live.agent.ask(),
            None => Some(Act::Tell(UpdateNews::HomeBuilt)),
        };
        self.updater.acts.extend(act);
        nudge(self.ctl);
    }

    /// `Output::InstallUpdate`.
    pub(super) fn install_update(&mut self) {
        if let Some(live) = &mut self.updater.live {
            self.updater.acts.extend(live.agent.install());
            nudge(self.ctl);
        }
    }
}

/// Open the release's page in the browser. On a thread of its own: the shell may take a
/// while to find one.
fn open_page(version: &Version) {
    let url = wide(&Source::release_page(&version.tag()));
    let _ = std::thread::Builder::new().spawn(move || {
        // SAFETY: balanced COM initialisation on this thread; a sized struct whose strings
        // outlive the call. NOASYNC: this thread ends right after it.
        unsafe {
            let com = CoInitializeEx(
                null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            );
            let mut info = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
                lpVerb: w!("open"),
                lpFile: url.as_ptr(),
                nShow: SW_SHOWNORMAL,
                ..Default::default()
            };
            ShellExecuteExW(&mut info);
            if com >= 0 {
                CoUninitialize();
            }
        }
    });
}

// ------------------------------------------------------------------ installed copies -----

fn uninstall_value(name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut bytes = size_of_val(&buf) as u32;
    // SAFETY: static names; `buf` is writable for `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            UNINSTALL_KEY,
            name,
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    (status == ERROR_SUCCESS).then(|| from_wide(&buf))
}

/// Was this very exe installed by `installer/RockyPet.iss`? A portable copy next to an
/// installed one is not the installed one.
fn is_installed_copy(exe: &Path) -> bool {
    let trim = |s: &str| s.trim_end_matches('\\').to_lowercase();
    let folder = exe.parent().map(|p| trim(&p.to_string_lossy()));
    let installed = uninstall_value(w!("Inno Setup: App Path"))
        .or_else(|| uninstall_value(w!("InstallLocation")));
    folder.is_some() && installed.map(|p| trim(&p)) == folder
}

/// Keep "Installed apps" and winget honest: they read the version from the uninstall key,
/// which only Setup writes otherwise.
fn sync_installed_version(exe: &Path, me: &Version) {
    const VALUE: PCWSTR = w!("DisplayVersion");
    let me = me.to_string();
    if !is_installed_copy(exe) || uninstall_value(VALUE).is_none_or(|v| v == me) {
        return;
    }
    let data = wide(&me);
    // SAFETY: static names; `data` outlives the call.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            UNINSTALL_KEY,
            VALUE,
            REG_SZ,
            data.as_ptr().cast(),
            size_of_val(data.as_slice()) as u32,
        )
    };
}
