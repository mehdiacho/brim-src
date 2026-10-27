//! The local named pipe between Brim and an add-on: overlapped, so one thread can sit in a read
//! while another writes.

use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::HSTRING;

/// The longest line either side accepts (a thumbnail is the big one).
pub const MAX_LINE: usize = 512 * 1024;

/// One end of the pipe; closed when the last clone is dropped.
pub struct Pipe(HANDLE);

// The handle is only used through overlapped calls, each with its own OVERLAPPED.
unsafe impl Send for Pipe {}
unsafe impl Sync for Pipe {}

impl Drop for Pipe {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// An event-backed OVERLAPPED for one call.
struct Op {
    ov: OVERLAPPED,
}

impl Op {
    fn new() -> windows::core::Result<Self> {
        let event = unsafe { CreateEventW(None, true, false, None)? };
        Ok(Op { ov: OVERLAPPED { hEvent: event, ..Default::default() } })
    }
}

impl Drop for Op {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.ov.hEvent);
        }
    }
}

impl Pipe {
    /// Brim's end: a single-instance pipe only this user's local processes can open. Call
    /// `accept` once the add-on has been started with the name.
    pub fn serve(name: &str) -> windows::core::Result<Arc<Pipe>> {
        let h = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(name),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64 * 1024,
                64 * 1024,
                0,
                None,
            )
        };
        if h.is_invalid() {
            return Err(windows::core::Error::from_thread());
        }
        Ok(Arc::new(Pipe(h)))
    }

    /// Waits up to `ms` for the add-on to open the pipe, and returns its process id.
    pub fn accept(&self, ms: u32) -> windows::core::Result<u32> {
        let mut op = Op::new()?;
        unsafe {
            if let Err(e) = ConnectNamedPipe(self.0, Some(&mut op.ov)) {
                if e.code() == ERROR_PIPE_CONNECTED.to_hresult() {
                    return self.client_pid();
                }
                if e.code() != ERROR_IO_PENDING.to_hresult() {
                    return Err(e);
                }
                if WaitForSingleObject(op.ov.hEvent, ms) != WAIT_OBJECT_0 {
                    let _ = CancelIoEx(self.0, Some(&op.ov));
                    let mut n = 0;
                    let _ = GetOverlappedResult(self.0, &op.ov, &mut n, true);
                    return Err(windows::core::Error::new(windows::Win32::Foundation::E_ABORT, "the add-on never connected"));
                }
                let mut n = 0;
                GetOverlappedResult(self.0, &op.ov, &mut n, false)?;
            }
            self.client_pid()
        }
    }

    fn client_pid(&self) -> windows::core::Result<u32> {
        let mut pid = 0;
        unsafe { GetNamedPipeClientProcessId(self.0, &mut pid)? };
        Ok(pid)
    }

    /// The add-on's end.
    pub fn open(name: &str) -> windows::core::Result<Arc<Pipe>> {
        let h = unsafe {
            CreateFileW(&HSTRING::from(name), (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, None)?
        };
        Ok(Arc::new(Pipe(h)))
    }

    /// Blocks until some bytes arrive; 0 means the other end closed.
    pub fn read(&self, buf: &mut [u8]) -> windows::core::Result<usize> {
        let mut op = Op::new()?;
        let mut n = 0u32;
        unsafe {
            if let Err(e) = ReadFile(self.0, Some(buf), None, Some(&mut op.ov))
                && e.code() != ERROR_IO_PENDING.to_hresult()
            {
                return Err(e);
            }
            GetOverlappedResult(self.0, &op.ov, &mut n, true)?;
        }
        Ok(n as usize)
    }

    pub fn write_all(&self, mut data: &[u8]) -> windows::core::Result<()> {
        let mut op = Op::new()?;
        while !data.is_empty() {
            let mut n = 0u32;
            unsafe {
                if let Err(e) = WriteFile(self.0, Some(data), None, Some(&mut op.ov))
                    && e.code() != ERROR_IO_PENDING.to_hresult()
                {
                    return Err(e);
                }
                GetOverlappedResult(self.0, &op.ov, &mut n, true)?;
            }
            if n == 0 {
                return Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "pipe wrote nothing"));
            }
            data = &data[n as usize..];
        }
        Ok(())
    }

    /// Wakes a blocked read (it fails), e.g. when Brim stops the add-on.
    pub fn cancel(&self) {
        unsafe {
            let _ = CancelIoEx(self.0, None);
        }
    }
}

/// Splits what the pipe delivers into lines.
pub struct Lines {
    pipe: Arc<Pipe>,
    buf: Vec<u8>,
}

impl Lines {
    pub fn new(pipe: Arc<Pipe>) -> Self {
        Lines { pipe, buf: Vec::new() }
    }

    /// The next line without its newline; None once the pipe closes, breaks, or sends a line
    /// longer than `MAX_LINE`.
    pub fn next_line(&mut self) -> Option<String> {
        let mut chunk = [0u8; 16 * 1024];
        loop {
            if let Some(at) = self.buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=at).collect();
                let line = String::from_utf8_lossy(&line[..at]);
                return Some(line.trim_end_matches('\r').to_string());
            }
            if self.buf.len() > MAX_LINE {
                return None;
            }
            let n = self.pipe.read(&mut chunk).ok()?;
            if n == 0 {
                return None;
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }
}
