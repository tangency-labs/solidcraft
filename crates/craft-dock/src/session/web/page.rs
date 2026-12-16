//! Sessions running in a page, fed by the port's message event and by a timer set for their next
//! beat, never by the page's frames, so a hidden `iframe` (which may draw none) still answers
//! `session.ping` and still pings: a guest page's [`PageSession`], and anything [`Driven`] (the
//! host's [`crate::host_session::HostSession`]).

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use wasm_bindgen::JsCast as _;
use wasm_bindgen::closure::Closure;
use web_time::Instant;

use crate::envelope::{Envelope, Expired};
use crate::session::web::{RENEW_ANSWER_WITHIN, Token};
use crate::session::{Hello, Inbound, Message, Peer, Welcome};
use crate::transport::web::{Handle, Receiver, Sender};
use crate::transport::{MessageReceiver as _, Received};
use crate::{Error, Result};

/// How long the guest waits for the host's answer to its hello: as long as liveness gives a quiet
/// peer.
pub const HELLO_ANSWER_WITHIN: Duration = RENEW_ANSWER_WITHIN;

/// What a page's session hands its side.
#[derive(Debug)]
pub enum Event<R, N, K> {
    /// The guest's hello was answered: the session runs.
    Welcome(Welcome),
    /// What the peer hands on.
    Inbound(Inbound<R, N, K, Handle>),
    /// A request this side sent went unanswered past its timeout.
    Expired(Expired<K>),
}

/// What the page's side does with what its session hands on, given the peer to answer through.
type Handler<R, N, K> = Box<dyn FnMut(&mut Peer<Sender, K>, Event<R, N, K>)>;

/// What the guest hears if its hello fails.
type Failed = Box<dyn FnOnce(Error)>;

/// Where a session in a page is.
enum Stage<K> {
    /// The guest said hello (request `req`) at `sent` and waits for the answer.
    Hello {
        peer: Peer<Sender, K>,
        req: u64,
        sent: Instant,
    },
    Running(Peer<Sender, K>),
    /// The guest's hello failed; nothing more is read.
    Over,
}

struct Running<R, N, K> {
    stage: Stage<K>,
    on: Handler<R, N, K>,
    /// The guest's: told once if its hello fails.
    failed: Option<Failed>,
    /// The beat's pending `setTimeout`, and its callback.
    timer: Option<(i32, Closure<dyn FnMut()>)>,
}

/// One side's session in the page; dropping it stops the beat (the port keeps its handler until
/// the page goes).
pub struct PageSession<R, N, K> {
    running: Rc<RefCell<Running<R, N, K>>>,
}

impl<R: Message + 'static, N: Message + 'static, K: Clone + 'static> PageSession<R, N, K> {
    /// The guest's side: say `hello` (remembered as `kind`) over `tx` with the bootstrap's
    /// `token`, and once the host answers run the session over `rx`, handing `on` the [`Event::Welcome`] and then what the peer
    /// hands on. `failed` hears why if the host refuses, answers with what is not a welcome, or
    /// does not answer within [`HELLO_ANSWER_WITHIN`].
    pub fn guest(
        tx: Sender,
        rx: Receiver,
        kind: K,
        hello: Hello,
        token: Token,
        on: impl FnMut(&mut Peer<Sender, K>, Event<R, N, K>) + 'static,
        failed: impl FnOnce(Error) + 'static,
    ) -> Result<Self> {
        let hello = Hello { token: Some(token), ..hello };
        let (peer, req) = Peer::saying_hello(tx, kind, &hello)?;
        let stage = Stage::Hello { peer, req, sent: Instant::now() };
        Self::start(stage, rx, Box::new(on), Some(Box::new(failed)))
    }

    fn start(stage: Stage<K>, rx: Receiver, on: Handler<R, N, K>, failed: Option<Failed>) -> Result<Self> {
        let running = Rc::new(RefCell::new(Running { stage, on, failed, timer: None }));
        let fed = Rc::downgrade(&running);
        rx.listen(move |received: Received<Envelope, Handle>| {
            if let Some(running) = fed.upgrade() {
                arrived(&running, received);
            }
        })?;
        arm(&running);
        Ok(PageSession { running })
    }

    /// Act through the peer (send a request or a note), then set the beat again. `None` before
    /// the guest's hello is answered, after it failed, or from inside the session's own handler
    /// (which acts through the peer it is given).
    pub fn with_peer<T>(&self, act: impl FnOnce(&mut Peer<Sender, K>) -> T) -> Option<T> {
        let result = match self.running.try_borrow_mut() {
            Ok(mut running) => match &mut running.stage {
                Stage::Running(peer) => Some(act(peer)),
                Stage::Hello { .. } | Stage::Over => None,
            },
            Err(_) => None,
        };
        arm(&self.running);
        result
    }
}

impl<R, N, K> Drop for PageSession<R, N, K> {
    fn drop(&mut self) {
        // Dropped from inside its own handler the session is busy; its timer then finds it gone.
        let timer = self.running.try_borrow_mut().ok().and_then(|mut running| running.timer.take());
        if let (Some(window), Some((id, _))) = (web_sys::window(), timer) {
            window.clear_timeout_with_handle(id);
        }
    }
}

/// A message from the port: the answer to the guest's hello, or one for the running peer.
fn arrived<R: Message + 'static, N: Message + 'static, K: Clone + 'static>(
    running: &Rc<RefCell<Running<R, N, K>>>,
    received: Received<Envelope, Handle>,
) {
    {
        let Ok(mut guard) = running.try_borrow_mut() else { return };
        let Running { stage, on, failed, .. } = &mut *guard;
        match std::mem::replace(stage, Stage::Over) {
            Stage::Running(mut peer) => {
                if let Some(inbound) = peer.receive(received) {
                    on(&mut peer, Event::Inbound(inbound));
                }
                *stage = Stage::Running(peer);
            }
            Stage::Hello { mut peer, req, .. } => match peer.welcomed(req, Some(received)) {
                Ok(welcome) => {
                    on(&mut peer, Event::Welcome(welcome));
                    *stage = Stage::Running(peer);
                }
                Err(e) => {
                    if let Some(failed) = failed.take() {
                        failed(e);
                    }
                }
            },
            Stage::Over => {}
        }
    }
    arm(running);
}

/// The peer's beat, or the guest's hello's deadline; then the next one set.
fn beat<R: Message + 'static, N: Message + 'static, K: Clone + 'static>(running: &Rc<RefCell<Running<R, N, K>>>) {
    {
        let Ok(mut guard) = running.try_borrow_mut() else { return };
        let Running { stage, on, failed, .. } = &mut *guard;
        match stage {
            Stage::Running(peer) => {
                let now = Instant::now();
                for expired in peer.expire(now) {
                    on(peer, Event::Expired(expired));
                }
                if let Some(inbound) = peer.beat(now) {
                    on(peer, Event::Inbound(inbound));
                }
            }
            Stage::Hello { sent, .. } if Instant::now() >= *sent + HELLO_ANSWER_WITHIN => {
                *stage = Stage::Over;
                if let Some(failed) = failed.take() {
                    failed(Error("the host did not answer session.hello".to_owned()));
                }
            }
            Stage::Hello { .. } | Stage::Over => {}
        }
    }
    arm(running);
}

/// Set the timer for the peer's next beat, or the guest's hello's deadline, replacing the one set
/// before; none once the session is over.
fn arm<R: Message + 'static, N: Message + 'static, K: Clone + 'static>(running: &Rc<RefCell<Running<R, N, K>>>) {
    let Some(window) = web_sys::window() else { return };
    let Ok(mut guard) = running.try_borrow_mut() else { return };
    if let Some((id, _)) = guard.timer.take() {
        window.clear_timeout_with_handle(id);
    }
    let at = match &guard.stage {
        Stage::Running(peer) => peer.next_beat(),
        Stage::Hello { sent, .. } => Some(*sent + HELLO_ANSWER_WITHIN),
        Stage::Over => None,
    };
    let Some(at) = at else { return };
    let wait = at.saturating_duration_since(Instant::now());
    let weak: Weak<RefCell<Running<R, N, K>>> = Rc::downgrade(running);
    let callback = Closure::<dyn FnMut()>::new(move || {
        if let Some(running) = weak.upgrade() {
            beat(&running);
        }
    });
    let millis = i32::try_from(wait.as_millis()).unwrap_or(i32::MAX);
    match window.set_timeout_with_callback_and_timeout_and_arguments_0(callback.as_ref().unchecked_ref(), millis) {
        Ok(id) => guard.timer = Some((id, callback)),
        Err(e) => log::warn!("dock: the session's beat could not be set: {}", crate::js_failure("setTimeout", &e)),
    }
}

/// Something a page's port and clock drive: what arrives, and its beat at the times it asks for
/// ([`crate::host_session::HostSession`] in a host's page).
pub trait Driven: 'static {
    /// A message from the port, as it arrived.
    fn receive(&mut self, received: Received<Envelope, Handle>);
    /// The beat at `now`: liveness and deadlines.
    fn beat(&mut self, now: Instant);
    /// When the next beat is due; `None`: none.
    fn next_beat(&self) -> Option<Instant>;
}

/// `D` driven by a port's message event and by a timer set for its next beat, never by the page's
/// frames, so a hidden page still answers pings. Dropping it stops the beat.
pub struct Driver<D: Driven> {
    driven: Rc<RefCell<D>>,
    timer: Rc<RefCell<Option<(i32, Closure<dyn FnMut()>)>>>,
}

impl<D: Driven> Driver<D> {
    /// Drive `driven` by `rx` and its beat.
    pub fn start(driven: D, rx: Receiver) -> Result<Self> {
        let driver = Driver { driven: Rc::new(RefCell::new(driven)), timer: Rc::new(RefCell::new(None)) };
        let (fed, timer) = (Rc::downgrade(&driver.driven), Rc::downgrade(&driver.timer));
        rx.listen(move |received: Received<Envelope, Handle>| {
            if let (Some(driven), Some(timer)) = (fed.upgrade(), timer.upgrade()) {
                if let Ok(mut driven) = driven.try_borrow_mut() {
                    driven.receive(received);
                }
                set_beat(&driven, &timer);
            }
        })?;
        set_beat(&driver.driven, &driver.timer);
        Ok(driver)
    }

    /// Act on what is driven, then set the beat again. `None` from inside its own handling.
    pub fn with<T>(&self, act: impl FnOnce(&mut D) -> T) -> Option<T> {
        let result = self.driven.try_borrow_mut().ok().map(|mut driven| act(&mut driven));
        set_beat(&self.driven, &self.timer);
        result
    }
}

impl<D: Driven> Drop for Driver<D> {
    fn drop(&mut self) {
        let timer = self.timer.try_borrow_mut().ok().and_then(|mut timer| timer.take());
        if let (Some(window), Some((id, _))) = (web_sys::window(), timer) {
            window.clear_timeout_with_handle(id);
        }
    }
}

/// Set the timer for `driven`'s next beat, replacing the one set before.
fn set_beat<D: Driven>(driven: &Rc<RefCell<D>>, timer: &Rc<RefCell<Option<(i32, Closure<dyn FnMut()>)>>>) {
    let Some(window) = web_sys::window() else { return };
    let Ok(mut slot) = timer.try_borrow_mut() else { return };
    if let Some((id, _)) = slot.take() {
        window.clear_timeout_with_handle(id);
    }
    let Some(at) = driven.try_borrow().ok().and_then(|driven| driven.next_beat()) else { return };
    let wait = at.saturating_duration_since(Instant::now());
    let (weak, weak_timer) = (Rc::downgrade(driven), Rc::downgrade(timer));
    let callback = Closure::<dyn FnMut()>::new(move || {
        if let (Some(driven), Some(timer)) = (weak.upgrade(), weak_timer.upgrade()) {
            if let Ok(mut driven) = driven.try_borrow_mut() {
                driven.beat(Instant::now());
            }
            set_beat(&driven, &timer);
        }
    });
    let millis = i32::try_from(wait.as_millis()).unwrap_or(i32::MAX);
    match window.set_timeout_with_callback_and_timeout_and_arguments_0(callback.as_ref().unchecked_ref(), millis) {
        Ok(id) => *slot = Some((id, callback)),
        Err(e) => log::warn!("dock: the session's beat could not be set: {}", crate::js_failure("setTimeout", &e)),
    }
}
