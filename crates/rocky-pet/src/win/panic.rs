//! The panic hook: every panic is appended, timestamped, to `%APPDATA%\RockyPet\crash.log`
//! (and to the debugger) before the release build's `panic = "abort"` ends the process.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use crate::crashlog;
use crate::selftest_core::EXIT_CORE_STUB;

static CRASH_LOG: OnceLock<PathBuf> = OnceLock::new();
static PROBE_MODE: AtomicBool = AtomicBool::new(false);

/// Install the hook. In `--selftest-probe` mode a Phase 0 `todo!()` stub of rocky-core
/// exits with [`EXIT_CORE_STUB`] so the selftest can report it as skipped; everything
/// else is logged and then aborts as usual.
pub fn install(crash_log: PathBuf, probe_mode: bool) {
    let _ = CRASH_LOG.set(crash_log);
    PROBE_MODE.store(probe_mode, Ordering::Relaxed);
    std::panic::set_hook(Box::new(|info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("<non-string panic payload>");
        let location = info
            .location()
            .map_or_else(|| "<unknown>".to_owned(), ToString::to_string);
        let thread = std::thread::current();
        let secs = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let backtrace = std::backtrace::Backtrace::capture().to_string();
        let entry = crashlog::entry(
            secs,
            crate::release::VERSION,
            thread.name().unwrap_or("<unnamed>"),
            &location,
            message,
            &backtrace,
        );
        if let Some(path) = CRASH_LOG.get() {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = f.write_all(entry.as_bytes());
            }
        }
        super::util::debug_log(entry.trim_end());
        eprint!("{entry}");
        if PROBE_MODE.load(Ordering::Relaxed) && crashlog::is_core_stub(message) {
            std::process::exit(EXIT_CORE_STUB);
        }
    }));
}
