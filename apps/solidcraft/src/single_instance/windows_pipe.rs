//! The single-instance channel on Windows: a local named pipe (`\\.\pipe\<name>`), byte mode,
//! remote clients refused. The pipe keeps the default security of the account that made it (full
//! control for that account, the system and administrators; read-only for others, who therefore
//! cannot open it to send a request), and every request still needs the token (single_instance.rs).
//!
//! The listener keeps one instance of the pipe waiting at all times: the next one is made before a
//! connected one is handed over, so a launch never finds the name missing while the running
//! instance serves another. A launch opens the pipe as a file, at identification level only, so
//! whatever answers cannot act as the launch's account.
#![allow(unsafe_code)]

use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use windows_sys::Win32::Foundation::{ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

/// The size the system is asked to buffer each way; a request line is far smaller.
const BUFFER: u32 = 64 * 1024;
/// How long a launch keeps trying a pipe whose instances are all busy.
const BUSY_TRIES: u32 = 20;

/// The full path of the pipe called `name`.
fn path(name: &str) -> String {
    format!(r"\\.\pipe\{name}")
}

/// One end of a connection. The running instance's end waits, when it closes, until the launch
/// has read everything sent to it: closing a pipe drops what the other end has not read yet.
pub struct Stream {
    file: File,
    server: bool,
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(buf)
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.file.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if self.server {
            // SAFETY: the handle is this stream's own open pipe handle; FlushFileBuffers only
            // waits for the other end to read what was written (or to close).
            unsafe { FlushFileBuffers(self.file.as_raw_handle()) };
        }
    }
}

/// Connect to the pipe called `name`, as a launch does. An error when nobody listens there.
pub fn connect(name: &str) -> std::io::Result<Stream> {
    let path = path(name);
    let mut tries = 0;
    loop {
        let opened = std::fs::OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(&path);
        match opened {
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && tries < BUSY_TRIES => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(25));
            }
            opened => return opened.map(|file| Stream { file, server: false }),
        }
    }
}

/// The running instance's end of the pipe called `name`.
pub struct Listener {
    name: Vec<u16>,
    /// The instance waiting for the next launch.
    waiting: Mutex<Option<OwnedHandle>>,
}

impl Listener {
    /// Make the pipe called `name`. Fails when the name already exists, made by this account or
    /// any other, so nobody else's pipe is ever served from.
    pub fn bind(name: &str) -> std::io::Result<Self> {
        let name: Vec<u16> = path(name).encode_utf16().chain([0]).collect();
        let first = instance(&name, true)?;
        Ok(Self { name, waiting: Mutex::new(Some(first)) })
    }

    /// The connections, one at a time, as launches arrive. Blocks until the next one.
    pub fn incoming(&self) -> impl Iterator<Item = std::io::Result<Stream>> + '_ {
        std::iter::from_fn(move || Some(self.accept()))
    }

    fn accept(&self) -> std::io::Result<Stream> {
        let waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner).take();
        let handle = match waiting {
            Some(handle) => handle,
            None => instance(&self.name, false).inspect_err(|_| std::thread::sleep(Duration::from_millis(100)))?,
        };
        // SAFETY: a pipe instance this listener made and owns; no OVERLAPPED, so the call blocks
        // until a launch connects.
        if unsafe { ConnectNamedPipe(handle.as_raw_handle(), std::ptr::null_mut()) } == 0 {
            let e = std::io::Error::last_os_error();
            // A launch that connected between making the instance and this call.
            if e.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32) {
                return Err(e);
            }
        }
        // The next instance, before this one is handed over (a failure here is retried by the
        // next accept).
        *self.waiting.lock().unwrap_or_else(PoisonError::into_inner) = instance(&self.name, false).ok();
        Ok(Stream { file: File::from(handle), server: true })
    }
}

/// A new instance of the pipe at `name` (UTF-16, NUL-ended); `first` makes it fail when the pipe
/// exists already.
fn instance(name: &[u16], first: bool) -> std::io::Result<OwnedHandle> {
    let open_mode = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    // SAFETY: `name` is NUL-ended UTF-16 that outlives the call; a null security attributes
    // pointer takes the account's default security.
    let handle = unsafe { CreateNamedPipeW(name.as_ptr(), open_mode, pipe_mode, PIPE_UNLIMITED_INSTANCES, BUFFER, BUFFER, 0, std::ptr::null()) };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: CreateNamedPipeW returned a valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}
