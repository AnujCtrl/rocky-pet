//! Self-update, the platform-neutral half of the shell's side. What a release is, which one
//! is newer and what a starting Rocky does about a pending update is decided in
//! `rocky_core::update`; this is the work on files and processes.
//!
//! | Module | What |
//! |---|---|
//! | [`machine`] | `Machine`: everything the updater does to the PC, so tests can pull the plug |
//! | [`flow`] | the files beside the exe, and their way from download to proven version |
//! | [`fetch`] | asking GitHub, downloading, verifying |
//! | [`agent`] | when to do what, and what to tell the human (UI thread, never blocks) |
//!
//! `win::update` connects it to Windows and to the app.
//!
//! # Threads and processes
//! The UI thread only asks [`agent::Agent`] what is due and starts a worker thread for it.
//! The exe is replaced by a helper process, a copy of the old version, while no Rocky runs
//! (see `rocky_core::update::journal`).
//!
//! # Files
//! `RockyPet.exe.update\` next to the exe (hidden, gone when nothing is pending): on the
//! same volume, so moving a file over the exe is one atomic rename.
//!
//! | File | What |
//! |---|---|
//! | `candidate.exe` | a download on probation; never used by anything but its own check |
//! | `new.exe` | the verified new version |
//! | `old.exe` | the version it replaces, and the helper |
//! | `restore.exe` | `old.exe` on its way back |
//! | `journal.json` | what is going on (`rocky_core::update::Journal`) |
//! | `lock` | held by whoever works in the folder |
//!
//! `%APPDATA%\RockyPet\` gets `update.json` (`UpdateState`) and `update.log`.
//!
//! # What can still go wrong
//! One thing: a new version that answers `--version` but dies before it gets to
//! [`flow::boot`] (the first few calls in `win::app::run`), *and* a power cut in the seconds
//! between its start and the rollback. The helper is gone then, and the exe at the path never
//! gets far enough to start another one; `old.exe` next to it still works by hand. Nothing
//! else runs at that point, short of registering something with Windows for every update.
//! So keep the way from `main` to `flow::boot` short.

pub mod agent;
pub mod fetch;
pub mod flow;
pub mod machine;

#[cfg(test)]
mod sim;
