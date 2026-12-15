//! Anonymous HTTP GETs through WinHTTP, which brings the system's proxy settings and
//! certificate store along. Only the updater's worker thread uses this: every call blocks.
//!
//! What GitHub gets to see is the request itself and `User-Agent: RockyPet/<version>`. No
//! cookies, no credentials (not even for a proxy), no identifier. Redirects are never
//! followed here: `update::fetch` checks where they lead.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rocky_core::update::Url;
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_AUTHENTICATION, WINHTTP_DISABLE_COOKIES,
    WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_ESCAPE_DISABLE, WINHTTP_FLAG_SECURE,
    WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_QUERY_CONTENT_LENGTH,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};
use windows_sys::core::w;

use super::util::{from_wide, last_error, wide};
use crate::update::fetch::{Net, Reply};

const TIMEOUT_MS: i32 = 20_000;
/// The longest one GET may take. The timeouts above start again with every packet.
const TOTAL: Duration = Duration::from_secs(5 * 60);
/// GitHub asks API clients to say which answers they understand.
const HEADERS: &str = "Accept: application/vnd.github+json, application/octet-stream\r\n\
                       X-GitHub-Api-Version: 2022-11-28\r\n";

/// A WinHTTP handle, closed on drop.
struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void, what: &str) -> Result<Self, String> {
        if h.is_null() {
            Err(format!("{what}: error {}", last_error()))
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

pub struct WinHttp {
    session: Handle,
    cancel: Arc<AtomicBool>,
}

fn set_option(h: &Handle, option: u32, value: u32) -> bool {
    // SAFETY: a DWORD option, copied by the call.
    unsafe {
        WinHttpSetOption(
            h.0,
            option,
            (&raw const value).cast(),
            size_of::<u32>() as u32,
        ) != 0
    }
}

impl WinHttp {
    /// `cancel` stops a running download.
    pub fn open(user_agent: &str, cancel: Arc<AtomicBool>) -> Result<Self, String> {
        let agent = wide(user_agent);
        // SAFETY: NUL-terminated strings that outlive the call.
        let h = unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            )
        };
        let session = Handle::new(h, "WinHttpOpen")?;
        // SAFETY: our session.
        unsafe { WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS) };
        // Nothing older than TLS 1.2. Windows 10 does not know 1.3 and refuses the pair.
        let tls12 = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
        let tls13 = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        if !set_option(&session, WINHTTP_OPTION_SECURE_PROTOCOLS, tls12 | tls13)
            && !set_option(&session, WINHTTP_OPTION_SECURE_PROTOCOLS, tls12)
        {
            return Err(format!("cannot require TLS 1.2: error {}", last_error()));
        }
        Ok(Self { session, cancel })
    }
}

/// A response header as text.
fn header(request: &Handle, query: u32) -> Option<String> {
    let mut buf = vec![0u16; 4096];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: `buf` is writable for `bytes` bytes.
    let ok = unsafe {
        WinHttpQueryHeaders(
            request.0,
            query,
            null(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
            null_mut(),
        )
    };
    (ok != 0).then(|| from_wide(&buf))
}

impl Net for WinHttp {
    fn get(&self, url: &Url, limit: usize) -> Result<Reply, String> {
        let started = Instant::now();
        let host = wide(&url.host);
        let path = wide(&url.path);
        // SAFETY (this function): NUL-terminated strings and buffers that outlive each call,
        // on handles we own.
        let connection = Handle::new(
            unsafe { WinHttpConnect(self.session.0, host.as_ptr(), url.port, 0) },
            "WinHttpConnect",
        )?;
        let secure = if url.https { WINHTTP_FLAG_SECURE } else { 0 };
        let request = Handle::new(
            unsafe {
                WinHttpOpenRequest(
                    connection.0,
                    w!("GET"),
                    path.as_ptr(),
                    null(),
                    null(),
                    null(),
                    secure | WINHTTP_FLAG_ESCAPE_DISABLE,
                )
            },
            "WinHttpOpenRequest",
        )?;
        let off =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        if !set_option(&request, WINHTTP_OPTION_DISABLE_FEATURE, off) {
            return Err(format!(
                "cannot switch redirects off: error {}",
                last_error()
            ));
        }
        let headers = wide(HEADERS);
        let sent = unsafe {
            WinHttpSendRequest(
                request.0,
                headers.as_ptr(),
                (headers.len() - 1) as u32,
                null(),
                0,
                0,
                0,
            ) != 0
                && WinHttpReceiveResponse(request.0, null_mut()) != 0
        };
        if !sent {
            return Err(format!("no answer: error {}", last_error()));
        }
        let mut reply = Reply {
            status: header(&request, WINHTTP_QUERY_STATUS_CODE)
                .and_then(|s| s.trim().parse().ok())
                .ok_or("an answer without a status")?,
            location: header(&request, WINHTTP_QUERY_LOCATION),
            length: header(&request, WINHTTP_QUERY_CONTENT_LENGTH)
                .and_then(|s| s.trim().parse().ok()),
            body: Vec::new(),
        };
        if reply.status != 200 {
            return Ok(reply); // nobody reads the body
        }
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err("Rocky is quitting".to_owned());
            }
            if started.elapsed() > TOTAL {
                return Err("too slow".to_owned());
            }
            let mut got = 0;
            let ok = unsafe {
                WinHttpReadData(
                    request.0,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &mut got,
                )
            };
            if ok == 0 {
                return Err(format!(
                    "cut off after {} bytes: error {}",
                    reply.body.len(),
                    last_error()
                ));
            }
            if got == 0 {
                return Ok(reply);
            }
            reply.body.extend(chunk.iter().take(got as usize));
            if reply.body.len() > limit {
                return Err(format!("more than {limit} bytes"));
            }
        }
    }
}
