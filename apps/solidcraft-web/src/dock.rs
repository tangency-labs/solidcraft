//! FieldCraft docked in the browser (docs/docking-protocol.md, "Transport › Web", "Web: the
//! iframe"): FieldCraft's own web app in an `iframe` over the Simulation workspace, handed the
//! docking's port and token when its page asks, and the session run over that port.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_dock::iframe::{GuestFrame, PageRect};
use craft_dock::protocol::{AnyGuestNote, AnyGuestRequest, Display, IFRAME, Size, WelcomeFields, fields_of};
use craft_dock::session::web::Token;
use craft_dock::session::web::bootstrap::{Halves, HostBootstrap, random_token};
use craft_dock::session::web::page::{Event, PageSession};
use craft_dock::session::{self, AppInfo, CLOSE, CLOSE_GRACE, CORE, Features, Inbound, Welcome};
use solidcraft_ui_egui::dock_workspace::WebDockState;

/// FieldCraft's web app. A build for a local pair of servers names another with
/// `SOLIDCRAFT_WEB_FIELDCRAFT_URL`; the page's own address never chooses it, so no link can make
/// SolidCraft hand its port to another site.
const FIELDCRAFT_URL: &str = match option_env!("SOLIDCRAFT_WEB_FIELDCRAFT_URL") {
    Some(url) => url,
    None => "https://tangency-labs.github.io/fieldcraft/app/",
};

/// The `iframe`'s name for assistive technology.
const TITLE: &str = "FieldCraft";

/// What this host speaks on the web: the session and the `iframe` presentation.
const FEATURES: &[(&str, u32)] = &[CORE, IFRAME];

/// How many times one `iframe` is docked: once, and once again after its page loaded again
/// (docs/docking-protocol.md, "Session › Web token").
const DOCKINGS: usize = 2;

/// What the host asks the guest.
#[derive(Clone, Copy, Debug)]
enum Asked {
    Close,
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
    /// `session.close` was sent: the `iframe` goes at the answer, the session's end or the grace.
    closing: bool,
}

/// A session over the page's port: the guest's hello answered with the panel as it is.
fn hosted(halves: Halves, token: Token, shared: Rc<Shared>) -> Option<Session> {
    let (tx, rx) = halves;
    let peer = session::Peer::awaiting_hello_with_token(tx, token, random_token);
    let ours: Features = FEATURES.iter().map(|(name, version)| ((*name).to_owned(), *version)).collect();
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
        Event::Inbound(Inbound::Response { kind: Asked::Close, .. }) | Event::Expired(_) => shared.say(Said::Closed),
        Event::Inbound(Inbound::Ended { reason, .. }) => {
            log::info!("dock: {TITLE}'s session ended: {reason}");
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
}

impl Dock {
    /// The docking of the window whose context is `ctx`.
    pub fn new(ctx: egui::Context) -> Dock {
        let shared = Shared { panel: Cell::default(), said: RefCell::default(), ctx, dockings: Cell::new(0) };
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
        let shared = Rc::clone(&self.shared);
        let guest_window = frame.window().map_err(|e| e.to_string())?;
        let bootstrap = HostBootstrap::listen(guest_window, frame.origin().clone(), DOCKINGS, move |halves, token| {
            shared.dockings.set(shared.dockings.get() + 1);
            log::info!("dock: {TITLE}'s page holds the docking's port (docking {} of {DOCKINGS})", shared.dockings.get());
            // A page loaded again replaces the session of the one before.
            *held.borrow_mut() = hosted(halves, token, Rc::clone(&shared));
        })
        .map_err(|e| e.to_string())?;
        *self.docked.borrow_mut() = Some(Docked { frame, _bootstrap: bootstrap, session, closing: false });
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
