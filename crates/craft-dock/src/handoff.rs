//! The host's requests an app takes through its egui context and answers there: its look (feature
//! `look`), its keys (feature `keys`), and its saves (feature `document`, whose requests
//! [`crate::document`] keeps). Whatever runs the session, the desktop's [`crate::eframe_guest`] or
//! a page's session on the web ([`hand`], [`cancel`]), hands each request to the app with [`give`];
//! both send what the app handed out with [`pump`]. The app takes and answers through
//! [`crate::look`], [`crate::keys`] and [`crate::document`]. A newer request of a feature replaces
//! one the app has not taken yet.

use serde_json::Value;

use crate::envelope::Failure;
use crate::protocol::{Bindings, GuestNote, HostRequest, KeyPressed, KeysSet, Look, LookSet, Modified, codes};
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
        }
        Err(HostRequest::Save(_)) => crate::document::give(ctx, [req]),
        Err(other) => {
            peer.answer(req, Err(Failure::unknown_method(other.name())))?;
            return Ok(());
        }
    }
    ctx.request_repaint();
    Ok(())
}

/// The same session: the host withdrew request `req`. Returns whether it was one handed to the app
/// and not yet taken, which is then answered cancelled.
pub fn cancel<S: MessageSender, K>(ctx: &egui::Context, peer: &mut Peer<S, K>, req: u64) -> crate::Result<bool> {
    if !withdraw(ctx, req) && !crate::document::withdraw(ctx, req) {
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
    for (req, outcome) in crate::document::answers(ctx) {
        if matches!(outcome, Ok(crate::protocol::SaveOutcome::Saved { .. })) {
            crate::document::saved(ctx);
        }
        let outcome = match outcome {
            Ok(saved) => serde_json::to_value(saved).map_err(Failure::unwritable),
            Err(failure) => Err(failure),
        };
        peer.answer(req, outcome)?;
    }
    if let Some(modified) = crate::document::modified_change(ctx) {
        peer.note(&GuestNote::Modified(Modified { modified }), Vec::new())?;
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

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::convert::Infallible;
    use std::rc::Rc;

    use serde::Serialize;
    use serde_json::json;

    use super::*;
    use crate::document::{answer_save, set_modified, take_save_request};
    use crate::envelope::{Envelope, Note, Request, Response};
    use crate::protocol::{DOCUMENT, KEYS, LOOK, SaveOutcome};
    use crate::session::{AppInfo, CORE, Features, Inbound, Welcome};
    use crate::transport::{Binding, Received};

    /// A transport that keeps what it sent.
    #[derive(Clone, Default)]
    struct Wire(Rc<RefCell<Vec<Envelope>>>);

    impl MessageSender for Wire {
        type Handle = Infallible;
        const BINDING: Binding = Binding::Desktop;

        fn send<M: Serialize>(&mut self, message: &M, _: Vec<Self::Handle>) -> std::io::Result<()> {
            let message = serde_json::to_value(message).and_then(serde_json::from_value).map_err(std::io::Error::other)?;
            self.0.borrow_mut().push(message);
            Ok(())
        }
    }

    impl Wire {
        fn take(&self) -> Vec<Envelope> {
            std::mem::take(&mut self.0.borrow_mut())
        }
    }

    /// A session that agreed the features the handoff serves.
    fn running(wire: &Wire) -> Peer<Wire, ()> {
        let mut peer = Peer::awaiting_hello(wire.clone());
        let agreed: Features = [CORE, LOOK, KEYS, DOCUMENT].iter().map(|(name, version)| ((*name).to_owned(), *version)).collect();
        let welcome = Welcome { app: AppInfo::new("SolidCraft", "0"), features: agreed.clone(), fields: Default::default() };
        peer.agree(0, agreed, &welcome).expect("the session starts");
        wire.take();
        peer
    }

    /// The host's request `req` arrives, as the session reads it.
    fn arrive(peer: &mut Peer<Wire, ()>, req: u64, method: &str) -> HostRequest {
        let request = Envelope::Request(Request { req, method: method.to_owned(), params: json!({}), timeout_ms: None });
        match peer.receive::<HostRequest, GuestNote, Infallible>(Received::Message(request, Vec::new())) {
            Some(Inbound::Request { request, .. }) => request,
            _ => panic!("request {req} ({method}) arrives"),
        }
    }

    /// A save handed to the app is answered with its outcome and the host's keys pressed in it
    /// follow, in one pump. A `Saved` answer is the host's account that the work is on disk, so
    /// the app's unsaved work is told again only when it still has some.
    #[test]
    fn a_save_reaches_the_app_and_its_answer_the_host() {
        let (ctx, wire) = (egui::Context::default(), Wire::default());
        let mut peer = running(&wire);
        set_modified(&ctx, true);
        pump(&ctx, &mut peer).expect("pumped");
        assert!(
            matches!(&wire.take()[..], [Envelope::Note(Note { note, params })] if note == "document.modified" && *params == json!({"modified": true}))
        );
        let request = arrive(&mut peer, 1, "document.save");
        hand(&ctx, &mut peer, 1, request).expect("handed");
        assert_eq!(take_save_request(&ctx).map(|request| request.req), Some(1));
        let saved = SaveOutcome::Saved { path: "/study.fieldcraft".into() };
        answer_save(&ctx, 1, Ok(saved.clone()));
        set_modified(&ctx, false);
        crate::keys::press(&ctx, "file.save");
        pump(&ctx, &mut peer).expect("pumped");
        let sent = wire.take();
        assert!(
            matches!(&sent[..], [
                Envelope::Response(Response { res: 1, outcome: Ok(answer) }),
                Envelope::Note(Note { note: pressed, params: action }),
            ] if *answer == serde_json::to_value(&saved).expect("written")
                && pressed == "keys.pressed" && *action == json!({"action": "file.save"})),
            "{sent:?}"
        );
        pump(&ctx, &mut peer).expect("pumped");
        assert!(wire.take().is_empty(), "each goes once");
        // Saved while the app still holds changes: they are told again.
        let request = arrive(&mut peer, 2, "document.save");
        hand(&ctx, &mut peer, 2, request).expect("handed");
        assert_eq!(take_save_request(&ctx).map(|request| request.req), Some(2));
        answer_save(&ctx, 2, Ok(saved));
        set_modified(&ctx, true);
        pump(&ctx, &mut peer).expect("pumped");
        assert!(
            matches!(&wire.take()[..], [Envelope::Response(Response { res: 2, .. }), Envelope::Note(Note { note, params })]
                if note == "document.modified" && *params == json!({"modified": true})),
            "unsaved work after a save is told again"
        );
    }

    /// A save withdrawn before the app took it is answered cancelled and never reaches the app; a
    /// request the handoff never had is left to the session's other features.
    #[test]
    fn a_save_withdrawn_before_the_app_takes_it_is_cancelled() {
        let (ctx, wire) = (egui::Context::default(), Wire::default());
        let mut peer = running(&wire);
        let request = arrive(&mut peer, 2, "document.save");
        hand(&ctx, &mut peer, 2, request).expect("handed");
        assert!(cancel(&ctx, &mut peer, 2).expect("cancelled"));
        assert!(matches!(&wire.take()[..], [Envelope::Response(Response { res: 2, outcome: Err(_) })]));
        assert_eq!(take_save_request(&ctx), None);
        assert!(!cancel(&ctx, &mut peer, 9).expect("not ours"));
    }
}
