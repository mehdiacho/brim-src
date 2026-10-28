//! Plain HTTPS GETs over WinHTTP, for everything Brim fetches: the modules' feeds, lyrics and the
//! updater. Call from a background thread; each call blocks until the body is in.

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

/// A GET of `url` as text, sent as `agent`.
pub fn get(url: &str, agent: &str) -> Result<String, String> {
    get_bytes(url, agent).map(|body| String::from_utf8_lossy(&body).into_owned())
}

/// A GET of `url`'s body, sent as `agent`. WinHTTP rather than WinRT's `HttpClient`: that one
/// refuses servers on Let's Encrypt's newest certificates (Open-Meteo's, for one) with a
/// secure-channel failure that curl and .NET don't hit. WinHTTP follows redirects and keeps no
/// cache, so the update feed is always fresh.
pub fn get_bytes(url: &str, agent: &str) -> Result<Vec<u8>, String> {
    let wide: Vec<u16> = url.encode_utf16().collect();
    let mut parts = URL_COMPONENTS { dwStructSize: size_of::<URL_COMPONENTS>() as u32, dwHostNameLength: u32::MAX, dwUrlPathLength: u32::MAX, dwExtraInfoLength: u32::MAX, ..Default::default() };
    unsafe { WinHttpCrackUrl(&wide, 0, &mut parts) }.map_err(|e| failure(&e))?;
    let piece = |p: PWSTR, n: u32| if p.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p.0, n as usize) }) };
    let host = HSTRING::from(piece(parts.lpszHostName, parts.dwHostNameLength));
    let path = HSTRING::from(piece(parts.lpszUrlPath, parts.dwUrlPathLength) + &piece(parts.lpszExtraInfo, parts.dwExtraInfoLength));
    let secure = if parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
    // Each handle is closed however the fetch ends.
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                let _ = unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
    let open = |h: *mut core::ffi::c_void| if h.is_null() { Err(failure(&windows::core::Error::from_thread())) } else { Ok(Handle(h)) };
    unsafe {
        let session = open(WinHttpOpen(&HSTRING::from(agent), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 20_000);
        let connect = open(WinHttpConnect(session.0, &host, parts.nPort, 0))?;
        let request = open(WinHttpOpenRequest(connect.0, w!("GET"), &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), secure))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|e| failure(&e))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|e| failure(&e))?;
        let (mut status, mut len) = (0u32, size_of::<u32>() as u32);
        let _ = WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as _), &mut len, std::ptr::null_mut());
        if status != 200 {
            return Err(format!("HTTP {status}"));
        }
        let mut body = Vec::new();
        loop {
            let mut ready = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut ready).map_err(|e| failure(&e))?;
            if ready == 0 {
                break;
            }
            let at = body.len();
            body.resize(at + ready as usize, 0u8);
            let mut read = 0u32;
            WinHttpReadData(request.0, body[at..].as_mut_ptr() as _, ready, &mut read).map_err(|e| failure(&e))?;
            body.truncate(at + read as usize);
        }
        Ok(body)
    }
}

/// A Windows error as text, its code when it carries no message.
pub fn failure(e: &windows::core::Error) -> String {
    let message = e.message();
    if message.is_empty() { format!("Error {:#010x}", e.code().0) } else { message }
}
