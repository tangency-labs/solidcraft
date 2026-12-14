//! Layer 1, the transport (docs/docking-protocol.md, Transport): whole messages between the two
//! apps, in order, without loss, and word when the other side is gone. It never looks inside a
//! message.
//!
//! The two halves are traits so that a binding other than the desktop's fits under the same
//! envelope: a sender that takes a message and the handles that travel beside it, and a receiver
//! that delivers each message as it arrives, to a callback (a reader thread on the desktop, a
//! port's message event on the web). [`desktop`] is the desktop binding, `web` (wasm32) the
//! browser's.

use std::io;

use serde::Serialize;
use serde::de::DeserializeOwned;

#[cfg(not(target_arch = "wasm32"))]
pub mod desktop;
#[cfg(target_arch = "wasm32")]
pub mod web;

/// Which binding a transport is (docs/docking-protocol.md, Layers): what the session adds over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    /// A channel inherited by the guest process alone, whose end of stream says the other side
    /// went: no token, no liveness.
    Desktop,
    /// A `MessageChannel` port handed to a page in a frame: the session proves the guest with the
    /// token and pings a quiet peer, since a port never says its other end is gone.
    Web,
}

/// `Send` where a receiver delivers from its own thread (the desktop); nothing in the browser,
/// whose port delivers on the page's one thread.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send> MaybeSend for T {}
/// `Send` where a receiver delivers from its own thread (the desktop); nothing in the browser,
/// whose port delivers on the page's one thread.
#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}
#[cfg(target_arch = "wasm32")]
impl<T> MaybeSend for T {}

/// What a receiver delivers.
#[derive(Debug)]
pub enum Received<M, H> {
    /// One whole message and the handles that came beside it, in the order it lists them.
    Message(M, Vec<H>),
    /// A message that breaks the transport's rules (too long, not the expected JSON): a protocol
    /// error. Nothing is delivered after it.
    Malformed(String),
    /// The other side is gone (end of stream, or the channel failed, as said). Nothing is
    /// delivered after it.
    Closed(String),
}

/// The sending half.
pub trait MessageSender {
    /// What travels beside a message (a file descriptor on Linux); a binding without handles uses
    /// an uninhabited type.
    type Handle;

    /// The binding this transport is.
    const BINDING: Binding;

    /// Send `message` whole, with `handles` beside it. The handles are this side's copies: the
    /// other side gets its own, and these are closed once sent.
    fn send<M: Serialize>(&mut self, message: &M, handles: Vec<Self::Handle>) -> io::Result<()>;
}

/// The receiving half.
pub trait MessageReceiver: Sized {
    type Handle;

    /// From now on hand every message to `deliver`, in order, ending with one `Malformed` or
    /// `Closed`. Returns at once.
    fn listen<M, F>(self, deliver: F) -> io::Result<()>
    where
        M: DeserializeOwned,
        F: FnMut(Received<M, Self::Handle>) + MaybeSend + 'static;
}

/// One sender shared by several threads (a guest's main loop and its GPU waiter): each message is
/// written whole under the lock.
impl<S: MessageSender> MessageSender for std::sync::Arc<std::sync::Mutex<S>> {
    type Handle = S::Handle;

    const BINDING: Binding = S::BINDING;

    fn send<M: Serialize>(&mut self, message: &M, handles: Vec<Self::Handle>) -> io::Result<()> {
        let mut sender = self.lock().map_err(|_| io::Error::other("the channel's lock was poisoned"))?;
        sender.send(message, handles)
    }
}
