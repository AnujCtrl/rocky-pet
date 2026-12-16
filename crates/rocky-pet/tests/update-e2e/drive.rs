//! The human, played by a program, for run.sh. Finds the running Rocky by his hidden
//! controller window and
//!
//! * `drive path`: prints the exe he runs from (exit code 1: no Rocky),
//! * `drive menu <n>`: opens the tray menu and picks the n-th entry from the bottom (0: none),
//! * `drive quit`: asks him to quit.

use std::ffi::c_void;
use std::ptr::null;
use std::time::Duration;

type Handle = *mut c_void;

#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> Handle;
    fn GetWindowThreadProcessId(hwnd: Handle, pid: *mut u32) -> u32;
    fn PostMessageW(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn QueryFullProcessImageNameW(
        process: Handle,
        flags: u32,
        name: *mut u16,
        len: *mut u32,
    ) -> i32;
}

const WM_CLOSE: u32 = 0x10;
const WM_CONTEXTMENU: isize = 0x7b;
const WM_KEYDOWN: u32 = 0x100;
const VK_RETURN: usize = 0x0d;
const VK_UP: usize = 0x26;
const WM_APP_TRAY: u32 = 0x8000 + 2;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let class: Vec<u16> = "RockyPet.Controller\0".encode_utf16().collect();
    // SAFETY: plain Win32 calls with NUL-terminated strings and buffers of the given length.
    unsafe {
        let rocky = FindWindowW(class.as_ptr(), null());
        if rocky.is_null() {
            std::process::exit(1);
        }
        match args[0].as_str() {
            "path" => {
                let (mut pid, mut name, mut len) = (0, [0u16; 1024], 1024);
                GetWindowThreadProcessId(rocky, &mut pid);
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut len);
                println!("{}", String::from_utf16_lossy(&name[..len as usize]));
            }
            "menu" => {
                let at = 900 << 16 | 900;
                PostMessageW(rocky, WM_APP_TRAY, at, WM_CONTEXTMENU);
                // Long enough for a screenshot of the open menu.
                std::thread::sleep(Duration::from_millis(1500));
                let n: usize = args[1].parse().expect("a number");
                for _ in 0..n {
                    PostMessageW(rocky, WM_KEYDOWN, VK_UP, 0);
                }
                if n > 0 {
                    PostMessageW(rocky, WM_KEYDOWN, VK_RETURN, 0);
                }
            }
            "quit" => {
                PostMessageW(rocky, WM_CLOSE, 0, 0);
            }
            other => panic!("{other}?"),
        }
    }
}
