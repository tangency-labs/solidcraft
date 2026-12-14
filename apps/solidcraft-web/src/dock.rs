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
use craft_dock::session::{self, AppInfo, CORE, Features, Inbound, Welcome};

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

type Session = PageSession<AnyGuestRequest, AnyGuestNote, ()>;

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

/// The browser's docking of FieldCraft (`solidcraft_ui_egui::dock_workspace::WebDock`).
#[derive(Default)]
pub struct Dock {
    docked: RefCell<Option<Docked>>,
    panel: Rc<Cell<Panel>>,
    /// The session ended (the guest refused for its token, gone, closed): its `iframe` goes at
    /// the next call, outside the session that said so.
    ended: Rc<Cell<bool>>,
}

struct Docked {
    frame: GuestFrame,
    _bootstrap: HostBootstrap,
    /// The session over the page's port, once it asked for it.
    _session: Rc<RefCell<Option<Session>>>,
}

/// The session's start: the guest's hello, answered with the panel as it is.
fn hosted(halves: Halves, token: Token, panel: Rc<Cell<Panel>>, ended: Rc<Cell<bool>>) -> Option<Session> {
    let (tx, rx) = halves;
    let peer = session::Peer::awaiting_hello_with_token(tx, token, random_token);
    let ours: Features = FEATURES.iter().map(|(name, version)| ((*name).to_owned(), *version)).collect();
    let started = Session::host(peer, rx, move |peer, event| match event {
        Event::Inbound(Inbound::Hello { req, hello }) => {
            let agreed = match session::accept(&hello, &ours, &[IFRAME]) {
                Ok(agreed) => agreed,
                Err(failure) => {
                    log::warn!("dock: {} refused: {failure}", hello.app);
                    let _: Inbound<AnyGuestRequest, AnyGuestNote, (), std::convert::Infallible> = peer.refuse(req, failure);
                    ended.set(true);
                    return;
                }
            };
            let Panel { size, scale, dark, shown } = panel.get();
            let display = Display { size, scale, dark, shown, adapter: None };
            let app = AppInfo::new("SolidCraft", env!("CARGO_PKG_VERSION"));
            let welcome = fields_of(&WelcomeFields { display }).map(|fields| Welcome { app, features: agreed.clone(), fields });
            match welcome.and_then(|welcome| peer.agree(req, agreed, &welcome)) {
                Ok(()) => log::info!("dock: docked {} over the page's port", hello.app),
                Err(e) => log::warn!("dock: the welcome was not sent: {e}"),
            }
        }
        Event::Inbound(Inbound::Ended { reason, .. }) => {
            log::info!("dock: {TITLE}'s session ended: {reason}");
            ended.set(true);
        }
        // The web presentation's own messages come with its feature.
        Event::Inbound(_) | Event::Welcome(_) => {}
    });
    started.map_err(|e| log::warn!("dock: the session did not start: {e}")).ok()
}

impl Dock {
    /// Remove the `iframe` of a session that ended, which ends its page.
    fn reap(&self) {
        if self.ended.replace(false) {
            self.docked.borrow_mut().take();
        }
    }
}

impl solidcraft_ui_egui::dock_workspace::WebDock for Dock {
    fn open(&self) -> Result<(), String> {
        self.reap();
        if self.docked.borrow().is_some() {
            return Ok(());
        }
        let body = web_sys::window().and_then(|w| w.document()).and_then(|d| d.body()).ok_or("the page has no body")?;
        let frame = GuestFrame::open(&body, FIELDCRAFT_URL, TITLE).map_err(|e| e.to_string())?;
        let session = Rc::new(RefCell::new(None));
        let held = Rc::clone(&session);
        let panel = Rc::clone(&self.panel);
        let ended = Rc::clone(&self.ended);
        let guest_window = frame.window().map_err(|e| e.to_string())?;
        let bootstrap = HostBootstrap::listen(guest_window, frame.origin().clone(), move |halves, token| {
            log::info!("dock: {TITLE}'s page holds the docking's port");
            *held.borrow_mut() = hosted(halves, token, panel, ended);
        })
        .map_err(|e| e.to_string())?;
        *self.docked.borrow_mut() = Some(Docked { frame, _bootstrap: bootstrap, _session: session });
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.reap();
        self.docked.borrow().is_some()
    }

    fn place(&self, [x, y, width, height]: [f32; 4], scale: f32, dark: bool) {
        let size = Size { width: (width * scale).round() as u32, height: (height * scale).round() as u32 };
        self.panel.set(Panel { size, scale, dark, ..self.panel.get() });
        if let Some(docked) = self.docked.borrow_mut().as_mut()
            && let Err(e) = docked.frame.place(PageRect { x: x.into(), y: y.into(), width: width.into(), height: height.into() })
        {
            log::warn!("dock: {e}");
        }
    }

    fn show(&self, shown: bool) {
        self.panel.set(Panel { shown, ..self.panel.get() });
        if let Some(docked) = self.docked.borrow_mut().as_mut()
            && let Err(e) = docked.frame.show(shown)
        {
            log::warn!("dock: {e}");
        }
    }
}
