//! Everything the updater does to the PC. `win::update` implements it with Win32; the tests
//! with a PC that loses power at the worst moments (`sim`).

use std::io;
use std::path::Path;

use rocky_core::update::Digest;

pub trait Machine {
    type Child: Child;

    fn sha256(&self, bytes: &[u8]) -> io::Result<Digest>;

    /// Create the (hidden) folder unless it is there.
    fn make_folder(&self, dir: &Path) -> io::Result<()>;
    /// Create or overwrite a file; on success its contents are on the disk, not in a cache.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// Move `from` over `to` in one step: whatever happens, `to` is the one or the other.
    /// Fails while `to` is a running exe.
    fn replace(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Delete a file. No file there is a success.
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Delete the folder if it is empty.
    fn remove_folder(&self, dir: &Path) -> io::Result<()>;
    /// May this user replace `exe` and work in `dir` next to it?
    fn may_replace(&self, exe: &Path, dir: &Path) -> bool;

    /// Start `exe` in its own folder, without a trace on screen.
    fn start(&self, exe: &Path, args: &[String]) -> io::Result<Self::Child>;
    /// Run `exe --version` and return what it prints. Bounded in time.
    fn ask_version(&self, exe: &Path) -> io::Result<String>;

    fn pause(&self, ms: u32);
    /// Windows is going down and takes every process with it.
    fn shutting_down(&self) -> bool;
    /// A line for `update.log`.
    fn log(&self, text: &str);
}

/// A started process.
pub trait Child {
    /// Its exit code, once it has ended.
    fn poll(&mut self) -> Option<u32>;
    fn kill(&mut self);
}
