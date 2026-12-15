//! FieldCraft docked in the browser (docs/docking-protocol.md, "Transport › Web", "Web: the
//! iframe"): FieldCraft's own web app in an `iframe` over the Simulation workspace, handed the
//! docking's port and token when its page asks, and the session run over that port.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_dock::commands::{self, Run, Taken};
use craft_dock::envelope::{Expired, Failure};
use craft_dock::handoff::Sent;
use craft_dock::iframe::{GuestFrame, PageRect};
use craft_dock::protocol::{
    AnyGuestNote, AnyGuestRequest, Bindings, COMMANDS, DOCUMENT, Display, GuestNote, HostRequest, IFRAME, KEYS, KeyPressed, LOOK, Look, SaveOutcome,
    Size, WelcomeFields, fields_of,
};
use craft_dock::session::web::Token;
use craft_dock::session::web::bootstrap::{Halves, HostBootstrap, random_token};
use craft_dock::session::web::page::{Event, PageSession};
use craft_dock::session::{self, AppInfo, CLOSE, CLOSE_GRACE, CORE, Features, Inbound, Welcome};
use solidcraft_ui_egui::dock_workspace::{WebDockState, WebHeard};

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
/// commands, SolidCraft's look and keys for it, and its saves with SolidCraft's.
const FEATURES: &[(&str, u32)] = &[CORE, IFRAME, COMMANDS, LOOK, KEYS, DOCUMENT];

/// How many times one `iframe` is docked: once, and once again after its page loaded again
/// (docs/docking-protocol.md, "Session › Web token").
const DOCKINGS: usize = 2;

/// Why the session of a page that loaded again ended.
const PAGE_LOADED_AGAIN: &str = "its page loaded again";

/// What the host asks the guest.
#[derive(Clone, Copy, Debug)]
enum Asked {
    Close,
    Run,
    List,
    Look,
    Keys,
    Save,
}

type Session = PageSession<AnyGuestRequest, AnyGuestNote, Asked>;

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

/// What a session said, acted on outside it (a session cannot remove its own `iframe`).
enum Said {
    /// The session ended, and why.
    Ended(String),
    /// The guest answered `session.close`, or did not in time.
    Closed,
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
}

/// The browser's docking of FieldCraft (`solidcraft_ui_egui::dock_workspace::WebDock`).
pub struct Dock {
    docked: RefCell<Option<Docked>>,
    shared: Rc<Shared>,
    /// Why FieldCraft left, once its sessions ended and docking it again failed.
    left: RefCell<Option<String>>,
}

struct Docked {
    frame: GuestFrame,
    _bootstrap: HostBootstrap,
    session: Rc<RefCell<Option<Session>>>,
    /// The look and keys this session was given (features `look`, `keys`); a page loaded again
    /// starts a session that is given them again.
    sent: Rc<RefCell<Sent>>,
    /// `session.close` was sent: the `iframe` goes at the answer, the session's end or the grace.
    closing: bool,
}

/// A session over the page's port: the guest's hello answered with the panel as it is.
fn hosted(halves: Halves, token: Token, shared: Rc<Shared>) -> Option<Session> {
    let (tx, rx) = halves;
    let peer = session::Peer::awaiting_hello_with_token(tx, token, random_token);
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
                    shared.say(Said::Ended(reason));
                    return;
                }
            };
            let Panel { size, scale, dark, shown } = shared.panel.get();
            let display = Display { size, scale, dark, shown, adapter: None };
            let app = AppInfo::new("SolidCraft", env!("CARGO_PKG_VERSION"));
            let welcome = fields_of(&WelcomeFields { display }).map(|fields| Welcome { app, features: agreed.clone(), fields });
            match welcome.and_then(|welcome| peer.agree(req, agreed, &welcome)) {
                Ok(()) => log::info!("dock: docked {} over the page's port", hello.app),
                Err(e) => log::warn!("dock: the welcome was not sent: {e}"),
            }
        }
        Event::Inbound(Inbound::Response { kind: Asked::Close, .. }) => shared.say(Said::Closed),
        Event::Inbound(Inbound::Response { req, kind: Asked::Run, outcome, .. }) => shared.hear(WebHeard::Ran { req, result: outcome }),
        Event::Inbound(Inbound::Response { req, kind: Asked::List, outcome, .. }) => match outcome.map(serde_json::from_value) {
            Ok(Ok(catalogue)) => shared.hear(WebHeard::Catalogue { req, result: Ok(catalogue) }),
            Err(failure) => shared.hear(WebHeard::Catalogue { req, result: Err(failure) }),
            // A catalogue that does not read breaks the protocol, as on the desktop.
            Ok(Err(e)) => {
                let reason = format!("its catalogue does not read: {e}");
                let _: Inbound<AnyGuestRequest, AnyGuestNote, Asked, std::convert::Infallible> = peer.protocol_error(&reason);
                shared.hear(WebHeard::Catalogue { req, result: Err(session::ended(&reason)) });
                shared.say(Said::Ended(reason));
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
        Event::Inbound(Inbound::Ended { reason, unanswered }) => {
            log::info!("dock: {TITLE}'s session ended: {reason}");
            shared.ended(&reason, unanswered);
            shared.say(Said::Ended(reason));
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
            Asked::Look | Asked::Keys => log::warn!("dock: {TITLE} did not answer {kind:?}: {failure}"),
        }
    }

    /// The session ended for `reason` with these requests open.
    fn ended(&self, reason: &str, unanswered: Vec<(u64, Asked)>) {
        for (req, kind) in unanswered {
            self.unanswered(req, kind, session::ended(reason));
        }
    }
}

impl Dock {
    /// Act through the running session's peer.
    fn ask(&self, act: impl FnOnce(&mut session::Peer<craft_dock::transport::web::Sender, Asked>) -> craft_dock::Result<u64>) -> Result<u64, String> {
        let docked = self.docked.borrow();
        let session = docked.as_ref().map(|docked| docked.session.borrow());
        let asked = session.as_ref().and_then(|session| session.as_ref()).and_then(|session| session.with_peer(act));
        match asked {
            Some(result) => result.map_err(|e| e.to_string()),
            None => Err(format!("{TITLE} is not docked")),
        }
    }

    /// The docking of the window whose context is `ctx`.
    pub fn new(ctx: egui::Context) -> Dock {
        let shared = Shared { panel: Cell::default(), said: RefCell::default(), heard: RefCell::default(), ctx, dockings: Cell::new(0) };
        Dock { docked: RefCell::new(None), shared: Rc::new(shared), left: RefCell::new(None) }
    }

    /// Act on what the sessions said: a closed guest's `iframe` goes; a session that ended is
    /// docked again once, on a fresh page; after that FieldCraft has left.
    fn settle(&self) {
        let said = std::mem::take(&mut *self.shared.said.borrow_mut());
        for said in said {
            let mut docked = self.docked.borrow_mut();
            match said {
                Said::Closed => {
                    log::info!("dock: {TITLE} closed, its page removed");
                    *docked = None;
                }
                Said::Ended(_) if docked.as_ref().is_some_and(|d| d.closing) => *docked = None,
                Said::Ended(reason) if self.shared.dockings.get() >= DOCKINGS => {
                    *docked = None;
                    *self.left.borrow_mut() = Some(reason);
                }
                Said::Ended(_) => {
                    if let Some(docked) = docked.as_ref() {
                        log::info!("dock: loading {TITLE}'s page again, to dock it again");
                        docked.frame.reload();
                    }
                }
            }
        }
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
        let Some(docked) = docked.as_ref() else { return };
        let session = docked.session.borrow();
        let Some(session) = session.as_ref() else { return };
        let mut sent = docked.sent.borrow_mut();
        // Each goes once the guest's hello agreed its feature; the next frame tries again.
        session.with_peer(|peer| {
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
        let body = web_sys::window().and_then(|w| w.document()).and_then(|d| d.body()).ok_or("the page has no body")?;
        let frame = GuestFrame::open(&body, FIELDCRAFT_URL, TITLE).map_err(|e| e.to_string())?;
        let session = Rc::new(RefCell::new(None));
        let held = Rc::clone(&session);
        let sent = Rc::new(RefCell::new(Sent::default()));
        let given = Rc::clone(&sent);
        let shared = Rc::clone(&self.shared);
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
            *held.borrow_mut() = hosted(halves, token, Rc::clone(&shared));
        })
        .map_err(|e| e.to_string())?;
        *self.docked.borrow_mut() = Some(Docked { frame, _bootstrap: bootstrap, session, sent, closing: false });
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
        if let Some(docked) = self.docked.borrow_mut().as_mut()
            && let Err(e) = docked.frame.place(page_rect([x, y, width, height]))
        {
            log::warn!("dock: {e}");
        }
    }

    fn cover(&self, overlays: &[[f32; 4]], modal: bool) {
        let holes: Vec<PageRect> = overlays.iter().copied().map(page_rect).collect();
        if let Some(docked) = self.docked.borrow_mut().as_mut()
            && let Err(e) = docked.frame.clip(&holes, !modal)
        {
            log::warn!("dock: {e}");
        }
    }

    fn show(&self, shown: bool) {
        let panel = &self.shared.panel;
        panel.set(Panel { shown, ..panel.get() });
        if let Some(docked) = self.docked.borrow_mut().as_mut()
            && let Err(e) = docked.frame.show(shown)
        {
            log::warn!("dock: {e}");
        }
    }

    fn run(&self, run: Run, timeout: std::time::Duration) -> Result<u64, String> {
        self.ask(|peer| peer.request(Asked::Run, &commands::Request::Run(run), Some(timeout)))
    }

    fn list_commands(&self, timeout: std::time::Duration) -> Result<u64, String> {
        self.ask(|peer| peer.request(Asked::List, &commands::Request::List(session::Empty {}), Some(timeout)))
    }

    fn cancel_within(&self, req: u64, grace: std::time::Duration) -> Result<(), String> {
        self.ask(|peer| peer.cancel_within(req, grace).map(|_| req)).map(|_| ())
    }

    fn take_heard(&self) -> Vec<WebHeard> {
        std::mem::take(&mut *self.shared.heard.borrow_mut())
    }

    fn close(&self) {
        self.settle();
        let mut slot = self.docked.borrow_mut();
        let Some(docked) = slot.as_mut() else { return };
        let session = docked.session.borrow();
        let asked = session.as_ref().and_then(|session| session.with_peer(|peer| peer.session_request(Asked::Close, CLOSE, Some(CLOSE_GRACE))));
        drop(session);
        match asked {
            Some(Ok(_)) => {
                docked.closing = true;
                if let Err(e) = docked.frame.show(false) {
                    log::warn!("dock: {e}");
                }
            }
            // No session to ask (the page never docked, or its session ended): nothing to keep.
            Some(Err(_)) | None => *slot = None,
        }
    }
}

/// `[x, y, width, height]` in CSS pixels as a rectangle of the page.
fn page_rect([x, y, width, height]: [f32; 4]) -> PageRect {
    PageRect { x: x.into(), y: y.into(), width: width.into(), height: height.into() }
}
