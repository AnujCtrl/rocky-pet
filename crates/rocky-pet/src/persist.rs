//! `settings.json` / `state.json` on disk: atomic writes, debounced saves and the one-time
//! migration from the Python app's `%USERPROFILE%\.rocky-pet\settings.json`.
//! Platform-neutral (plain `std::fs`), so all of it is unit-tested on Linux; `win::paths`
//! only decides *where* the files live.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rocky_core::{PersistedState, Settings};

/// File names inside the data directory (`%APPDATA%\RockyPet`).
pub const SETTINGS_FILE: &str = "settings.json";
pub const STATE_FILE: &str = "state.json";
pub const CRASH_LOG_FILE: &str = "crash.log";

/// How long a queued save waits for more changes before it is written.
pub const SAVE_DEBOUNCE: Duration = Duration::from_millis(1500);

/// Write `contents` to `path` atomically: a sibling temp file is written and flushed to
/// disk, then renamed over `path` (`MoveFileExW(MOVEFILE_REPLACE_EXISTING)` on Windows).
/// A crash or power cut leaves either the old file or the new one, never half of one.
pub fn atomic_write(path: &Path, contents: &str) -> io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(contents.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Where the shell keeps its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataPaths {
    pub dir: PathBuf,
    pub settings: PathBuf,
    pub state: PathBuf,
    pub crash_log: PathBuf,
    /// The Python app's settings file (`%USERPROFILE%\.rocky-pet\settings.json`).
    pub legacy_settings: Option<PathBuf>,
}

impl DataPaths {
    pub fn in_dir(dir: impl Into<PathBuf>, legacy_settings: Option<PathBuf>) -> Self {
        let dir = dir.into();
        Self {
            settings: dir.join(SETTINGS_FILE),
            state: dir.join(STATE_FILE),
            crash_log: dir.join(CRASH_LOG_FILE),
            dir,
            legacy_settings,
        }
    }
}

/// What [`load`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub settings: Settings,
    pub state: PersistedState,
    /// The legacy Python settings were imported (and written to the new location).
    pub migrated: bool,
}

/// Load `settings.json` and `state.json` (defaults when missing or corrupt). On the first
/// run of the native app, import the Python app's legacy settings once: they are copied
/// into the new files, the legacy file itself is left untouched.
pub fn load(paths: &DataPaths) -> Loaded {
    let settings_json = fs::read_to_string(&paths.settings).ok();
    let state_json = fs::read_to_string(&paths.state).ok();
    let legacy = match (&settings_json, &paths.legacy_settings) {
        (None, Some(legacy)) => fs::read_to_string(legacy).ok(),
        _ => None,
    };

    let mut settings = settings_json
        .as_deref()
        .map(Settings::from_json_lossy)
        .unwrap_or_default();
    let mut state = state_json
        .as_deref()
        .map(PersistedState::from_json_lossy)
        .unwrap_or_default();

    let migrated = match legacy {
        Some(json) => {
            let (s, st) = migrate_legacy(&json);
            settings = s;
            if state_json.is_none() {
                state = st;
                let _ = atomic_write(&paths.state, &state.to_json_pretty());
            }
            let _ = atomic_write(&paths.settings, &settings.to_json_pretty());
            true
        }
        None => false,
    };
    Loaded {
        settings,
        state,
        migrated,
    }
}

/// Convert the Python app's settings file. It holds `hotkey`, `volume`,
/// `interaction_interval` (seconds) and `first_run`; the first two keep their names,
/// `interaction_interval` becomes `interaction_interval_s`, and `first_run` moves to
/// `state.json`. Anything unreadable falls back to the defaults.
pub fn migrate_legacy(json: &str) -> (Settings, PersistedState) {
    let renamed = rename_json_key(json, "interaction_interval", "interaction_interval_s");
    (
        Settings::from_json_lossy(&renamed),
        PersistedState::from_json_lossy(json),
    )
}

/// Rename every object key `"from"` to `"to"` (a key is a quoted string followed by
/// optional whitespace and a colon), leaving string values alone.
fn rename_json_key(json: &str, from: &str, to: &str) -> String {
    let needle = format!("\"{from}\"");
    let mut out = String::with_capacity(json.len() + 8);
    let mut rest = json;
    while let Some(i) = rest.find(&needle) {
        let after = &rest[i + needle.len()..];
        out.push_str(&rest[..i]);
        if after.trim_start().starts_with(':') {
            out.push('"');
            out.push_str(to);
            out.push('"');
        } else {
            out.push_str(&needle);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Debounced, atomic persistence of the core's `SaveSettings` / `SaveState` requests.
#[derive(Debug)]
pub struct Store {
    paths: DataPaths,
    pending_settings: Option<Settings>,
    pending_state: Option<PersistedState>,
    since: Option<Instant>,
    /// The last write error, for diagnostics (cleared by the next successful flush).
    pub last_error: Option<String>,
}

impl Store {
    pub fn new(paths: DataPaths) -> Self {
        Self {
            paths,
            pending_settings: None,
            pending_state: None,
            since: None,
            last_error: None,
        }
    }

    pub fn queue_settings(&mut self, settings: Settings, now: Instant) {
        self.pending_settings = Some(settings);
        self.since.get_or_insert(now);
    }

    pub fn queue_state(&mut self, state: PersistedState, now: Instant) {
        self.pending_state = Some(state);
        self.since.get_or_insert(now);
    }

    #[cfg(test)]
    pub fn is_dirty(&self) -> bool {
        self.pending_settings.is_some() || self.pending_state.is_some()
    }

    /// Flush when the oldest queued change has waited [`SAVE_DEBOUNCE`].
    pub fn flush_if_due(&mut self, now: Instant) -> bool {
        match self.since {
            Some(t) if now.saturating_duration_since(t) >= SAVE_DEBOUNCE => {
                self.flush();
                true
            }
            _ => false,
        }
    }

    /// Write everything queued now. Returns the number of files written.
    pub fn flush(&mut self) -> usize {
        let mut written = 0;
        let mut error = None;
        if let Some(s) = self.pending_settings.take() {
            match atomic_write(&self.paths.settings, &s.to_json_pretty()) {
                Ok(()) => written += 1,
                Err(e) => error = Some(format!("{}: {e}", self.paths.settings.display())),
            }
        }
        if let Some(s) = self.pending_state.take() {
            match atomic_write(&self.paths.state, &s.to_json_pretty()) {
                Ok(()) => written += 1,
                Err(e) => error = Some(format!("{}: {e}", self.paths.state.display())),
            }
        }
        self.since = None;
        self.last_error = error;
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh scratch directory under the system temp dir, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "rockypet-test-{tag}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn atomic_write_creates_dirs_replaces_and_leaves_no_temp() {
        let t = TempDir::new("atomic");
        let path = t.0.join("nested").join("settings.json");
        atomic_write(&path, "one").unwrap();
        atomic_write(&path, "two").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        let names: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, ["settings.json"]);
    }

    #[test]
    fn atomic_write_reports_errors_and_cleans_up() {
        let t = TempDir::new("atomic-err");
        // The target is a directory: the rename must fail, and the temp file must go.
        let path = t.0.join("occupied");
        fs::create_dir_all(path.join("child")).unwrap();
        assert!(atomic_write(&path, "x").is_err());
        assert!(!t.0.join("occupied.tmp").exists());
    }

    #[test]
    fn load_defaults_when_nothing_exists() {
        let t = TempDir::new("empty");
        let paths = DataPaths::in_dir(&t.0, Some(t.0.join("missing-legacy.json")));
        let loaded = load(&paths);
        assert_eq!(loaded.settings, Settings::default());
        assert_eq!(loaded.state, PersistedState::default());
        assert!(!loaded.migrated);
        assert!(!paths.settings.exists(), "nothing is written until asked");
    }

    #[test]
    fn load_reads_existing_files_lossily() {
        let t = TempDir::new("existing");
        let paths = DataPaths::in_dir(&t.0, None);
        fs::write(&paths.settings, r#"{"volume": 0.25, "free_roam": "nope"}"#).unwrap();
        fs::write(&paths.state, "garbage").unwrap();
        let loaded = load(&paths);
        assert_eq!(loaded.settings.volume, 0.25);
        assert!(!loaded.settings.free_roam);
        assert_eq!(loaded.state, PersistedState::default());
    }

    #[test]
    fn legacy_python_settings_are_migrated_once() {
        let t = TempDir::new("legacy");
        let legacy_dir = t.0.join(".rocky-pet");
        fs::create_dir_all(&legacy_dir).unwrap();
        let legacy = legacy_dir.join("settings.json");
        // Exactly what Python's json.dump(indent=2) wrote.
        let legacy_json = "{\n  \"hotkey\": \"Ctrl+Alt+P\",\n  \"volume\": 0.4,\n  \
                           \"first_run\": false,\n  \"interaction_interval\": 300\n}";
        fs::write(&legacy, legacy_json).unwrap();
        let paths = DataPaths::in_dir(t.0.join("RockyPet"), Some(legacy.clone()));

        let first = load(&paths);
        assert!(first.migrated);
        assert_eq!(first.settings.hotkey, "Ctrl+Alt+P");
        assert_eq!(first.settings.volume, 0.4);
        assert_eq!(first.settings.interaction_interval_s, 300);
        assert!(!first.state.first_run);
        assert!(paths.settings.exists() && paths.state.exists());
        assert_eq!(
            fs::read_to_string(&legacy).unwrap(),
            legacy_json,
            "legacy untouched"
        );

        // Second start: the new files win, no second migration.
        let second = load(&paths);
        assert!(!second.migrated);
        assert_eq!(second.settings, first.settings);
        assert_eq!(second.state, first.state);
    }

    #[test]
    fn migration_keeps_an_existing_native_state() {
        let t = TempDir::new("legacy-state");
        let legacy = t.0.join("legacy.json");
        fs::write(&legacy, r#"{"first_run": false}"#).unwrap();
        let paths = DataPaths::in_dir(t.0.join("new"), Some(legacy));
        let mut st = PersistedState::default();
        st.bond.points = 9;
        atomic_write(&paths.state, &st.to_json_pretty()).unwrap();
        let loaded = load(&paths);
        assert!(loaded.migrated);
        assert_eq!(loaded.state.bond.points, 9);
        assert!(
            loaded.state.first_run,
            "state.json wins over the legacy flag"
        );
    }

    #[test]
    fn migrate_legacy_handles_garbage_and_clamps() {
        let (s, st) = migrate_legacy("not json");
        assert_eq!(s, Settings::default());
        assert_eq!(st, PersistedState::default());
        let (s, _) = migrate_legacy(r#"{"interaction_interval": 5, "volume": 7}"#);
        assert_eq!(s.interaction_interval_s, Settings::INTERACTION_INTERVAL_S.0);
        assert_eq!(s.volume, 1.0);
    }

    #[test]
    fn rename_key_only_touches_keys() {
        assert_eq!(
            rename_json_key(r#"{"a" : 1, "b": "a", "aa": 2}"#, "a", "z"),
            r#"{"z" : 1, "b": "a", "aa": 2}"#
        );
        assert_eq!(rename_json_key("", "a", "z"), "");
        assert_eq!(rename_json_key(r#""a""#, "a", "z"), r#""a""#);
    }

    #[test]
    fn store_debounces_and_flushes() {
        let t = TempDir::new("store");
        let paths = DataPaths::in_dir(&t.0, None);
        let mut store = Store::new(paths.clone());
        let t0 = Instant::now();
        assert!(!store.is_dirty());
        assert!(!store.flush_if_due(t0 + SAVE_DEBOUNCE * 3));

        let s = Settings {
            volume: 0.5,
            ..Default::default()
        };
        store.queue_settings(s.clone(), t0);
        store.queue_state(PersistedState::default(), t0 + Duration::from_millis(500));
        assert!(store.is_dirty());
        assert!(!store.flush_if_due(t0 + Duration::from_millis(1000)));
        assert!(!paths.settings.exists());
        assert!(store.flush_if_due(t0 + SAVE_DEBOUNCE));
        assert!(!store.is_dirty());
        assert_eq!(
            Settings::from_json_lossy(&fs::read_to_string(&paths.settings).unwrap()),
            s
        );
        assert!(paths.state.exists());
        assert_eq!(store.last_error, None);

        store.queue_state(PersistedState::default(), t0);
        assert_eq!(store.flush(), 1);
        assert_eq!(store.flush(), 0);
    }

    #[test]
    fn data_paths_layout() {
        let p = DataPaths::in_dir("/x/RockyPet", None);
        assert_eq!(p.settings, Path::new("/x/RockyPet/settings.json"));
        assert_eq!(p.state, Path::new("/x/RockyPet/state.json"));
        assert_eq!(p.crash_log, Path::new("/x/RockyPet/crash.log"));
    }
}
