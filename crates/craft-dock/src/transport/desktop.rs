//! The desktop transport: the private channel between a host and the guest it started.
//!
//! The host creates the channel and the child inherits its end at launch, so there is no port,
//! no name to discover and no token: only that child holds the other end. Either side closing
//! (including by crashing) shows up on the other as end of stream, which is the death signal.
//!
//! - Unix: a socket pair. The child's end is inherited as a file descriptor whose number is in
//!   [`ENV_CHANNEL`]. A socket (rather than a pipe) because Linux passes texture file descriptors
//!   over it with `SCM_RIGHTS`.
//! - Windows: the child's stdin and stdout. A docked guest must therefore never print to
//!   stdout; logs go to stderr.
//!
//! Framing is a 4-byte little-endian length followed by that many bytes of UTF-8 JSON. On Windows,
//! where no descriptor travels, the frame goes on with what travels beside the message: the count
//! of its handles (4 bytes) and each one's bytes (an 8-byte length, then the bytes).

use std::io::{self, Read, Write};
use std::process::{Child, Command};

use serde::{Serialize, de::DeserializeOwned};

use super::{Binding, MaybeSend, MessageReceiver, MessageSender, Received};

/// Set in a guest's environment. Its presence is what makes an app run docked.
pub const ENV_CHANNEL: &str = "CRAFT_DOCK_CHANNEL";

/// Messages larger than this are a protocol error: the channel never carries bulk data.
const MAX_MESSAGE_BYTES: usize = 4 << 20;

/// What travels beside a message: a file descriptor on Unix (texture memory, a file's bytes).
#[cfg(unix)]
pub type Fd = std::os::fd::OwnedFd;
/// What travels beside a message where descriptors do not (Windows): bytes, written after the
/// frame that lists them.
#[cfg(not(unix))]
pub type Fd = Bytes;

/// Bytes that travel after the frame that lists them, on a channel that passes no descriptors.
#[cfg(not(unix))]
#[derive(Debug)]
pub struct Bytes(Vec<u8>);

/// Bytes beside a message on Unix: an unlinked file holding them, whose descriptor travels.
#[cfg(unix)]
impl super::Blob for std::os::fd::OwnedFd {
    fn of(bytes: &[u8]) -> io::Result<Self> {
        // A file only this descriptor reaches: removed as soon as it is open.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("craft-dock-{}-{n}", std::process::id()));
        let mut file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path)?;
        let removed = std::fs::remove_file(&path);
        file.write_all(bytes)?;
        removed?;
        Ok(file.into())
    }

    fn read(self, len: u64) -> io::Result<Vec<u8>> {
        use std::io::Seek as _;
        let mut file = std::fs::File::from(self);
        file.seek(io::SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        file.take(len.saturating_add(1)).read_to_end(&mut bytes)?;
        super::whole(bytes, len)
    }
}

#[cfg(not(unix))]
impl super::Blob for Bytes {
    fn of(bytes: &[u8]) -> io::Result<Self> {
        Ok(Bytes(bytes.to_vec()))
    }

    fn read(self, len: u64) -> io::Result<Vec<u8>> {
        super::whole(self.0, len)
    }
}

/// The sending half. Cheap to move to another thread.
pub struct Sender {
    #[cfg(unix)]
    stream: std::os::unix::net::UnixStream,
    #[cfg(not(unix))]
    stream: Box<dyn Write + Send>,
}

/// The receiving half; [`MessageReceiver::listen`] gives it a thread of its own.
pub struct Receiver {
    #[cfg(unix)]
    stream: std::os::unix::net::UnixStream,
    #[cfg(not(unix))]
    stream: Box<dyn Read + Send>,
}

/// Whether this process was started as a docked guest.
pub fn is_docked() -> bool {
    std::env::var_os(ENV_CHANNEL).is_some()
}

fn too_large(len: usize) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("a message of {len} bytes exceeds the channel's {MAX_MESSAGE_BYTES}"))
}

fn encode<T: Serialize>(message: &T) -> io::Result<Vec<u8>> {
    let body = serde_json::to_vec(message).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if body.len() > MAX_MESSAGE_BYTES {
        return Err(too_large(body.len()));
    }
    Ok(body)
}

/// One frame read whole: its body and the descriptors that came with it. `InvalidData` is a frame
/// that breaks the framing rules; any other error is the channel failing.
type Frame = (Vec<u8>, Vec<Fd>);

impl MessageSender for Sender {
    type Handle = Fd;

    const BINDING: Binding = Binding::Desktop;

    fn send<M: Serialize>(&mut self, message: &M, handles: Vec<Fd>) -> io::Result<()> {
        self.send_frame(&encode(message)?, &handles)
    }
}

impl MessageReceiver for Receiver {
    type Handle = Fd;

    fn listen<M, F>(mut self, mut deliver: F) -> io::Result<()>
    where
        M: DeserializeOwned,
        F: FnMut(Received<M, Fd>) + MaybeSend + 'static,
    {
        std::thread::Builder::new().name("craft-dock reader".into()).spawn(move || {
            loop {
                let received = match self.recv_frame() {
                    Ok((body, fds)) => match serde_json::from_slice(&body) {
                        Ok(message) => Received::Message(message, fds),
                        Err(e) => Received::Malformed(format!("a message that is not an envelope: {e}")),
                    },
                    Err(e) if e.kind() == io::ErrorKind::InvalidData => Received::Malformed(e.to_string()),
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Received::Closed("end of stream".into()),
                    Err(e) => Received::Closed(e.to_string()),
                };
                let last = !matches!(received, Received::Message(..));
                deliver(received);
                if last {
                    break;
                }
            }
        })?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Unix
// ---------------------------------------------------------------------------------------------

// Passing a descriptor to the child across `exec`, and over the socket with SCM_RIGHTS, has no
// safe API (`fcntl`, `sendmsg`, `recvmsg`), hence the `unsafe_code` allowance on this module
// (the crate denies it, see Cargo.toml).
#[cfg(unix)]
#[allow(unsafe_code)]
mod imp {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::net::UnixStream;
    use std::os::unix::process::CommandExt;

    /// Most descriptors one message may carry (a texture pool is three).
    const MAX_FDS: usize = 8;

    /// Start `command` as a guest and return it with our end of the channel.
    pub fn spawn(mut command: Command) -> io::Result<(Child, Sender, Receiver)> {
        let (ours, theirs) = UnixStream::pair()?;
        let fd = theirs.as_raw_fd();
        command.env(ENV_CHANNEL, fd.to_string());
        // Rust opens every descriptor close-on-exec. Clear that on the child's end, in the child,
        // between fork and exec: the descriptor keeps its number across both.
        // SAFETY: only async-signal-safe calls (fcntl) run in the forked child.
        unsafe {
            command.pre_exec(move || {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn()?;
        drop(theirs); // Only the child holds its end now, so its death closes the channel.
        let reader = ours.try_clone()?;
        Ok((child, Sender { stream: ours }, Receiver { stream: reader }))
    }

    /// The guest's end, from the descriptor the host left for it.
    pub fn connect_to_host() -> io::Result<(Sender, Receiver)> {
        let value = std::env::var(ENV_CHANNEL).map_err(|_| io::Error::new(io::ErrorKind::NotFound, "not started as a guest"))?;
        let fd: RawFd = value.parse().map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad channel descriptor"))?;
        // SAFETY: the host created this descriptor for us and nothing else in this process owns it.
        let stream = unsafe { UnixStream::from_raw_fd(fd) };
        // Don't leak it into anything this process starts in turn.
        // SAFETY: plain fcntl on a descriptor we own.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags >= 0 {
                libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
        let reader = stream.try_clone()?;
        Ok((Sender { stream }, Receiver { stream: reader }))
    }

    impl Sender {
        /// Send one framed body, with `fds` attached to it (Linux texture handles).
        pub(super) fn send_frame(&mut self, body: &[u8], fds: &[OwnedFd]) -> io::Result<()> {
            if fds.len() > MAX_FDS {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "too many descriptors for one message"));
            }
            let header = (body.len() as u32).to_le_bytes();
            // The descriptors ride on the first byte of the header; the rest is an ordinary write.
            let sent = send_header(self.stream.as_raw_fd(), &header, fds)?;
            self.stream.write_all(&header[sent..])?;
            self.stream.write_all(body)
        }
    }

    impl Receiver {
        /// Block for the next frame and the descriptors that came with it.
        pub(super) fn recv_frame(&mut self) -> io::Result<Frame> {
            let mut header = [0u8; 4];
            let mut fds = Vec::new();
            let mut got = 0;
            while got < header.len() {
                let n = recv_some(self.stream.as_raw_fd(), &mut header[got..], &mut fds)?;
                if n == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                got += n;
            }
            let len = u32::from_le_bytes(header) as usize;
            if len > MAX_MESSAGE_BYTES {
                return Err(too_large(len));
            }
            let mut body = vec![0u8; len];
            self.stream.read_exact(&mut body)?;
            Ok((body, fds))
        }
    }

    /// Room for the control message that carries `MAX_FDS` descriptors, aligned for `cmsghdr`.
    #[repr(C)]
    union ControlBuffer {
        _align: libc::cmsghdr,
        bytes: [u8; 128],
    }

    fn send_header(socket: RawFd, header: &[u8], fds: &[OwnedFd]) -> io::Result<usize> {
        let raw: Vec<RawFd> = fds.iter().map(|fd| fd.as_raw_fd()).collect();
        let payload = std::mem::size_of_val(raw.as_slice());
        let mut control = ControlBuffer { bytes: [0; 128] };
        let mut iov = libc::iovec { iov_base: header.as_ptr() as *mut libc::c_void, iov_len: header.len() };
        // SAFETY: msghdr is plain data; zero is a valid starting value on every Unix.
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        if !raw.is_empty() {
            // SAFETY: the buffer is large enough for one cmsghdr plus MAX_FDS descriptors (checked
            // by the caller), and CMSG_* only do pointer arithmetic inside it.
            unsafe {
                let space = libc::CMSG_SPACE(payload as u32) as usize;
                debug_assert!(space <= std::mem::size_of::<ControlBuffer>());
                msg.msg_control = control.bytes.as_mut_ptr().cast();
                msg.msg_controllen = space as _;
                let cmsg = libc::CMSG_FIRSTHDR(&msg);
                (*cmsg).cmsg_level = libc::SOL_SOCKET;
                (*cmsg).cmsg_type = libc::SCM_RIGHTS;
                (*cmsg).cmsg_len = libc::CMSG_LEN(payload as u32) as _;
                std::ptr::copy_nonoverlapping(raw.as_ptr().cast::<u8>(), libc::CMSG_DATA(cmsg), payload);
            }
        }
        loop {
            // SAFETY: msg points at live buffers for the duration of the call.
            let n = unsafe { libc::sendmsg(socket, &msg, send_flags()) };
            if n >= 0 {
                return Ok(n as usize);
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    fn recv_some(socket: RawFd, into: &mut [u8], fds: &mut Vec<OwnedFd>) -> io::Result<usize> {
        let mut control = ControlBuffer { bytes: [0; 128] };
        let mut iov = libc::iovec { iov_base: into.as_mut_ptr().cast(), iov_len: into.len() };
        // SAFETY: as in `send_header`.
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        // SAFETY: reading the union's byte view to get a pointer; no value is read.
        msg.msg_control = unsafe { control.bytes.as_mut_ptr() }.cast();
        msg.msg_controllen = std::mem::size_of::<ControlBuffer>() as _;
        let n = loop {
            // SAFETY: msg points at live buffers for the duration of the call.
            let n = unsafe { libc::recvmsg(socket, &mut msg, recv_flags()) };
            if n >= 0 {
                break n as usize;
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        };
        // SAFETY: the kernel filled msg_control; CMSG_* walk only what msg_controllen covers, and
        // every descriptor found there is new in this process and owned by nobody else.
        unsafe {
            let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
            while !cmsg.is_null() {
                if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                    let bytes = (*cmsg).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                    let data = libc::CMSG_DATA(cmsg);
                    for i in 0..bytes / std::mem::size_of::<RawFd>() {
                        let fd = std::ptr::read_unaligned(data.add(i * std::mem::size_of::<RawFd>()).cast::<RawFd>());
                        let owned = OwnedFd::from_raw_fd(fd);
                        set_cloexec(&owned);
                        fds.push(owned);
                    }
                }
                cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
            }
        }
        Ok(n)
    }

    fn set_cloexec(fd: &OwnedFd) {
        // SAFETY: plain fcntl on a descriptor we own.
        unsafe {
            let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFD);
            if flags >= 0 {
                libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
    }

    /// Writing to a guest that died must be an error, not a SIGPIPE that kills the host.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn send_flags() -> libc::c_int {
        libc::MSG_NOSIGNAL
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    fn send_flags() -> libc::c_int {
        0
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn recv_flags() -> libc::c_int {
        libc::MSG_CMSG_CLOEXEC
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    fn recv_flags() -> libc::c_int {
        0
    }
}

// ---------------------------------------------------------------------------------------------
// Windows (and anything else without Unix sockets): the child's stdin and stdout
// ---------------------------------------------------------------------------------------------

#[cfg(not(unix))]
mod imp {
    use super::*;
    use std::process::Stdio;

    /// Start `command` as a guest and return it with our end of the channel.
    pub fn spawn(mut command: Command) -> io::Result<(Child, Sender, Receiver)> {
        command.env(ENV_CHANNEL, "stdio");
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        let mut child = command.spawn()?;
        let to_guest = child.stdin.take().ok_or_else(|| io::Error::other("guest has no stdin"))?;
        let from_guest = child.stdout.take().ok_or_else(|| io::Error::other("guest has no stdout"))?;
        Ok((child, Sender { stream: Box::new(to_guest) }, Receiver { stream: Box::new(from_guest) }))
    }

    /// The guest's end: its own stdin and stdout.
    pub fn connect_to_host() -> io::Result<(Sender, Receiver)> {
        if !is_docked() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "not started as a guest"));
        }
        Ok((Sender { stream: Box::new(io::stdout()) }, Receiver { stream: Box::new(io::stdin()) }))
    }

    /// Most handles one frame may carry, and most bytes one may hold: a design file.
    const MAX_HANDLES: usize = 4;
    const MAX_HANDLE_BYTES: u64 = 1 << 30;

    impl Sender {
        /// Send one framed body, then the count of the handles beside it and each one's bytes
        /// (a 4-byte and an 8-byte little-endian length before them).
        pub(super) fn send_frame(&mut self, body: &[u8], handles: &[Fd]) -> io::Result<()> {
            self.stream.write_all(&(body.len() as u32).to_le_bytes())?;
            self.stream.write_all(body)?;
            self.stream.write_all(&(handles.len() as u32).to_le_bytes())?;
            for Bytes(bytes) in handles {
                self.stream.write_all(&(bytes.len() as u64).to_le_bytes())?;
                self.stream.write_all(bytes)?;
            }
            self.stream.flush()
        }
    }

    impl Receiver {
        /// Block for the next frame. The descriptor list is always empty on this platform.
        pub(super) fn recv_frame(&mut self) -> io::Result<Frame> {
            let mut header = [0u8; 4];
            self.stream.read_exact(&mut header)?;
            let len = u32::from_le_bytes(header) as usize;
            if len > MAX_MESSAGE_BYTES {
                return Err(too_large(len));
            }
            let mut body = vec![0u8; len];
            self.stream.read_exact(&mut body)?;
            let mut count = [0u8; 4];
            self.stream.read_exact(&mut count)?;
            let count = u32::from_le_bytes(count) as usize;
            if count > MAX_HANDLES {
                return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a frame with {count} handles")));
            }
            let mut handles = Vec::with_capacity(count);
            for _ in 0..count {
                let mut size = [0u8; 8];
                self.stream.read_exact(&mut size)?;
                let size = u64::from_le_bytes(size);
                if size > MAX_HANDLE_BYTES {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a handle of {size} bytes")));
                }
                let mut bytes = Vec::new();
                (&mut self.stream).take(size).read_to_end(&mut bytes)?;
                if bytes.len() as u64 != size {
                    return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
                }
                handles.push(Bytes(bytes));
            }
            Ok((body, handles))
        }
    }
}

pub use imp::{connect_to_host, spawn};
