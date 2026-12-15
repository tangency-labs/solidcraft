//! The host's requests an app takes through its egui context and answers there: its look (feature
//! `look`) and its keys (feature `keys`). Whatever runs the session, the desktop's
//! [`crate::eframe_guest`] or a page's session on the web ([`hand`], [`cancel`], [`pump`]), hands
//! each request to the app with [`give`] and sends what [`answers`] returns; the app takes and
//! answers through [`crate::look`] and [`crate::keys`]. A newer request of a feature replaces one
//! the app has not taken yet.

use serde_json::Value;

use crate::envelope::Failure;
use crate::protocol::{Bindings, GuestNote, HostRequest, KeyPressed, KeysSet, Look, LookSet, codes};
use crate::session::Message as _;
use crate::session::Peer;
use crate::transport::MessageSender;

/// A host request the app takes through its context.
#[derive(Clone, Debug, PartialEq)]
pub enum ToApp {
    Look(Look),
    Keys(Bindings),
}

impl ToApp {
    /// `request` as one the app takes through its context; the request itself when it is not one.
    pub fn of(request: HostRequest) -> Result<ToApp, HostRequest> {
        match request {
            HostRequest::LookSet(LookSet { look }) => Ok(ToApp::Look(look)),
            HostRequest::KeysSet(KeysSet { bindings }) => Ok(ToApp::Keys(bindings)),
            other => Err(other),
        }
    }

    /// The request that gives the guest this.
    pub fn request(&self) -> HostRequest {
        match self {
            ToApp::Look(look) => HostRequest::LookSet(LookSet { look: look.clone() }),
            ToApp::Keys(bindings) => HostRequest::KeysSet(KeysSet { bindings: bindings.clone() }),
        }
    }

    /// The feature that carries it.
    pub fn feature(&self) -> (&'static str, u32) {
        match self {
            ToApp::Look(_) => crate::protocol::LOOK,
            ToApp::Keys(_) => crate::protocol::KEYS,
        }
    }
}

/// The host's side: the look and the keys last sent, so that each is sent only when it changed
/// ("never the same look twice"), whatever runs the session.
#[derive(Debug, Default)]
pub struct Sent {
    look: Option<Look>,
    keys: Option<Bindings>,
}

impl Sent {
    /// Send `look` through `peer` (its request remembered as `kind`) when the session agreed
    /// feature `look` and it differs from the last look sent. Returns the request's id; `None`
    /// when nothing was sent.
    pub fn give_look<S: MessageSender, K>(&mut self, peer: &mut Peer<S, K>, kind: K, look: &Look) -> Option<u64> {
        Self::give(&mut self.look, peer, kind, look, ToApp::Look)
    }

    /// [`Sent::give_look`] for the keys (feature `keys`).
    pub fn give_keys<S: MessageSender, K>(&mut self, peer: &mut Peer<S, K>, kind: K, bindings: &Bindings) -> Option<u64> {
        Self::give(&mut self.keys, peer, kind, bindings, ToApp::Keys)
    }

    fn give<S: MessageSender, K, T: Clone + PartialEq>(
        last: &mut Option<T>,
        peer: &mut Peer<S, K>,
        kind: K,
        value: &T,
        wrap: fn(T) -> ToApp,
    ) -> Option<u64> {
        if last.as_ref() == Some(value) {
            return None;
        }
        let request = wrap(value.clone());
        if !peer.speaks(request.feature()) {
            return None;
        }
        let req = peer.request(kind, &request.request(), None).ok()?;
        *last = Some(value.clone());
        Some(req)
    }
}

/// A session that is not the desktop runner's (a page's): hand host request `req` to the app through
/// `ctx`, answering through `peer` the one it replaced, and wake the app. A request the app does not
/// take through its context is answered as a method this side does not serve.
pub fn hand<S: MessageSender, K>(ctx: &egui::Context, peer: &mut Peer<S, K>, req: u64, request: HostRequest) -> crate::Result<()> {
    match ToApp::of(request) {
        Ok(request) => {
            if let Some((replaced, failure)) = give(ctx, req, request) {
                peer.answer(replaced, Err(failure))?;
            }
            ctx.request_repaint();
        }
        Err(other) => {
            peer.answer(req, Err(Failure::unknown_method(other.name())))?;
        }
    }
    Ok(())
}

/// The same session: the host withdrew request `req`. Returns whether it was one handed to the app
/// and not yet taken, which is then answered cancelled.
pub fn cancel<S: MessageSender, K>(ctx: &egui::Context, peer: &mut Peer<S, K>, req: u64) -> crate::Result<bool> {
    if !withdraw(ctx, req) {
        return Ok(false);
    }
    peer.answer(req, Err(Failure::cancelled()))?;
    Ok(true)
}

/// The same session, after the app's pass: its answers, and the keys of the host's actions pressed
/// in it (`keys.pressed`), go to the host.
pub fn pump<S: MessageSender, K>(ctx: &egui::Context, peer: &mut Peer<S, K>) -> crate::Result<()> {
    for (req, outcome) in answers(ctx) {
        peer.answer(req, outcome)?;
    }
    for action in crate::keys::pressed(ctx) {
        peer.note(&GuestNote::KeyPressed(KeyPressed { action }), Vec::new())?;
    }
    Ok(())
}

/// The newest request of one feature the app has not taken.
#[derive(Clone)]
struct Given<T>(Option<(u64, T)>);

impl<T> Default for Given<T> {
    fn default() -> Self {
        Given(None)
    }
}

#[derive(Clone, Default)]
struct Answers(Vec<(u64, Result<Value, Failure>)>);

fn given_id(feature: &'static str) -> egui::Id {
    egui::Id::unique(("craft_dock::handoff::given", feature))
}

fn answers_id() -> egui::Id {
    egui::Id::unique("craft_dock::handoff::answers")
}

/// Hand `request` (request id `req`) to the app. Returns the request it replaced, which the app had
/// not taken, with its answer.
pub fn give(ctx: &egui::Context, req: u64, request: ToApp) -> Option<(u64, Failure)> {
    let (replaced, code, what) = match request {
        ToApp::Look(look) => (put(ctx, crate::protocol::LOOK.0, req, look), codes::LOOK_REPLACED, "look"),
        ToApp::Keys(bindings) => (put(ctx, crate::protocol::KEYS.0, req, bindings), codes::KEYS_REPLACED, "set of keys"),
    };
    replaced.map(|replaced| (replaced, Failure::refused(code, format!("a newer {what} replaced it before it was taken"))))
}

/// Take back request `req` if the app has not taken it. Returns whether it had not: the session
/// then answers it as cancelled.
pub fn withdraw(ctx: &egui::Context, req: u64) -> bool {
    unput::<Look>(ctx, crate::protocol::LOOK.0, req) || unput::<Bindings>(ctx, crate::protocol::KEYS.0, req)
}

/// The app's answers since the last call, as the session sends them.
pub fn answers(ctx: &egui::Context) -> Vec<(u64, Result<Value, Failure>)> {
    ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Answers>(answers_id()).0))
}

fn put<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, feature: &'static str, req: u64, value: T) -> Option<u64> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Given<T>>(given_id(feature)).0.replace((req, value))).map(|(replaced, _)| replaced)
}

fn unput<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, feature: &'static str, req: u64) -> bool {
    ctx.data_mut(|data| {
        let given = &mut data.get_temp_mut_or_default::<Given<T>>(given_id(feature)).0;
        let waiting = given.as_ref().is_some_and(|(given, _)| *given == req);
        if waiting {
            *given = None;
        }
        waiting
    })
}

/// The app: the newest request of `feature` and its id, when one came since the last call.
pub(crate) fn take<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, feature: &'static str) -> Option<(u64, T)> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Given<T>>(given_id(feature)).0.take())
}

/// The app answered request `req`.
pub(crate) fn answer(ctx: &egui::Context, req: u64, result: Result<Value, Failure>) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Answers>(answers_id()).0.push((req, result)));
}
