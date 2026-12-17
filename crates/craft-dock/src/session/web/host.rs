//! The host in the browser: the guest is its own page, in an `iframe` of the host's page or in a
//! window the host opened, and each page it runs in has a session of its own. Every feature is the
//! session's ([`HostSession`], the same as the desktop's); this is the web's link: loading the
//! guest's page, its bootstrap, placing and clipping its `iframe`, loading it again once when its
//! session ends, and moving the session between pages (docs/docking-protocol.md, "Session ›
//! Undocking"): the page the session moves to is bootstrapped resuming it, the page it leaves
//! sends the guest's state over a channel this host brokers between the two, and the old page
//! goes once the move is answered.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use wasm_bindgen::JsCast as _;
use wasm_bindgen::closure::Closure;
use web_sys::{MessagePort, Window};
use web_time::Instant;

use crate::envelope::{Envelope, Failure};
use crate::host_session::{HostConfig, HostEvent, HostSession};
use crate::iframe::{GuestFrame, PageRect, Shown};
use crate::protocol::{GuestNote, PopupsShown, Role, WEB, WEB_PRESENTATION, codes};
use crate::session::web::bootstrap::{Halves, HostBootstrap, offer_move, random_token};
use crate::session::web::page::{Driven, Driver};
use crate::session::web::{Loaded, MOVE_TARGET, Origin, Token, moving};
use crate::session::{self, CLOSE_GRACE, Peer};
use crate::transport::Received;
use crate::transport::web::{Handle, Sender};
use crate::{Error, Result};

/// How many times one `iframe` is docked: once, and once again after its page loaded again
/// (docs/docking-protocol.md, "Session › Web token").
const DOCKINGS: usize = 2;

/// Why the session of a page that loaded again ended.
const PAGE_LOADED_AGAIN: &str = "its page loaded again";

/// Where each placed part's popups are, as the guest said (`popups.shown`), in the part's points.
type Popups = Rc<RefCell<Vec<(Role, [f32; 4])>>>;

/// A session in a page, waking the host's window when the guest says something.
struct Live {
    session: HostSession<Sender>,
    wake: Rc<dyn Fn()>,
    popups: Popups,
}

impl Driven for Live {
    fn receive(&mut self, received: Received<Envelope, Handle>) {
        // The browser shows the page as it draws; of the presentation's notes, the host keeps only
        // where a part's popups are, which the page's clip lets through.
        match self.session.receive(received) {
            Some((GuestNote::PopupsShown(PopupsShown { role, rect }), _)) => {
                let mut popups = self.popups.borrow_mut();
                popups.retain(|(shown, _)| *shown != role);
                popups.extend(rect.map(|rect| (role, rect)));
            }
            Some((other, _)) => log::warn!("{} is not the iframe presentation's", crate::session::Message::name(&other)),
            None => {}
        }
        (self.wake)();
    }

    fn beat(&mut self, now: Instant) {
        self.session.beat(now);
        (self.wake)();
    }

    fn next_beat(&self) -> Option<Instant> {
        self.session.next_beat()
    }
}

/// Where a guest page is; dropping it removes the page.
enum Page {
    /// In the host page's `iframe`.
    Frame(GuestFrame),
    /// In a window of its own, which the host page opened.
    Window(OwnWindow),
}

/// A window the host page opened for the guest, closed when dropped.
struct OwnWindow(Window);

impl Drop for OwnWindow {
    fn drop(&mut self) {
        // Nothing to undo when the user has closed it already.
        let _ = self.0.close();
    }
}

impl Page {
    fn window(&self) -> Result<Window> {
        match self {
            Page::Frame(frame) => frame.window(),
            Page::Window(OwnWindow(window)) => Ok(window.clone()),
        }
    }

    fn is_window(&self) -> bool {
        matches!(self, Page::Window(_))
    }

    /// Whether the user closed its window.
    fn closed(&self) -> bool {
        matches!(self, Page::Window(OwnWindow(window)) if window.closed().unwrap_or(true))
    }
}

/// A guest page and the session over its port, once the page asked for it.
struct Hosted {
    page: Page,
    _bootstrap: HostBootstrap,
    live: Rc<RefCell<Option<Driver<Live>>>>,
    /// How many sessions this page has had: a page that loads again starts another.
    sessions: Rc<Cell<usize>>,
}

impl Hosted {
    fn with<T>(&self, act: impl FnOnce(&mut HostSession<Sender>) -> T) -> Option<T> {
        self.live.borrow().as_ref().and_then(|driver| driver.with(|live| act(&mut live.session)))
    }
}

/// The session moving to another page: that page, the move's end the page the session leaves is
/// offered once the new page's session runs, and the request that asked the old page to move.
struct Moving {
    to: Hosted,
    offer: Option<MessagePort>,
    req: u64,
}

/// A guest whose own window was closed, kept until it is shown again (docs/docking-protocol.md,
/// "Session › Undocking"): its session's id, and the state its page kept (`undock.closed`); with
/// none, it starts afresh. Bytes only: no page runs for it meanwhile.
struct Parked {
    id: Option<String>,
    kept: Option<crate::undock::Kept>,
}

/// The guest's page and its session.
struct Docked {
    hosted: Hosted,
    moving: Option<Moving>,
}

/// The guest's surfaces as the host lays them out over its page, in CSS pixels, for each page's
/// `iframe` and each new session.
#[derive(Clone, Default)]
struct Panel {
    rect: Option<PageRect>,
    /// The host's layers over the panel.
    holes: Vec<PageRect>,
    /// The device pixels in a CSS pixel: a CSS pixel is a point of the surfaces' messages.
    scale: f32,
    /// The parts placed on their own, each with the host's layers above it.
    parts: Vec<(Role, PageRect, Vec<PageRect>)>,
    interactive: bool,
    shown: bool,
    veiled: bool,
}

impl Panel {
    /// The `iframe`'s rectangle: the panel and every placed part, which the one page holds.
    fn frame(&self) -> Option<PageRect> {
        let panel = self.rect?;
        Some(self.parts.iter().fold(panel, |frame, (_, part, _)| frame.union(*part)))
    }

    /// Where the page shows: the panel and each part (with its popups, `popups`) less the host's
    /// layers above each.
    fn shown(&self, popups: &[(Role, [f32; 4])]) -> Vec<Shown> {
        let panel = self.rect.map(|rect| Shown { rect, holes: self.holes.clone() });
        let parts = self.parts.iter().flat_map(|(role, rect, holes)| {
            let popups = popups.iter().filter(move |(shown, _)| shown == role).map(|(_, [x, y, w, h])| PageRect {
                x: rect.x + f64::from(*x),
                y: rect.y + f64::from(*y),
                width: (*w).into(),
                height: (*h).into(),
            });
            std::iter::once(*rect).chain(popups).map(|rect| Shown { rect, holes: holes.clone() })
        });
        panel.into_iter().chain(parts).collect()
    }
}

/// The host in the browser.
pub struct Host {
    url: String,
    title: String,
    origin: Origin,
    config: Rc<RefCell<HostConfig>>,
    wake: Rc<dyn Fn()>,
    docked: Option<Docked>,
    panel: Panel,
    /// What happened to the pages that is not a session's (a move done or undone, the guest gone).
    events: Vec<HostEvent>,
    /// Why the guest is gone, once it is.
    exited: Option<String>,
    /// Bumped for each session the host takes as the guest's: a new one is given everything afresh.
    serial: u64,
    /// How far the guest's page has loaded, as it said before its session ([`Host::loading`]).
    loaded: Rc<Cell<Option<Loaded>>>,
    /// Where the placed parts' popups are, as the session running now said.
    popups: Popups,
    /// The guest whose window was closed, until the panel shows it again.
    parked: Option<Parked>,
}

impl Host {
    /// Load the guest's page at `url` (named `title` for assistive technology) in an `iframe` of
    /// this page, hidden until placed and shown, ready to hand it the port when it asks. `wake` is
    /// called whenever the guest said something.
    pub fn open(url: &str, title: &str, config: HostConfig, wake: impl Fn() + 'static) -> Result<Host> {
        let origin = Origin::of_url(url).map_err(|e| Error(e.to_string()))?;
        let mut host = Host {
            url: url.to_owned(),
            title: title.to_owned(),
            origin,
            config: Rc::new(RefCell::new(config)),
            wake: Rc::new(wake),
            docked: None,
            panel: Panel { interactive: true, ..Panel::default() },
            events: Vec::new(),
            exited: None,
            serial: 0,
            loaded: Rc::new(Cell::new(None)),
            popups: Popups::default(),
            parked: None,
        };
        let page = host.frame(None)?;
        let hosted = host.host(page, None)?;
        host.docked = Some(Docked { hosted, moving: None });
        Ok(host)
    }

    /// Start `app`, its web app's page ([`crate::locate::Known::page`]), as a guest: [`Host::open`].
    /// Returns the host and the page. The window's GPU is not the page's: the browser draws it.
    pub fn start(
        app: &crate::locate::Known,
        config: HostConfig,
        _render_state: Option<&egui_wgpu::RenderState>,
        wake: impl Fn() + 'static,
    ) -> Result<(Host, String)> {
        Ok((Host::open(app.page, app.label, config, wake)?, app.page.to_owned()))
    }

    /// Whether `app` can be started here: its page is known to the host's build.
    pub fn available(_app: &crate::locate::Known) -> bool {
        true
    }

    /// A new `iframe` for the guest's page, placed as the panel is.
    /// `name`: [`MOVE_TARGET`] for a page a session moves to, which takes its app compiled.
    fn frame(&self, name: Option<&str>) -> Result<Page> {
        let body = web_sys::window().and_then(|w| w.document()).and_then(|d| d.body()).ok_or_else(|| Error("the page has no body".to_owned()))?;
        let mut frame = GuestFrame::open(&body, &self.url, &self.title, name)?;
        if let Some(rect) = self.panel.frame() {
            frame.place(rect)?;
        }
        frame.clip(&self.panel.shown(&self.popups.borrow()), self.panel.interactive)?;
        frame.veil(self.panel.veiled)?;
        Ok(Page::Frame(frame))
    }

    /// Host `page`: answer its asks for the docking's port with a session, which resumes `resume`
    /// (its id, the move's end the page takes, and the page the session leaves, none for a state
    /// the host kept) when the session moves there.
    fn host(&self, page: Page, resume: Option<(String, MessagePort, Option<Window>)>) -> Result<Hosted> {
        let live: Rc<RefCell<Option<Driver<Live>>>> = Rc::new(RefCell::new(None));
        let sessions = Rc::new(Cell::new(0));
        let (held, counted, config, wake, popups) =
            (Rc::clone(&live), Rc::clone(&sessions), Rc::clone(&self.config), Rc::clone(&self.wake), Rc::clone(&self.popups));
        let start = move |halves: Halves, token: Token, resume: Option<String>| {
            counted.set(counted.get() + 1);
            // A page loaded again replaces the session before: it ends, its open requests fail.
            if let Some(before) = held.borrow_mut().take() {
                before.with(|live: &mut Live| live.session.end(PAGE_LOADED_AGAIN));
            }
            let (tx, rx) = halves;
            let peer = match resume {
                Some(id) => Peer::awaiting_resume(tx, token, random_token, id),
                None => Peer::awaiting_hello_with_token(tx, token, random_token),
            };
            let session = HostSession::new(peer, config.borrow().clone(), WEB, WEB_PRESENTATION, None, None);
            // A new session's page has no popups open yet.
            popups.borrow_mut().clear();
            match Driver::start(Live { session, wake: Rc::clone(&wake), popups: Rc::clone(&popups) }, rx) {
                Ok(driver) => *held.borrow_mut() = Some(driver),
                Err(e) => log::warn!("dock: the session did not start: {e}"),
            }
            wake();
        };
        let window = page.window()?;
        let loaded = Rc::clone(&self.loaded);
        let bootstrap = match resume {
            None => HostBootstrap::listen(
                window,
                self.origin.clone(),
                DOCKINGS,
                move |halves, token| start(halves, token, None),
                move |now| loaded.set(Some(now)),
            )?,
            // A page loading in the host's panel says how far it is, as the first one does.
            Some((id, take, leaving)) => {
                let resumed = id.clone();
                let shows_progress = leaving.is_none();
                HostBootstrap::resuming(
                    window,
                    self.origin.clone(),
                    id,
                    take,
                    leaving,
                    move |halves, token| start(halves, token, Some(resumed)),
                    move |now| {
                        if shows_progress {
                            loaded.set(Some(now));
                        }
                    },
                )?
            }
        };
        Ok(Hosted { page, _bootstrap: bootstrap, live, sessions })
    }

    /// Read the session, as [`Host::with_session`] gives it.
    pub fn with_session_ref<T>(&self, act: impl FnOnce(&HostSession<Sender>) -> T) -> Option<T> {
        self.docked.as_ref()?.hosted.with(|session| act(session))
    }

    /// The session running now, if the guest's page has asked for one: every feature, the same as
    /// on the desktop. `None` before, and once the guest is gone.
    pub fn with_session<T>(&mut self, act: impl FnOnce(&mut HostSession<Sender>) -> T) -> Option<T> {
        self.docked.as_ref()?.hosted.with(act)
    }

    /// How far the guest is on its way to being shown, while it starts: the bytes of its app its
    /// page has and the whole when known; `None` once its session runs, or with nothing said yet.
    pub fn loading(&self) -> Option<Loaded> {
        let running = self.docked.as_ref().is_some_and(|docked| docked.hosted.with(|session| session.is_connected()).unwrap_or(false));
        self.loaded.get().filter(|_| !running)
    }

    /// Whether the guest is ready to be shown: its session runs and it has drawn once.
    pub fn is_ready(&self) -> bool {
        self.docked.as_ref().is_some_and(|docked| docked.hosted.with(|session| session.is_ready()).unwrap_or(false))
    }

    /// The serial of the session the host takes as the guest's now: each page the guest moves to,
    /// or that loads again, runs a new session, which is given everything afresh.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Whether the guest is gone (its session ended and docking it again failed, or its window
    /// was closed).
    pub fn has_exited(&self) -> bool {
        self.exited.is_some()
    }

    /// What the guest said since the last call: the session's events, with the moves done or
    /// undone and the guest gone.
    pub fn poll(&mut self) -> Vec<HostEvent> {
        let mut events = std::mem::take(&mut self.events);
        let Some(mut docked) = self.docked.take() else { return events };
        if let Some(moving) = docked.moving.as_ref().filter(|moving| moving.to.page.closed()) {
            let req = moving.req;
            self.undo_move(&mut docked, req, Failure::refused(codes::UNDOCK_REFUSED, "its new window was closed"));
        }
        // The page the session moves to: once its session runs, the page it leaves is offered the
        // move's end.
        let mut arrived = Vec::new();
        if let Some(moving) = &mut docked.moving {
            arrived = moving.to.with(|session| session.take_events()).unwrap_or_default();
        }
        for event in arrived {
            match event {
                HostEvent::Connected { .. } => {
                    // The new page shows the host's look, keys and view while it takes the state.
                    if let (Some(shared), Some(moving)) = (docked.hosted.with(|session| session.shared()), &docked.moving) {
                        moving.to.with(|session| session.give_shared(&shared));
                    }
                    self.offer(&mut docked);
                }
                HostEvent::Exited(reason) => {
                    let req = docked.moving.as_ref().map_or(0, |moving| moving.req);
                    self.undo_move(&mut docked, req, session::ended(&reason));
                }
                // The new page's look and keys taken, its unsaved work: it is the guest from now on.
                other => events.push(other),
            }
        }
        let current = docked.hosted.with(|session| session.take_events()).unwrap_or_default();
        let mut ended = None;
        for event in current {
            match event {
                HostEvent::Undocked { req, result } | HostEvent::Docked { req, result }
                    if docked.moving.as_ref().is_some_and(|moving| moving.req == req) =>
                {
                    match result {
                        Ok(()) => self.finish_move(&mut docked, &mut events),
                        Err(failure) => self.undo_move(&mut docked, req, failure),
                    }
                }
                HostEvent::Connected { .. } => {
                    self.serial += 1;
                    events.push(event);
                }
                HostEvent::Exited(reason) => ended = Some(reason),
                other => events.push(other),
            }
        }
        self.docked = Some(docked);
        if let Some(reason) = ended {
            self.ended(reason, &mut events);
        }
        events.append(&mut self.events);
        events
    }

    /// The guest's session ended for `reason`: a page in the `iframe` that was docked once is
    /// loaded again, once; otherwise the guest is gone.
    fn ended(&mut self, reason: String, events: &mut Vec<HostEvent>) {
        let Some(docked) = &mut self.docked else { return };
        if let Some(moving) = docked.moving.take() {
            let (req, result) = (moving.req, Err(session::ended(&reason)));
            events.push(if moving.to.page.is_window() { HostEvent::Undocked { req, result } } else { HostEvent::Docked { req, result } });
        }
        match &docked.hosted.page {
            Page::Frame(frame) if docked.hosted.sessions.get() < DOCKINGS => {
                log::info!("dock: the guest's session ended ({reason}): loading its page again");
                frame.reload();
            }
            // Its own window went (closed by its user): the guest is kept, with the state its page
            // kept if it sent one, until the panel shows it again.
            Page::Window(_) => {
                let (kept, id) = docked.hosted.with(|session| (session.take_kept(), session.id().map(str::to_owned))).unwrap_or_default();
                log::info!(
                    "dock: the guest's window went ({reason}): it is kept {}",
                    if kept.is_some() { "with its state" } else { "to start afresh" }
                );
                if kept.is_none() {
                    events.push(HostEvent::UndockClosed { docking: None });
                }
                self.parked = Some(Parked { id, kept });
                self.docked = None;
            }
            _ => {
                log::info!("dock: the guest is gone: {reason}");
                self.docked = None;
                self.exited = Some(reason.clone());
                events.push(HostEvent::Exited(reason));
            }
        }
    }

    /// Offer the page the session leaves the move's end, over which it sends the guest's state.
    fn offer(&mut self, docked: &mut Docked) {
        let Some(moving) = &mut docked.moving else { return };
        let Some(port) = moving.offer.take() else { return };
        let req = moving.req;
        if let Err(e) = docked.hosted.page.window().and_then(|window| offer_move(&window, &self.origin, &port)) {
            self.undo_move(docked, req, Failure::refused(codes::UNDOCK_REFUSED, format!("the move was not offered: {e}")));
        }
    }

    /// The page the session left answered the move: the new page's session is the guest's, and the
    /// old page goes. Its answer reaches the host app as the move's.
    fn finish_move(&mut self, docked: &mut Docked, events: &mut Vec<HostEvent>) {
        let Some(Moving { mut to, req, .. }) = docked.moving.take() else { return };
        // The moved session is the guest's own: it is not loaded again by itself, as the state it
        // took cannot come again.
        to.sessions.set(DOCKINGS);
        let into_window = to.page.is_window();
        if let Page::Frame(frame) = &mut to.page
            && let Err(e) = frame.show(self.panel.shown)
        {
            log::warn!("dock: {e}");
        }
        drop(std::mem::replace(&mut docked.hosted, to));
        self.serial += 1;
        log::info!("dock: the guest moved {}", if into_window { "into a window of its own" } else { "back into this page" });
        let result = Ok(());
        events.push(if into_window { HostEvent::Undocked { req, result } } else { HostEvent::Docked { req, result } });
    }

    /// The move `req` did not happen, for `failure`: its new page goes and the session stays where
    /// it was; the page it would have left is asked to stop moving.
    fn undo_move(&mut self, docked: &mut Docked, req: u64, failure: Failure) {
        let Some(moving) = docked.moving.take() else { return };
        let into_window = moving.to.page.is_window();
        log::warn!("dock: the guest did not move: {failure}");
        if let Some(Err(e)) = docked.hosted.with(|session| session.cancel(req)) {
            log::info!("dock: the move was not cancelled: {e}");
        }
        let result = Err(failure);
        self.events.push(if into_window { HostEvent::Undocked { req, result } } else { HostEvent::Docked { req, result } });
        if let Page::Frame(frame) = &mut docked.hosted.page
            && let Err(e) = frame.show(self.panel.shown)
        {
            log::warn!("dock: {e}");
        }
    }

    /// Move the session to the page `to` makes, asking the page it leaves with `ask`.
    fn start_move(&mut self, to: Page, ask: impl FnOnce(&mut HostSession<Sender>) -> crate::Result<u64>) -> Result<u64> {
        let docked = self.docked.as_ref().ok_or_else(|| Error("the guest is not open".to_owned()))?;
        if docked.moving.is_some() {
            return Err(Error("the guest is moving already".to_owned()));
        }
        let id = docked
            .hosted
            .with(|session| session.id().map(str::to_owned))
            .flatten()
            .ok_or_else(|| Error("the guest has not said hello".to_owned()))?;
        let (offer, take) = moving::channel()?;
        let leaving = docked.hosted.page.window()?;
        let to = self.host(to, Some((id, take, Some(leaving))))?;
        let req = docked.hosted.with(ask).ok_or_else(|| Error("the guest is not docked".to_owned()))??;
        if let Some(docked) = &mut self.docked {
            docked.moving = Some(Moving { to, offer: Some(offer), req });
        }
        Ok(req)
    }

    /// Move the guest into a browser window of its own, an ordinary one (a tab or a window, as the
    /// browser opens a link's), never a chromeless popup: the browser opens one only within a
    /// click's activation, so call it from the user's. Its answer comes as
    /// [`HostEvent::Undocked`].
    pub fn undock(&mut self, _rect: Option<[f32; 4]>) -> Result<u64> {
        if self.is_undocked() {
            return Err(Error("the guest is in its own window already".to_owned()));
        }
        let window = web_sys::window().ok_or_else(|| Error("no window".to_owned()))?;
        let opened = match window.open_with_url_and_target(&self.url, MOVE_TARGET) {
            Ok(Some(opened)) => OwnWindow(opened),
            Ok(None) => return Err(Error("the browser blocked its window: allow pop-up windows for this site".to_owned())),
            Err(e) => return Err(Error(crate::js_failure("window.open", &e))),
        };
        // No deadline: the new page loads the whole app first, as long as the network takes; a
        // session that ends, or a new window the user closes, undoes the move.
        let req = self.start_move(Page::Window(opened), |session| session.undock(None))?;
        // A page moving out is hidden from the moment it is asked, so nothing is done in it that
        // the move would not carry.
        if let Some(Docked { hosted: Hosted { page: Page::Frame(frame), .. }, .. }) = &mut self.docked
            && let Err(e) = frame.show(false)
        {
            log::warn!("dock: {e}");
        }
        Ok(req)
    }

    /// Move the guest back into this page; its answer comes as [`HostEvent::Docked`].
    pub fn dock(&mut self) -> Result<u64> {
        if !self.docked.as_ref().is_some_and(|docked| docked.hosted.page.is_window()) {
            return Err(Error("the guest is docked already".to_owned()));
        }
        let page = self.frame(Some(MOVE_TARGET))?;
        self.start_move(page, |session| session.dock())
    }

    /// Whether the guest is in a window of its own, or moving there: the panel is free.
    pub fn is_undocked(&self) -> bool {
        self.docked
            .as_ref()
            .is_some_and(|docked| docked.hosted.page.is_window() || docked.moving.as_ref().is_some_and(|moving| moving.to.page.is_window()))
    }

    /// Whether the guest can move now: its session agreed `undock` and no move is under way.
    pub fn movable(&self) -> bool {
        self.docked.as_ref().is_some_and(|docked| {
            docked.moving.is_none() && docked.hosted.with(|session| session.is_connected() && session.speaks(crate::undock::UNDOCK)).unwrap_or(false)
        })
    }

    /// The guest's unsaved work, as its session said and the host's saves left it (feature
    /// `document`); none before its page has a session.
    pub fn work(&self) -> crate::document::GuestWork {
        self.docked.as_ref().and_then(|docked| docked.hosted.with(|session| session.work().clone())).unwrap_or_default()
    }

    /// Place the guest's panel over `rect` of this page in CSS pixels, with the host's own layers
    /// over it (`holes`: its cards, menus, dialogs and tooltips), around which the page is clipped
    /// so they show; under a modal dialog (`modal`) it takes no pointer. `scale` is the device
    /// pixels in a CSS pixel and `dark` the host's theme, for a session's welcome.
    pub fn place(&mut self, rect: [f32; 4], holes: &[[f32; 4]], modal: bool, scale: f32, dark: bool) {
        let [_, _, width, height] = rect;
        let size = ((width * scale).round().max(1.0) as u32, (height * scale).round().max(1.0) as u32);
        {
            let mut config = self.config.borrow_mut();
            (config.width, config.height, config.pixels_per_point, config.dark_mode) = (size.0, size.1, scale, dark);
        }
        self.with_session(|session| {
            session.set_dark(dark);
            session.resize(size.0, size.1, scale);
        });
        self.panel.rect = Some(PageRect::of(rect));
        self.panel.holes = holes.iter().copied().map(PageRect::of).collect();
        self.panel.interactive = !modal;
        self.panel.scale = scale;
        if self.docked.is_none() {
            self.unpark();
        }
        self.lay_out();
    }

    /// Show the guest whose window was closed again, in a new `iframe` of this page: resuming its
    /// session with the state its page kept, which the host sends over a move's channel as the page
    /// a session leaves does; afresh without one.
    fn unpark(&mut self) {
        let Some(Parked { id, kept }) = self.parked.take() else { return };
        // Its new page says how far it has loaded from nothing.
        self.loaded.set(None);
        let started = (|| -> Result<Hosted> {
            let page = self.frame(None)?;
            let (Some(id), Some(kept)) = (id, kept) else { return self.host(page, None) };
            let (offer, take) = moving::channel()?;
            let hosted = self.host(page, Some((id, take, None)))?;
            let state = moving::State { state: kept.state, blobs: kept.blobs };
            moving::send(offer, state, |taken| match taken {
                Ok(()) => log::info!("dock: the guest took the state its closed window kept"),
                Err(why) => log::warn!("dock: the guest did not take the state its closed window kept: {why}"),
            })?;
            // The state it took cannot come again: its page is not loaded again by itself.
            hosted.sessions.set(DOCKINGS);
            Ok(hosted)
        })();
        match started {
            Ok(hosted) => {
                log::info!("dock: the guest whose window was closed shows again");
                self.docked = Some(Docked { hosted, moving: None });
            }
            Err(e) => {
                let reason = format!("its page did not open again: {e}");
                log::warn!("dock: {reason}");
                self.exited = Some(reason.clone());
                self.events.push(HostEvent::Exited(reason));
            }
        }
    }

    /// Show part `role` on its own over `rect` of this page in CSS pixels, with the host's own
    /// layers above it there (`holes`): the guest draws it there in its page (`part.placed`'s
    /// `at`), and the page shows there through the host's card under it.
    pub fn place_part(&mut self, role: Role, rect: [f32; 4], holes: &[[f32; 4]]) {
        let laid = (role, PageRect::of(rect), holes.iter().copied().map(PageRect::of).collect());
        match self.panel.parts.iter_mut().find(|(placed, _, _)| *placed == role) {
            Some(part) => *part = laid,
            None => self.panel.parts.push(laid),
        }
        self.lay_out();
    }

    /// Stop showing part `role` on its own: the guest draws it inside the panel again.
    pub fn remove_part(&mut self, role: Role) {
        self.panel.parts.retain(|(placed, _, _)| *placed != role);
        self.with_session(|session| session.remove_part(role));
        self.lay_out();
    }

    /// Give the session where each surface lies in the guest's page, and place and clip the
    /// `iframe`s: the page holds the panel and every part.
    fn lay_out(&mut self) {
        let Some(frame) = self.panel.frame() else { return };
        let scale = self.panel.scale;
        // A point of the surfaces' messages is a CSS pixel: their sizes are in device pixels.
        let at = |r: &PageRect| Some([(r.x - frame.x) as f32, (r.y - frame.y) as f32]);
        let pixels = |css: f64| ((css as f32) * scale).round().max(1.0) as u32;
        let panel_at = self.panel.rect.as_ref().and_then(at);
        let parts: Vec<_> = self
            .panel
            .parts
            .iter()
            .map(|(role, rect, _)| {
                // Its popups may go anywhere in the page.
                let room = [(frame.x - rect.x) as f32, (frame.y - rect.y) as f32, frame.width as f32, frame.height as f32];
                (*role, pixels(rect.width), pixels(rect.height), Some(room), at(rect))
            })
            .collect();
        self.with_session(|session| {
            session.set_panel_at(panel_at);
            for (role, width, height, room, at) in parts {
                session.place_part(role, width, height, scale, room, at);
            }
        });
        let shown = self.panel.shown(&self.popups.borrow());
        let interactive = self.panel.interactive;
        for page in self.frames() {
            if let Err(e) = page.place(frame).and_then(|()| page.clip(&shown, interactive)) {
                log::warn!("dock: {e}");
            }
        }
    }

    /// Show or hide the guest's `iframe`; hidden, its page runs on.
    pub fn set_shown(&mut self, shown: bool) {
        self.panel.shown = shown;
        self.with_session(|session| session.set_shown(shown));
        let moving_out = self.docked.as_ref().is_some_and(|docked| docked.moving.as_ref().is_some_and(|moving| moving.to.page.is_window()));
        if let Some(Docked { hosted: Hosted { page: Page::Frame(frame), .. }, .. }) = &mut self.docked
            && let Err(e) = frame.show(shown && !moving_out)
        {
            log::warn!("dock: {e}");
        }
    }

    /// Veil the guest's page while it draws its first frame, placed but showing nothing
    /// ([`crate::panel::GuestPanel::place`]); unveil it to show it ([`crate::panel::GuestPanel::show`]).
    pub fn veil(&mut self, veiled: bool) {
        self.panel.veiled = veiled;
        for frame in self.frames() {
            if let Err(e) = frame.veil(veiled) {
                log::warn!("dock: {e}");
            }
        }
    }

    /// Whether the panel shows what the guest drew since it was shown: the browser shows the
    /// page as it draws, so always.
    pub fn panel_current(&self) -> bool {
        true
    }

    /// The desktop grants the guest its frames; the browser draws the page itself.
    pub fn begin_frame(&mut self) {}

    /// The browser gives the page its keys itself: the host never holds them for it.
    pub fn guest_has_keyboard(&self) -> bool {
        false
    }

    /// The keys the host keeps while the guest has the keyboard: in the browser the page has its
    /// keys, and a key of the host's action comes back as `keys.pressed`.
    pub fn keep_keys(&mut self, _keys: Vec<egui::KeyboardShortcut>) {}

    /// Whether the host keeps `key` for itself while the guest has the keyboard: never here.
    pub fn keeps(&self, _key: egui::Key, _modifiers: egui::Modifiers) -> bool {
        false
    }

    /// The `iframe`s: the guest's page's, and a page the session moves back into (placed with the
    /// panel, so it shows in place once the move is done).
    fn frames(&mut self) -> impl Iterator<Item = &mut GuestFrame> {
        let docked = self.docked.as_mut();
        let (hosted, moving) = match docked {
            Some(docked) => (Some(&mut docked.hosted.page), docked.moving.as_mut().map(|moving| &mut moving.to.page)),
            None => (None, None),
        };
        [hosted, moving].into_iter().flatten().filter_map(|page| match page {
            Page::Frame(frame) => Some(frame),
            Page::Window(_) => None,
        })
    }
}

impl Drop for Host {
    /// Ask the guest to close (it keeps its work), and keep its page for [`CLOSE_GRACE`] so it can,
    /// then remove it: the host page goes on at once.
    fn drop(&mut self) {
        let Some(docked) = self.docked.take() else { return };
        if let Some(Err(e)) = docked.hosted.with(|session| session.close()) {
            log::debug!("dock: the guest was not asked to close: {e}");
        }
        let kept = RefCell::new(Some(docked));
        let gone = Closure::once_into_js(move || drop(kept.take()));
        let millis = i32::try_from(CLOSE_GRACE.as_millis()).unwrap_or(i32::MAX);
        if let Some(window) = web_sys::window()
            && let Err(e) = window.set_timeout_with_callback_and_timeout_and_arguments_0(gone.unchecked_ref(), millis)
        {
            log::warn!("dock: the guest's page was removed at once: {}", crate::js_failure("setTimeout", &e));
        }
    }
}
