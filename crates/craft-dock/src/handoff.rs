//! The one path between the session and the app for every feature the app takes through its egui
//! context: the look, the keys, saves, the design, the view, tool sets, commands and the user's asks
//! to move ([`GuestSide`]). Whatever runs the session, the desktop's [`crate::eframe_guest`] or a
//! page's session on the web, hands the host's messages to it and pumps the app's answers after
//! each pass. The app takes and answers through [`crate::look`], [`crate::keys`],
//! [`crate::document`], [`crate::design`], [`crate::view`], [`crate::tool_sets`] and
//! [`crate::commands::context`]. A newer request of a feature replaces one the app has not taken yet.

use serde_json::Value;

use crate::commands::context::RunRequest;
use crate::commands::{Run, Taken};
use crate::envelope::Failure;
use crate::protocol::{
    AnyHostNote, AnyHostRequest, Bindings, GuestNote, HostNote, HostRequest, KeyPressed, KeysSet, Look, LookSet, Modified, ToolSets, ViewSet, codes,
};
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
    /// The look last sent.
    pub fn look(&self) -> Option<&Look> {
        self.look.as_ref()
    }

    /// The keys last sent.
    pub fn keys(&self) -> Option<&Bindings> {
        self.keys.as_ref()
    }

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

/// The guest's side of every feature the app takes through its egui context, the same whatever runs
/// the session: the desktop's runner ([`crate::eframe_guest`]) and a page's on the web. The runner
/// hands it each host request ([`GuestSide::request`]), note ([`GuestSide::note`]) and cancel
/// ([`GuestSide::cancel`]); what is not a feature's (presentation, moves, tool calls) comes back
/// for the runner. After each of the app's passes the runner sends what the app handed out with
/// [`GuestSide::pump`].
#[derive(Default)]
pub struct GuestSide {
    /// Feature `commands`: the app's catalogue and the host's runs of it.
    commands: crate::commands::Side,
    /// The serial of the host's view the app was last given (feature `view`), which its own
    /// changes answer.
    view: u32,
    /// `surface.drawn` was sent.
    drawn: bool,
}

/// The design file's `size` bytes, the one handle beside its request.
fn file<H: crate::transport::Blob>(handles: Vec<H>, size: u64) -> Result<Vec<u8>, Failure> {
    let mut handles = handles.into_iter();
    match (handles.next(), handles.next()) {
        (Some(file), None) => file.read(size).map_err(|e| crate::design::unreadable(format!("the design's file did not arrive whole: {e}"))),
        _ => Err(crate::design::unreadable("a design request carries its file, one handle beside it")),
    }
}

/// What of the host's messages the runner handles itself.
#[derive(Debug)]
pub enum ForRunner {
    /// A request of feature `undock` (the runner moves the app) or `mcp` (the runner's tools).
    Request(u64, AnyHostRequest),
    /// A note of the presentation (sizes, visibility, placed parts, frames, input, the 3D layer's
    /// camera). A resize's `clear` and a camera have already been given to the app.
    Note(HostNote),
}

impl GuestSide {
    /// Host request `req`: a feature's is handed to the app (and wakes it), answered through
    /// `peer` when the app need not see it (a catalogue listed, a request a newer one replaced).
    pub fn request<S: MessageSender, K, H: crate::transport::Blob>(
        &mut self,
        ctx: &egui::Context,
        peer: &mut Peer<S, K>,
        req: u64,
        request: AnyHostRequest,
        handles: Vec<H>,
    ) -> crate::Result<Option<ForRunner>> {
        match request {
            AnyHostRequest::Commands(request) => match self.commands.take(req, request) {
                Taken::Answer(answer) => {
                    self.answer(peer, req, answer)?;
                    return Ok(None);
                }
                Taken::Run(Run { name, params, origin, roots }) => {
                    crate::commands::context::give(ctx, vec![RunRequest { req, command: name, params, origin, roots }]);
                }
            },
            AnyHostRequest::Base(request) => match ToApp::of(request) {
                Ok(request) => {
                    if let Some((replaced, failure)) = give(ctx, req, request) {
                        peer.answer(replaced, Err(failure))?;
                    }
                }
                Err(HostRequest::Save(_)) => crate::document::give(ctx, [req]),
                Err(HostRequest::DesignOpen(open)) => match file(handles, open.size) {
                    Ok(bytes) => crate::design::give(ctx, vec![crate::design::DesignRequest::opened(req, open, bytes)]),
                    Err(failure) => {
                        peer.answer(req, Err(failure))?;
                        return Ok(None);
                    }
                },
                Err(HostRequest::DesignChange(change)) => match file(handles, change.size) {
                    Ok(bytes) => crate::design::give(ctx, vec![crate::design::DesignRequest::changed(req, change, bytes)]),
                    Err(failure) => {
                        peer.answer(req, Err(failure))?;
                        return Ok(None);
                    }
                },
                Err(other) => {
                    peer.answer(req, Err(Failure::unknown_method(other.name())))?;
                    return Ok(None);
                }
            },
            other @ (AnyHostRequest::Undock(_) | AnyHostRequest::Mcp(_)) => return Ok(Some(ForRunner::Request(req, other))),
        }
        ctx.request_repaint();
        Ok(None)
    }

    /// A host note: a feature's is handed to the app (and wakes it); the presentation's comes back.
    pub fn note(&mut self, ctx: &egui::Context, note: AnyHostNote) -> Option<ForRunner> {
        let note = match note {
            // The guest runs none of the host's commands: a change of its catalogue is no news.
            AnyHostNote::Commands(_) => return None,
            AnyHostNote::Base(note) => note,
        };
        match note {
            HostNote::DesignClose(_) => crate::design::give(ctx, vec![crate::design::DesignRequest::Closed]),
            HostNote::ViewSet(ViewSet { serial, view }) => {
                self.view = serial;
                crate::view::give(ctx, view);
            }
            HostNote::ToolSetsSet(ToolSets { enabled }) => crate::tool_sets::give(ctx, enabled),
            HostNote::Resize(resize) => {
                crate::surfaces::give_clear(ctx, resize.clear);
                ctx.request_repaint();
                return Some(ForRunner::Note(HostNote::Resize(resize)));
            }
            HostNote::Camera(camera) => {
                crate::surfaces::give_camera(ctx, camera);
                ctx.request_repaint();
                return Some(ForRunner::Note(HostNote::Camera(camera)));
            }
            other => return Some(ForRunner::Note(other)),
        }
        ctx.request_repaint();
        None
    }

    /// The host withdrew request `req`. Returns whether it was a feature's: one the app had not
    /// taken is answered cancelled here; a run the app took it stops and answers. `false`: the
    /// runner's (a move, a tool call), or one answered already.
    pub fn cancel<S: MessageSender, K>(&mut self, ctx: &egui::Context, peer: &mut Peer<S, K>, req: u64) -> crate::Result<bool> {
        if self.commands.runs(req) {
            if crate::commands::context::cancel(ctx, req) {
                self.answer(peer, req, Err(Failure::cancelled()))?;
            }
            ctx.request_repaint();
            return Ok(true);
        }
        if !withdraw(ctx, req) && !crate::document::withdraw(ctx, req) && !crate::design::withdraw(ctx, req) {
            return Ok(false);
        }
        peer.answer(req, Err(Failure::cancelled()))?;
        Ok(true)
    }

    /// After the app's pass: its catalogue when it changed, its answers (runs, look, keys, saves,
    /// designs) and the progress of its runs, whether it has unsaved work, the view the user made
    /// in it, the keys of the host's actions pressed in it, and the user's ask to move go to the
    /// host.
    pub fn pump<S: MessageSender, K>(&mut self, ctx: &egui::Context, peer: &mut Peer<S, K>) -> crate::Result<()> {
        // The catalogue first: a run that comes after this pass is checked against it.
        if let Some(catalogue) = crate::commands::context::published(ctx)
            && let Some(changed) = self.commands.publish(catalogue)
        {
            peer.note(&changed, Vec::new())?;
        }
        let (runs, progress) = crate::commands::context::answers(ctx);
        for (req, result) in runs {
            self.answer(peer, req, result)?;
        }
        for progress in progress {
            peer.progress(progress);
        }
        peer.flush_progress()?;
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
        for (req, result) in crate::design::answers(ctx) {
            peer.answer(req, result.map(|()| serde_json::json!({})))?;
        }
        if let Some(modified) = crate::document::modified_change(ctx) {
            peer.note(&GuestNote::Modified(Modified { modified }), Vec::new())?;
        }
        if let Some(view) = crate::view::reported(ctx) {
            peer.note(&GuestNote::ViewChanged(ViewSet { serial: self.view, view }), Vec::new())?;
        }
        for action in crate::keys::pressed(ctx) {
            peer.note(&GuestNote::KeyPressed(KeyPressed { action }), Vec::new())?;
        }
        if let Some(docked) = crate::undock::take_ask(ctx) {
            peer.note(&crate::undock::GuestNote::Wanted(crate::undock::Wanted { docked }), Vec::new())?;
        }
        Ok(())
    }

    /// The runner drew the host's surfaces (the panel and every placed part): the note that tells
    /// the host so (`surface.drawn`) the first time, for the runner to send after those frames;
    /// `None` after.
    pub fn drawn(&mut self) -> Option<GuestNote> {
        (!std::mem::replace(&mut self.drawn, true)).then_some(GuestNote::Drawn(crate::session::Empty {}))
    }

    /// Answer the host's open request `req` of the runner's (a move, a tool call), or one it
    /// handles itself.
    pub fn answer<S: MessageSender, K>(&mut self, peer: &mut Peer<S, K>, req: u64, outcome: Result<Value, Failure>) -> crate::Result<()> {
        self.commands.answered(req);
        if !peer.answer(req, outcome)? {
            log::warn!("request {req} is not open: its answer is dropped");
        }
        Ok(())
    }
}

/// The session started: the features it agreed, which the app reads with [`speaks`].
pub fn welcomed(ctx: &egui::Context, features: &crate::session::Features) {
    ctx.data_mut(|data| data.insert_temp(agreed_id(), Agreed(Some(features.clone()))));
    ctx.request_repaint();
}

/// The session ended: no feature is agreed any more.
pub fn ended(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(agreed_id(), Agreed(None)));
    ctx.request_repaint();
}

/// Whether the session the app runs in agreed `feature` at its version or a later one: the app
/// leaves to its host only what the host can do (a Save it owns needs `document` and `keys`).
pub fn speaks(ctx: &egui::Context, feature: (&str, u32)) -> bool {
    ctx.data(|data| data.get_temp::<Agreed>(agreed_id()))
        .and_then(|agreed| agreed.0)
        .is_some_and(|features| crate::session::speaks(&features, feature))
}

/// The features the session the app runs in agreed, with their versions; `None` outside a session.
pub fn agreed(ctx: &egui::Context) -> Option<crate::session::Features> {
    ctx.data(|data| data.get_temp::<Agreed>(agreed_id())).and_then(|agreed| agreed.0)
}

#[derive(Clone, Default)]
struct Agreed(Option<crate::session::Features>);

fn agreed_id() -> egui::Id {
    egui::Id::unique("craft_dock::handoff::agreed")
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
pub(crate) fn withdraw(ctx: &egui::Context, req: u64) -> bool {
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
    use crate::protocol::{DESIGN, DOCUMENT, KEYS, LOOK, SaveOutcome, VIEW};
    use crate::session::{AppInfo, CORE, Features, Inbound, Welcome};
    use crate::transport::{Binding, Received};
    use crate::undock::UNDOCK;

    /// Bytes carried beside a message, as a test's transport would.
    struct Carried(Vec<u8>);

    impl crate::transport::Blob for Carried {
        fn of(bytes: &[u8]) -> std::io::Result<Self> {
            Ok(Carried(bytes.to_vec()))
        }

        fn read(self, len: u64) -> std::io::Result<Vec<u8>> {
            crate::transport::whole(self.0, len)
        }
    }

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
        let agreed: Features =
            [CORE, LOOK, KEYS, DOCUMENT, DESIGN, VIEW, UNDOCK].iter().map(|(name, version)| ((*name).to_owned(), *version)).collect();
        let welcome = Welcome { app: AppInfo::new("SolidCraft", "0"), features: agreed.clone(), fields: Default::default() };
        peer.agree(0, agreed, &welcome).expect("the session starts");
        wire.take();
        peer
    }

    /// The host's request `req` arrives, as the session reads it.
    fn arrive(peer: &mut Peer<Wire, ()>, req: u64, method: &str) -> AnyHostRequest {
        arrive_with(peer, req, method, json!({}))
    }

    /// [`arrive`] with `params`.
    fn arrive_with(peer: &mut Peer<Wire, ()>, req: u64, method: &str, params: Value) -> AnyHostRequest {
        let request = Envelope::Request(Request { req, method: method.to_owned(), params, timeout_ms: None });
        match peer.receive::<AnyHostRequest, AnyHostNote, Infallible>(Received::Message(request, Vec::new())) {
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
        let mut side = GuestSide::default();
        set_modified(&ctx, true);
        side.pump(&ctx, &mut peer).expect("pumped");
        assert!(
            matches!(&wire.take()[..], [Envelope::Note(Note { note, params })] if note == "document.modified" && *params == json!({"modified": true}))
        );
        let request = arrive(&mut peer, 1, "document.save");
        side.request(&ctx, &mut peer, 1, request, Vec::<Infallible>::new()).expect("handed");
        assert_eq!(take_save_request(&ctx).map(|request| request.req), Some(1));
        let saved = SaveOutcome::Saved { path: "/study.fieldcraft".into() };
        answer_save(&ctx, 1, Ok(saved.clone()));
        set_modified(&ctx, false);
        crate::keys::press(&ctx, "file.save");
        side.pump(&ctx, &mut peer).expect("pumped");
        let sent = wire.take();
        assert!(
            matches!(&sent[..], [
                Envelope::Response(Response { res: 1, outcome: Ok(answer) }),
                Envelope::Note(Note { note: pressed, params: action }),
            ] if *answer == serde_json::to_value(&saved).expect("written")
                && pressed == "keys.pressed" && *action == json!({"action": "file.save"})),
            "{sent:?}"
        );
        side.pump(&ctx, &mut peer).expect("pumped");
        assert!(wire.take().is_empty(), "each goes once");
        // Saved while the app still holds changes: they are told again.
        let request = arrive(&mut peer, 2, "document.save");
        side.request(&ctx, &mut peer, 2, request, Vec::<Infallible>::new()).expect("handed");
        assert_eq!(take_save_request(&ctx).map(|request| request.req), Some(2));
        answer_save(&ctx, 2, Ok(saved));
        set_modified(&ctx, true);
        side.pump(&ctx, &mut peer).expect("pumped");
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
        let mut side = GuestSide::default();
        let request = arrive(&mut peer, 2, "document.save");
        side.request(&ctx, &mut peer, 2, request, Vec::<Infallible>::new()).expect("handed");
        assert!(side.cancel(&ctx, &mut peer, 2).expect("cancelled"));
        assert!(matches!(&wire.take()[..], [Envelope::Response(Response { res: 2, outcome: Err(_) })]));
        assert_eq!(take_save_request(&ctx), None);
        assert!(!side.cancel(&ctx, &mut peer, 9).expect("not ours"));
    }

    /// The host's design and view reach the app through its context on every runner, and the app's
    /// answer, the view the user made (answering the host's view) and its ask to move go back in one
    /// pump.
    #[test]
    fn the_design_and_the_view_reach_the_app_and_its_answers_the_host() {
        let (ctx, wire) = (egui::Context::default(), Wire::default());
        let mut peer = running(&wire);
        let mut side = GuestSide::default();
        let open = arrive_with(&mut peer, 4, "design.open", json!({"name": "Plate", "bodies": [], "size": 6}));
        assert!(side.request(&ctx, &mut peer, 4, open, vec![Carried(b"design".to_vec())]).expect("handed").is_none());
        let opened = crate::design::take_requests(&ctx);
        assert!(
            matches!(&opened[..], [crate::design::DesignRequest::Opened { req: 4, name, file, .. }] if name == "Plate" && *file.bytes == b"design"),
            "{opened:?}"
        );
        // A design whose file did not arrive whole is refused, and the app never sees it.
        let short = arrive_with(&mut peer, 5, "design.change", json!({"bodies": [], "size": 9}));
        assert!(side.request(&ctx, &mut peer, 5, short, vec![Carried(b"design".to_vec())]).expect("answered").is_none());
        assert!(crate::design::take_requests(&ctx).is_empty());
        assert!(matches!(&wire.take()[..], [Envelope::Response(Response { res: 5, outcome: Err(_) })]));
        let view = crate::view::tests::view(0.5);
        let set = Envelope::Note(Note { note: "view.set".into(), params: json!({"serial": 9, "view": view}) });
        let Some(Inbound::Note(note, _)) = peer.receive::<AnyHostRequest, AnyHostNote, Infallible>(Received::Message(set, Vec::new())) else {
            panic!("view.set arrives")
        };
        assert!(side.note(&ctx, note).is_none(), "a view is the app's");
        assert_eq!(crate::view::take(&ctx), Some(view));
        crate::design::answer(&ctx, 4, Ok(()));
        crate::view::report(&ctx, view);
        crate::undock::ask(&ctx, false);
        side.pump(&ctx, &mut peer).expect("pumped");
        let sent = wire.take();
        assert!(
            matches!(&sent[..], [
                Envelope::Response(Response { res: 4, outcome: Ok(_) }),
                Envelope::Note(Note { note: changed, params: view }),
                Envelope::Note(Note { note: wanted, .. }),
            ] if changed == "view.changed" && view["serial"] == 9 && wanted == "undock.wanted"),
            "{sent:?}"
        );
    }
}
