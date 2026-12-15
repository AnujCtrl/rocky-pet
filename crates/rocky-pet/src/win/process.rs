//! Starting processes for the updater. `std::process::Command` would do, but for one thing:
//! Windows shows the "working in background" cursor when a GUI program starts, and an update
//! check is not supposed to show anything.

use std::ffi::OsString;
use std::io::{self, PipeWriter};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr::null;

use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessW, GetExitCodeProcess, PROCESS_INFORMATION,
    STARTF_FORCEOFFFEEDBACK, STARTF_USESTDHANDLES, STARTUPINFOW, TerminateProcess,
    WaitForSingleObject,
};

use crate::update::machine::Child;

/// A started process. Dropping it only closes the handle.
pub struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        unsafe { CloseHandle(self.0) };
    }
}

impl Process {
    /// Wait up to `ms` for its end; its exit code.
    pub fn wait(&self, ms: u32) -> Option<u32> {
        let mut code = 0;
        // SAFETY: our process handle, a valid out pointer.
        let ended = unsafe {
            WaitForSingleObject(self.0, ms) == WAIT_OBJECT_0
                && GetExitCodeProcess(self.0, &mut code) != 0
        };
        ended.then_some(code)
    }
}

impl Child for Process {
    fn poll(&mut self) -> Option<u32> {
        self.wait(0)
    }

    fn kill(&mut self) {
        // SAFETY: our process handle.
        unsafe { TerminateProcess(self.0, 1) };
        self.wait(5_000);
    }
}

/// `"C:\...\RockyPet.exe" --flag ...`, NUL-terminated. The arguments are flags of our own;
/// one that would need escaping is refused.
fn command_line(exe: &Path, args: &[String]) -> io::Result<Vec<u16>> {
    let mut line = OsString::from("\"");
    line.push(exe);
    line.push("\"");
    for arg in args {
        if arg.is_empty() || arg.contains(['"', ' ', '\t', '\0']) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        line.push(" ");
        line.push(arg);
    }
    Ok(line.encode_wide().chain([0]).collect())
}

/// Start `exe` in its own folder: no window of its own, no busy cursor, and no system dialog
/// either if it cannot even load (a missing DLL, say). With `stdout`, its output goes there.
pub fn start(exe: &Path, args: &[String], stdout: Option<&PipeWriter>) -> io::Result<Process> {
    let name: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let mut line = command_line(exe, args)?;
    let folder: Option<Vec<u16>> = exe
        .parent()
        .map(|p| p.as_os_str().encode_wide().chain([0]).collect());
    let mut si = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_FORCEOFFFEEDBACK,
        ..Default::default()
    };
    if let Some(pipe) = stdout {
        let h = pipe.as_raw_handle();
        // SAFETY: a live handle of ours.
        if unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
            return Err(io::Error::last_os_error());
        }
        si.dwFlags |= STARTF_USESTDHANDLES;
        si.hStdOutput = h;
    }
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: NUL-terminated buffers that outlive the call (`line` is writable, as
    // CreateProcessW demands); the returned handles are owned here.
    unsafe {
        // The child inherits the error mode.
        let quiet = SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX;
        let before = SetErrorMode(quiet);
        let ok = CreateProcessW(
            name.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            i32::from(stdout.is_some()),
            CREATE_NO_WINDOW,
            null(),
            folder.as_ref().map_or(null(), |f| f.as_ptr()),
            &si,
            &mut pi,
        );
        let error = io::Error::last_os_error();
        SetErrorMode(before);
        if ok == 0 {
            return Err(error);
        }
        CloseHandle(pi.hThread);
    }
    Ok(Process(pi.hProcess))
}
