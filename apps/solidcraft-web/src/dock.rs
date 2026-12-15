//! FieldCraft docked in the browser (docs/docking-protocol.md, "Transport › Web", "Web: the
//! iframe"): FieldCraft's own web app in an `iframe` over the Simulation workspace, handed the
//! docking's port and token when its page asks, and the session run over that port.
//!
//! Undocked ("Session › Undocking"), FieldCraft is its own page in a window this page opened, and
//! the session moves there: the new page is bootstrapped from its opener and resumes the session,
//! the page it leaves sends it the guest's state over a channel this page brokers between the two,
//! and the old page goes once the move is answered. Docking back is the same move the other way.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use craft_dock::commands::{self, Run, Taken};
use craft_dock::envelope::{Expired, Failure};
use craft_dock::handoff::Sent;
use craft_dock::iframe::{GuestFrame, PageRect};
use craft_dock::protocol::{
    AnyGuestNote, AnyGuestRequest, AnyHostRequest, Bindings, COMMANDS, DOCUMENT, Display, GuestNote, HostRequest, IFRAME, KEYS, KeyPressed, LOOK,
    Look, SaveOutcome, Size, WelcomeFields, codes, fields_of,
};
use craft_dock::session::web::bootstrap::{Halves, HostBootstrap, offer_move, random_token};
use craft_dock::session::web::page::{Event, PageSession};
use craft_dock::session::web::{Origin, Token, moving};
use craft_dock::session::{self, AppInfo, CLOSE, CLOSE_GRACE, CORE, Empty, Features, Inbound, Welcome};
use craft_dock::undock::{self, UNDOCK};
use solidcraft_ui_egui::dock_workspace::{WebDockState, WebHeard};
use web_sys::{MessagePort, Window};

/// FieldCraft's web app. A build for a local pair of servers names another with
/// `SOLIDCRAFT_WEB_FIELDCRAFT_URL`; the page's own address never chooses it, so no link can make
/// SolidCraft hand its port to another site.
const FIELDCRAFT_URL: &str = match option_env!("SOLIDCRAFT_WEB_FIELDCRAFT_URL") {
    Some(url) => url,
    None => "https://tangency-labs.github.io/fieldcraft/app/",
};

/// The `iframe`'s name for assistive technology.
const TITLE: &str = "FieldCraft";

/// What this host speaks on the web: the session, the `iframe` presentation, running the guest's
/// commands, SolidCraft's look and keys for it, its saves with SolidCraft's, and moving it into a
/// window of its own and back.
const FEATURES: &[(&str, u32)] = &[CORE, IFRAME, COMMANDS, LOOK, KEYS, DOCUMENT, UNDOCK];

/// How many times one `iframe` is docked: once, and once again after its page loaded again
/// (docs/docking-protocol.md, "Session › Web token").
const DOCKINGS: usize = 2;

/// Why the session of a page that loaded again ended.
const PAGE_LOADED_AGAIN: &str = "its page loaded again";

/// How long a move waits for the page the session leaves to answer: the new page loads the whole
/// app first (12.6 s measured for FieldCraft on a cold cache), then takes the state.
const MOVE_WITHIN: Duration = Duration::from_secs(60);

/// What the host asks the guest.
#[derive(Clone, Copy, Debug)]
enum Asked {
    Close,
    Run,
    List,
    Look,
    Keys,
    Save,
    /// `undock.out` or `undock.in`.
    Move,
}

type Session = PageSession<AnyGuestRequest, AnyGuestNote, Asked>;
type Peer = session::Peer<craft_dock::transport::web::Sender, Asked>;

/// The panel as the guest's page last saw it, for the welcome.
#[derive(Clone, Copy)]
struct Panel {
    size: Size,
    scale: f32,
    dark: bool,
    shown: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Panel { size: Size { width: 0, height: 0 }, scale: 1.0, dark: false, shown: false }
    }
}

/// What a session said, acted on outside it (a session cannot remove its own page). A session is
/// named by its serial ([`Shared::next_serial`]).
enum Said {
    /// The session started.
    Welcomed(u64),
    /// The session ended, and why.
    Ended(u64, String),
    /// The guest answered `session.close`, or did not in time.
    Closed,
    /// The guest answered the move `req`, or did not in time.
    Moved(u64, Result<(), Failure>),
}

/// What the docking's sessions share with it.
struct Shared {
    panel: Cell<Panel>,
    said: RefCell<Vec<Said>>,
    /// The guest's answers to runs and lists, and its progress, for the window to take.
    heard: RefCell<Vec<WebHeard>>,
    /// The window's context, woken when a session says something: the window may be idle.
    ctx: egui::Context,
    /// How many times the `iframe` was docked.
    dockings: Cell<usize>,
    /// The serial of the last session started.
    serial: Cell<u64>,
    /// The session's id, from the guest's first hello: what a page it moves to resumes.
    session_id: RefCell<Option<String>>,
}

/// The browser's docking of FieldCraft (`solidcraft_ui_egui::dock_workspace::WebDock`).
pub struct Dock {
    docked: RefCell<Option<Docked>>,
    shared: Rc<Shared>,
    /// Why FieldCraft left, once its sessions ended and docking it again failed.
    left: RefCell<Option<String>>,
}

/// Where FieldCraft's page is; dropping it removes the page.
enum Page {
    /// In this page's `iframe`.
    Frame(GuestFrame),
    /// In a window of its own, which this page opened.
    Window(OwnWindow),
}

/// A window this page opened for FieldCraft, closed when dropped.
struct OwnWindow(Window);

impl Drop for OwnWindow {
    fn drop(&mut self) {
        // Nothing to undo when the user has closed it already.
        let _ = self.0.close();
    }
}

impl Page {
    fn window(&self) -> Result<Window, String> {
        match self {
            Page::Frame(frame) => frame.window().map_err(|e| e.to_string()),
            Page::Window(OwnWindow(window)) => Ok(window.clone()),
        }
    }

    fn is_window(&self) -> bool {
        matches!(self, Page::Window(_))
    }

    /// Whether the user closed its window. The page's session ends by its liveness too, later.
    fn closed(&self) -> bool {
        matches!(self, Page::Window(OwnWindow(window)) if window.closed().unwrap_or(true))
    }
}

/// FieldCraft's origin, which its pages are posted to.
fn guest_origin() -> Result<Origin, String> {
    Origin::of_url(FIELDCRAFT_URL).map_err(|e| e.to_string())
}

/// A page and the session over its port.
struct Hosted {
    page: Page,
    _bootstrap: HostBootstrap,
    session: Rc<RefCell<Option<Session>>>,
    /// The session's serial, set when the page is handed its port.
    serial: Rc<Cell<u64>>,
    /// The look and keys this session was given (features `look`, `keys`); a new session, on a page
    /// loaded again or moved to, is given them again.
    sent: Rc<RefCell<Sent>>,
}

struct Docked {
    hosted: Hosted,
    /// `session.close` was sent: the page goes at the answer, the session's end or the grace.
    closing: bool,
    /// A move under way.
    moving: Option<Moving>,
}

/// The session moving to another page: that page and its session, the move's end for the page the
/// session leaves (offered once the new page's session runs), and the request that asked the page
/// the session leaves to move.
struct Moving {
    to: Hosted,
    offer: Option<MessagePort>,
    req: u64,
}

/// A session over the page's port: the guest's hello answered with the panel as it is; `resume`,
/// the session the page must say it resumes, when the session moves to it.
fn hosted(halves: Halves, token: Token, shared: Rc<Shared>, serial: u64, resume: Option<String>) -> Option<Session> {
    let (tx, rx) = halves;
    let peer = match resume {
        Some(id) => Peer::awaiting_resume(tx, token, random_token, id),
        None => Peer::awaiting_hello_with_token(tx, token, random_token),
    };
    let ours: Features = FEATURES.iter().map(|(name, version)| ((*name).to_owned(), *version)).collect();
    // SolidCraft offers the guest none of its own commands in the browser.
    let mut offered = commands::Side::default();
    let started = Session::host(peer, rx, move |peer, event| match event {
        Event::Inbound(Inbound::Hello { req, hello }) => {
            let agreed = match session::accept(&hello, &ours, &[IFRAME]) {
                Ok(agreed) => agreed,
                Err(failure) => {
                    log::warn!("dock: {} refused: {failure}", hello.app);
                    let reason = failure.to_string();
                    let _: Inbound<AnyGuestRequest, AnyGuestNote, Asked, std::convert::Infallible> = peer.refuse(req, failure);
                    shared.say(Said::Ended(serial, reason));
                    return;
                }
            };
            let Panel { size, scale, dark, shown } = shared.panel.get();
            let display = Display { size, scale, dark, shown, adapter: None };
            let app = AppInfo::new("SolidCraft", env!("CARGO_PKG_VERSION"));
            let welcome = fields_of(&WelcomeFields { display }).map(|fields| Welcome { app, features: agreed.clone(), fields });
            match welcome.and_then(|welcome| peer.agree(req, agreed, &welcome)) {
                Ok(()) => {
                    log::info!("dock: docked {} over the page's port", hello.app);
                    // The session's id is the first hello's: a page it moves to resumes it.
                    if hello.resume.is_none() {
                        *shared.session_id.borrow_mut() = Some(format!("{}-{req}", hello.app.id));
                    }
                    shared.say(Said::Welcomed(serial));
                }
                Err(e) => log::warn!("dock: the welcome was not sent: {e}"),
            }
        }
        Event::Inbound(Inbound::Response { kind: Asked::Close, .. }) => shared.say(Said::Closed),
        Event::Inbound(Inbound::Response { req, kind: Asked::Move, outcome, .. }) => shared.say(Said::Moved(req, outcome.map(|_| ()))),
        Event::Inbound(Inbound::Response { req, kind: Asked::Run, outcome, .. }) => shared.hear(WebHeard::Ran { req, result: outcome }),
        Event::Inbound(Inbound::Response { req, kind: Asked::List, outcome, .. }) => match outcome.map(serde_json::from_value) {
            Ok(Ok(catalogue)) => shared.hear(WebHeard::Catalogue { req, result: Ok(catalogue) }),
            Err(failure) => shared.hear(WebHeard::Catalogue { req, result: Err(failure) }),
            // A catalogue that does not read breaks the protocol, as on the desktop.
            Ok(Err(e)) => {
                let reason = format!("its catalogue does not read: {e}");
                let _: Inbound<AnyGuestRequest, AnyGuestNote, Asked, std::convert::Infallible> = peer.protocol_error(&reason);
                shared.hear(WebHeard::Catalogue { req, result: Err(session::ended(&reason)) });
                shared.say(Said::Ended(serial, reason));
            }
        },
        Event::Inbound(Inbound::Response { kind: Asked::Look, outcome: Err(failure), .. }) => {
            log::warn!("dock: {TITLE} kept its own look: {failure}")
        }
        Event::Inbound(Inbound::Response { kind: Asked::Keys, outcome, .. }) => match outcome {
            Ok(taken) => log::info!("dock: {TITLE} follows SolidCraft's keys: {taken}"),
            Err(failure) => log::warn!("dock: {TITLE} kept its own keys: {failure}"),
        },
        Event::Inbound(Inbound::Response { kind: Asked::Look, outcome: Ok(_), .. }) => {}
        Event::Inbound(Inbound::Note(AnyGuestNote::Base(GuestNote::KeyPressed(KeyPressed { action })), _)) => {
            shared.hear(WebHeard::KeyPressed(action))
        }
        Event::Inbound(Inbound::Note(AnyGuestNote::Base(GuestNote::Modified(modified)), _)) => shared.hear(WebHeard::Modified(modified.modified)),
        Event::Inbound(Inbound::Response { req, kind: Asked::Save, outcome, .. }) => {
            let outcome = outcome.and_then(|value| serde_json::from_value::<SaveOutcome>(value).map_err(Failure::unwritable));
            shared.hear(WebHeard::Saved { req, outcome });
        }
        Event::Expired(Expired { req, kind, failure, .. }) => shared.unanswered(req, kind, failure),
        Event::Inbound(Inbound::Progress(progress)) => {
            log::info!("dock: {TITLE}'s work on request {}: {} of {:?}", progress.req, progress.done, progress.total);
            shared.hear(WebHeard::Progress(progress));
        }
        Event::Inbound(Inbound::Request { req, request: AnyGuestRequest::Commands(request) }) => {
            let answer = match offered.take(req, request) {
                Taken::Answer(answer) => answer,
                Taken::Run(run) => Err(commands::unknown(&run.name)),
            };
            offered.answered(req);
            if let Err(e) = peer.answer(req, answer) {
                log::warn!("dock: {TITLE}'s request {req} was not answered: {e}");
            }
        }
        // The user's ask from inside FieldCraft; its own window closed means back in, as on the
        // desktop. SolidCraft decides.
        Event::Inbound(Inbound::Note(AnyGuestNote::Undock(undock::GuestNote::Wanted(undock::Wanted { docked })), _)) => {
            shared.hear(WebHeard::MoveWanted { docked });
        }
        Event::Inbound(Inbound::Note(AnyGuestNote::Undock(undock::GuestNote::Closed(Empty {})), _)) => {
            shared.hear(WebHeard::MoveWanted { docked: true })
        }
        Event::Inbound(Inbound::Ended { reason, unanswered }) => {
            log::info!("dock: {TITLE}'s session ended: {reason}");
            shared.ended(&reason, unanswered);
            shared.say(Said::Ended(serial, reason));
        }
        // The web presentation's own messages come with its feature.
        Event::Inbound(_) | Event::Welcome(_) => {}
    });
    started.map_err(|e| log::warn!("dock: the session did not start: {e}")).ok()
}

impl Shared {
    fn say(&self, said: Said) {
        self.said.borrow_mut().push(said);
        self.ctx.request_repaint();
    }

    fn hear(&self, heard: WebHeard) {
        self.heard.borrow_mut().push(heard);
        self.ctx.request_repaint();
    }

    /// Request `req`, asked as `kind`, will not be answered: its asker hears `failure`.
    fn unanswered(&self, req: u64, kind: Asked, failure: Failure) {
        match kind {
            Asked::Close => self.say(Said::Closed),
            Asked::Run => self.hear(WebHeard::Ran { req, result: Err(failure) }),
            Asked::List => self.hear(WebHeard::Catalogue { req, result: Err(failure) }),
            Asked::Save => self.hear(WebHeard::Saved { req, outcome: Err(failure) }),
            Asked::Move => self.say(Said::Moved(req, Err(failure))),
            Asked::Look | Asked::Keys => log::warn!("dock: {TITLE} did not answer {kind:?}: {failure}"),
        }
    }

    /// The session ended for `reason` with these requests open.
    fn ended(&self, reason: &str, unanswered: Vec<(u64, Asked)>) {
        for (req, kind) in unanswered {
            self.unanswered(req, kind, session::ended(reason));
        }
    }

    /// The serial of a session about to start.
    fn next_serial(&self) -> u64 {
        self.serial.set(self.serial.get() + 1);
        self.serial.get()
    }
}

impl Hosted {
    /// Act through the running session's peer; `None` when it does not run.
    fn with_peer<T>(&self, act: impl FnOnce(&mut Peer) -> T) -> Option<T> {
        self.session.borrow().as_ref().and_then(|session| session.with_peer(act))
    }

    /// `page`, which the session `id` moves to: its bootstrap hands it the move's end `take`.
    fn resuming(page: Page, shared: &Rc<Shared>, id: String, take: MessagePort) -> Result<Hosted, String> {
        let session = Rc::new(RefCell::new(None));
        let serial = Rc::new(Cell::new(0));
        let (held, numbered, shared) = (Rc::clone(&session), Rc::clone(&serial), Rc::clone(shared));
        let bootstrap = HostBootstrap::resuming(page.window()?, guest_origin()?, id.clone(), take, move |halves, token| {
            log::info!("dock: {TITLE}'s new page holds the moving session's port");
            numbered.set(shared.next_serial());
            *held.borrow_mut() = hosted(halves, token, Rc::clone(&shared), numbered.get(), Some(id));
        })
        .map_err(|e| e.to_string())?;
        Ok(Hosted { page, _bootstrap: bootstrap, session, serial, sent: Rc::default() })
    }
}

impl Dock {
    /// Act through the running session's peer.
    fn ask(&self, act: impl FnOnce(&mut Peer) -> craft_dock::Result<u64>) -> Result<u64, String> {
        let docked = self.docked.borrow();
        match docked.as_ref().and_then(|docked| docked.hosted.with_peer(act)) {
            Some(result) => result.map_err(|e| e.to_string()),
            None => Err(format!("{TITLE} is not docked")),
        }
    }

    /// The docking of the window whose context is `ctx`.
    pub fn new(ctx: egui::Context) -> Dock {
        let shared = Shared {
            panel: Cell::default(),
            said: RefCell::default(),
            heard: RefCell::default(),
            ctx,
            dockings: Cell::new(0),
            serial: Cell::new(0),
            session_id: RefCell::new(None),
        };
        Dock { docked: RefCell::new(None), shared: Rc::new(shared), left: RefCell::new(None) }
    }

    /// Act on what the sessions said: a closed guest's page goes; a session that ended is docked
    /// again once, on a fresh page; after that, or when its own window closed, FieldCraft has left.
    /// A move is carried on, finished or undone.
    fn settle(&self) {
        self.notice_closed_windows();
        let said = std::mem::take(&mut *self.shared.said.borrow_mut());
        for said in said {
            let mut slot = self.docked.borrow_mut();
            let Some(docked) = slot.as_mut() else { continue };
            let moving_serial = docked.moving.as_ref().map(|moving| moving.to.serial.get());
            match said {
                Said::Welcomed(serial) if moving_serial == Some(serial) => self.offer(docked),
                Said::Welcomed(_) => {}
                Said::Moved(req, result) if docked.moving.as_ref().is_some_and(|moving| moving.req == req) => match result {
                    Ok(()) => self.finish_move(docked),
                    Err(failure) => self.undo_move(docked, failure),
                },
                // The answer to a move already undone.
                Said::Moved(..) => {}
                Said::Closed => {
                    log::info!("dock: {TITLE} closed, its page removed");
                    *slot = None;
                }
                Said::Ended(serial, reason) if moving_serial == Some(serial) => self.undo_move(docked, session::ended(&reason)),
                // A session moved away from says nothing more.
                Said::Ended(serial, _) if serial != docked.hosted.serial.get() => {}
                Said::Ended(..) if docked.closing => *slot = None,
                Said::Ended(_, reason) if docked.hosted.page.is_window() => {
                    log::info!("dock: {TITLE}'s own window was closed: {reason}");
                    *slot = None;
                    *self.left.borrow_mut() = Some("its window was closed".to_owned());
                }
                Said::Ended(_, reason) if self.shared.dockings.get() >= DOCKINGS => {
                    *slot = None;
                    *self.left.borrow_mut() = Some(reason);
                }
                Said::Ended(..) => {
                    if let Page::Frame(frame) = &docked.hosted.page {
                        log::info!("dock: loading {TITLE}'s page again, to dock it again");
                        frame.reload();
                    }
                }
            }
        }
    }

    /// A window of FieldCraft's that the user closed ends its session now: the session's liveness
    /// would say so only after its pings go unanswered.
    fn notice_closed_windows(&self) {
        let docked = self.docked.borrow();
        let Some(docked) = docked.as_ref() else { return };
        if docked.hosted.page.closed() {
            self.shared.say(Said::Ended(docked.hosted.serial.get(), "its window was closed".to_owned()));
        }
        if let Some(moving) = docked.moving.as_ref().filter(|moving| moving.to.page.closed()) {
            self.shared.say(Said::Moved(moving.req, Err(Failure::refused(codes::UNDOCK_REFUSED, "its new window was closed"))));
        }
    }

    /// The page the session moves to runs: offer the page it leaves the move's end, over which it
    /// sends the guest's state.
    fn offer(&self, docked: &mut Docked) {
        let Some(port) = docked.moving.as_mut().and_then(|moving| moving.offer.take()) else { return };
        let offered = docked.hosted.page.window().and_then(|window| offer_move(&window, &guest_origin()?, &port).map_err(|e| e.to_string()));
        if let Err(e) = offered {
            self.undo_move(docked, Failure::refused(codes::UNDOCK_REFUSED, format!("the move was not offered: {e}")));
        }
    }

    /// The page the session left answered the move: the new page's session is the session, and the
    /// old page goes.
    fn finish_move(&self, docked: &mut Docked) {
        let Some(Moving { to, req, .. }) = docked.moving.take() else { return };
        // Dropping the old page's session first: nothing it says from now on is heard.
        let left = std::mem::replace(&mut docked.hosted, to);
        drop(left);
        // A page a session moved to is not docked again by itself: the state it took cannot come again.
        self.shared.dockings.set(DOCKINGS);
        log::info!("dock: {TITLE} moved {}", if docked.hosted.page.is_window() { "into a window of its own" } else { "back into this page" });
        self.shared.hear(WebHeard::Moved { req, result: Ok(()) });
    }

    /// The move did not happen, for `failure`: its new page goes and the session stays where it
    /// was; the page it would have left is asked to stop moving.
    fn undo_move(&self, docked: &mut Docked, failure: Failure) {
        let Some(Moving { req, .. }) = docked.moving.take() else { return };
        log::warn!("dock: {TITLE} did not move: {failure}");
        if let Some(Err(e)) = docked.hosted.with_peer(|peer| peer.cancel(req)) {
            log::info!("dock: the move was not cancelled: {e}");
        }
        self.shared.hear(WebHeard::Moved { req, result: Err(failure) });
    }

    /// Move the session to the page `to` makes, asking the page it leaves with `request`.
    fn start_move(&self, to: impl FnOnce() -> Result<Page, String>, request: AnyHostRequest) -> Result<u64, String> {
        self.settle();
        let mut slot = self.docked.borrow_mut();
        let docked = slot.as_mut().ok_or_else(|| format!("{TITLE} is not open"))?;
        if docked.moving.is_some() {
            return Err(format!("{TITLE} is moving already"));
        }
        if docked.closing || docked.hosted.with_peer(|peer| peer.speaks(UNDOCK)) != Some(true) {
            return Err(format!("{TITLE} cannot move here"));
        }
        let id = self.shared.session_id.borrow().clone().ok_or_else(|| format!("{TITLE} has not said hello"))?;
        let (offer, take) = moving::channel().map_err(|e| e.to_string())?;
        let to = Hosted::resuming(to()?, &self.shared, id, take)?;
        let asked = docked.hosted.with_peer(|peer| peer.request(Asked::Move, &request, Some(MOVE_WITHIN)));
        let req = asked.ok_or_else(|| format!("{TITLE} is not docked"))?.map_err(|e| e.to_string())?;
        docked.moving = Some(Moving { to, offer: Some(offer), req });
        Ok(req)
    }
}

impl solidcraft_ui_egui::dock_workspace::WebDock for Dock {
    fn save(&self) -> Result<u64, String> {
        self.ask(|peer| {
            if !peer.speaks(DOCUMENT) {
                return Err(craft_dock::Error(format!("{TITLE} does not save with SolidCraft (feature `document`)")));
            }
            peer.request(Asked::Save, &HostRequest::Save(session::Empty {}), None)
        })
    }

    fn share(&self, look: &Look, bindings: &Bindings) {
        let docked = self.docked.borrow();
        let Some(hosted) = docked.as_ref().map(|docked| &docked.hosted) else { return };
        let mut sent = hosted.sent.borrow_mut();
        // Each goes once the guest's hello agreed its feature; the next frame tries again.
        hosted.with_peer(|peer| {
            sent.give_look(peer, Asked::Look, look);
            sent.give_keys(peer, Asked::Keys, bindings);
        });
    }

    fn open(&self) -> Result<(), String> {
        self.settle();
        if self.docked.borrow().is_some() {
            return Ok(());
        }
        self.left.borrow_mut().take();
        self.shared.dockings.set(0);
        self.shared.session_id.borrow_mut().take();
        let body = web_sys::window().and_then(|w| w.document()).and_then(|d| d.body()).ok_or("the page has no body")?;
        let frame = GuestFrame::open(&body, FIELDCRAFT_URL, TITLE).map_err(|e| e.to_string())?;
        let session = Rc::new(RefCell::new(None));
        let serial = Rc::new(Cell::new(0));
        let sent = Rc::new(RefCell::new(Sent::default()));
        let (held, numbered, given, shared) = (Rc::clone(&session), Rc::clone(&serial), Rc::clone(&sent), Rc::clone(&self.shared));
        let guest_window = frame.window().map_err(|e| e.to_string())?;
        let bootstrap = HostBootstrap::listen(guest_window, frame.origin().clone(), DOCKINGS, move |halves, token| {
            shared.dockings.set(shared.dockings.get() + 1);
            log::info!("dock: {TITLE}'s page holds the docking's port (docking {} of {DOCKINGS})", shared.dockings.get());
            // A page loaded again replaces the session of the one before: that one ends, its open
            // requests failed, and the new one is given the look and keys afresh.
            let before: Option<Session> = held.borrow_mut().take();
            let ended = before.and_then(|before| before.with_peer(|peer| peer.end(PAGE_LOADED_AGAIN)));
            if let Some(Inbound::<AnyGuestRequest, AnyGuestNote, Asked, std::convert::Infallible>::Ended { reason, unanswered }) = ended {
                shared.ended(&reason, unanswered);
            }
            *given.borrow_mut() = Sent::default();
            numbered.set(shared.next_serial());
            *held.borrow_mut() = hosted(halves, token, Rc::clone(&shared), numbered.get(), None);
        })
        .map_err(|e| e.to_string())?;
        let hosted = Hosted { page: Page::Frame(frame), _bootstrap: bootstrap, session, serial, sent };
        *self.docked.borrow_mut() = Some(Docked { hosted, closing: false, moving: None });
        Ok(())
    }

    fn state(&self) -> WebDockState {
        match (&*self.docked.borrow(), &*self.left.borrow()) {
            (Some(docked), _) if !docked.closing => WebDockState::Open,
            (_, Some(reason)) => WebDockState::Left(reason.clone()),
            _ => WebDockState::Closed,
        }
    }

    fn update(&self) {
        self.settle();
    }

    fn place(&self, [x, y, width, height]: [f32; 4], scale: f32, dark: bool) {
        let size = Size { width: (width * scale).round() as u32, height: (height * scale).round() as u32 };
        let panel = &self.shared.panel;
        panel.set(Panel { size, scale, dark, ..panel.get() });
        if let Some(docked) = self.docked.borrow_mut().as_mut() {
            for frame in frames(docked) {
                if let Err(e) = frame.place(page_rect([x, y, width, height])) {
                    log::warn!("dock: {e}");
                }
            }
        }
    }

    fn cover(&self, overlays: &[[f32; 4]], modal: bool) {
        let holes: Vec<PageRect> = overlays.iter().copied().map(page_rect).collect();
        if let Some(docked) = self.docked.borrow_mut().as_mut() {
            for frame in frames(docked) {
                if let Err(e) = frame.clip(&holes, !modal) {
                    log::warn!("dock: {e}");
                }
            }
        }
    }

    fn show(&self, shown: bool) {
        let panel = &self.shared.panel;
        panel.set(Panel { shown, ..panel.get() });
        let mut docked = self.docked.borrow_mut();
        let Some(docked) = docked.as_mut() else { return };
        // A page moving out is hidden from the moment it is asked, so nothing is done in it that the
        // move would not carry; a page moving in shows once the session is its.
        let moving_out = docked.moving.as_ref().is_some_and(|moving| moving.to.page.is_window());
        if let Page::Frame(frame) = &mut docked.hosted.page
            && let Err(e) = frame.show(shown && !moving_out)
        {
            log::warn!("dock: {e}");
        }
    }

    fn undocked(&self) -> bool {
        self.docked
            .borrow()
            .as_ref()
            .is_some_and(|docked| docked.hosted.page.is_window() || docked.moving.as_ref().is_some_and(|moving| moving.to.page.is_window()))
    }

    fn movable(&self) -> bool {
        self.docked
            .borrow()
            .as_ref()
            .is_some_and(|docked| !docked.closing && docked.moving.is_none() && docked.hosted.with_peer(|peer| peer.speaks(UNDOCK)) == Some(true))
    }

    fn undock(&self) -> Result<u64, String> {
        if self.docked.borrow().as_ref().is_some_and(|docked| docked.hosted.page.is_window()) {
            return Err(format!("{TITLE} is in its own window already"));
        }
        let Panel { size, scale, shown, .. } = self.shared.panel.get();
        let req = self.start_move(
            || {
                let window = web_sys::window().ok_or("no window")?;
                // The size of the panel it leaves, in CSS pixels; the browser places the window.
                let css = |pixels: u32| (f64::from(pixels) / f64::from(scale.max(f32::EPSILON))).round();
                let features = format!("popup,width={},height={}", css(size.width), css(size.height));
                match window.open_with_url_and_target_and_features(FIELDCRAFT_URL, "", &features) {
                    Ok(Some(opened)) => Ok(Page::Window(OwnWindow(opened))),
                    Ok(None) => Err("the browser blocked its window: allow pop-up windows for this site".to_owned()),
                    Err(e) => Err(format!("the browser did not open its window: {e:?}")),
                }
            },
            AnyHostRequest::Undock(undock::HostRequest::Out(undock::Out { rect: None })),
        )?;
        // The panel shows SolidCraft's own view from now on.
        self.show(shown);
        Ok(req)
    }

    fn dock(&self) -> Result<u64, String> {
        if !self.docked.borrow().as_ref().is_some_and(|docked| docked.hosted.page.is_window()) {
            return Err(format!("{TITLE} is docked already"));
        }
        self.start_move(
            || {
                let body = web_sys::window().and_then(|w| w.document()).and_then(|d| d.body()).ok_or("the page has no body")?;
                GuestFrame::open(&body, FIELDCRAFT_URL, TITLE).map(Page::Frame).map_err(|e| e.to_string())
            },
            AnyHostRequest::Undock(undock::HostRequest::In(Empty {})),
        )
    }

    fn run(&self, run: Run, timeout: Duration) -> Result<u64, String> {
        self.ask(|peer| peer.request(Asked::Run, &commands::Request::Run(run), Some(timeout)))
    }

    fn list_commands(&self, timeout: Duration) -> Result<u64, String> {
        self.ask(|peer| peer.request(Asked::List, &commands::Request::List(session::Empty {}), Some(timeout)))
    }

    fn cancel_within(&self, req: u64, grace: Duration) -> Result<(), String> {
        self.ask(|peer| peer.cancel_within(req, grace).map(|_| req)).map(|_| ())
    }

    fn take_heard(&self) -> Vec<WebHeard> {
        std::mem::take(&mut *self.shared.heard.borrow_mut())
    }

    fn close(&self) {
        self.settle();
        let mut slot = self.docked.borrow_mut();
        let Some(docked) = slot.as_mut() else { return };
        self.undo_move(docked, session::ended("FieldCraft was closed"));
        let asked = docked.hosted.with_peer(|peer| peer.session_request(Asked::Close, CLOSE, Some(CLOSE_GRACE)));
        match asked {
            Some(Ok(_)) => {
                docked.closing = true;
                if let Page::Frame(frame) = &mut docked.hosted.page
                    && let Err(e) = frame.show(false)
                {
                    log::warn!("dock: {e}");
                }
            }
            // No session to ask (the page never docked, or its session ended): nothing to keep.
            Some(Err(_)) | None => *slot = None,
        }
    }
}

/// The `iframe`s of a docking: its page's, and a page the session moves back into (placed with the
/// panel, so it shows in place once the move is done).
fn frames(docked: &mut Docked) -> impl Iterator<Item = &mut GuestFrame> {
    let moving = docked.moving.as_mut().map(|moving| &mut moving.to.page);
    [Some(&mut docked.hosted.page), moving].into_iter().flatten().filter_map(|page| match page {
        Page::Frame(frame) => Some(frame),
        Page::Window(_) => None,
    })
}

/// `[x, y, width, height]` in CSS pixels as a rectangle of the page.
fn page_rect([x, y, width, height]: [f32; 4]) -> PageRect {
    PageRect { x: x.into(), y: y.into(), width: width.into(), height: height.into() }
}
