//! Handing the port and the token over (docs/docking-protocol.md, "Transport › Web"): the only
//! messages that go through `window.postMessage`. The guest page, once it listens, asks its host's
//! window (its parent, or the opener of a window of its own) with a [`Ready`]; the host answers a
//! `Ready` from the guest's window at the guest's origin (as many as it docks that `iframe`) with
//! `{ craftDock: 2, token }` and one port of a fresh `MessageChannel`, posted to that exact origin.
//! Everything after goes over the port ([`crate::transport::web`]).
//!
//! A session that moves to another page ("Session › Undocking") adds two posts: the new page's
//! bootstrap names the session it resumes and carries the move's port beside the session's, and
//! the page the session leaves is offered the move's other port ([`offer_move`]).

use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use web_sys::{MessageEvent, MessagePort, Window};

use super::{
    Accepted, Bootstrap, Compiled, Loaded, Move, Origin, Posted, Ready, Step, TOKEN_BYTES, Token, accept_bootstrap, accept_compiled_ask,
    accept_loading, accept_move, accept_ready,
};
use crate::transport::web::{Receiver, Sender, channel, halves};
use crate::{Error, Result};

/// A browser call that failed, as the crate's error.
fn js_error(call: &str, e: JsValue) -> Error {
    Error(crate::js_failure(call, &e))
}

/// The two halves of a docking's transport on the web.
pub type Halves = (Sender, Receiver);

/// A `message` listener on a window, removed when dropped.
struct Listener {
    window: Window,
    callback: Closure<dyn FnMut(MessageEvent)>,
}

impl Listener {
    fn add(window: &Window, on_message: impl FnMut(MessageEvent) + 'static) -> Result<Listener> {
        let callback = Closure::<dyn FnMut(MessageEvent)>::new(on_message);
        window.add_event_listener_with_callback("message", callback.as_ref().unchecked_ref()).map_err(|e| js_error("addEventListener", e))?;
        Ok(Listener { window: window.clone(), callback })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Nothing to undo when the window has already gone with its page.
        let _ = self.window.remove_event_listener_with_callback("message", self.callback.as_ref().unchecked_ref());
    }
}

/// A message's `data` as JSON, `None` when it has no JSON form.
fn data_json(event: &MessageEvent) -> Option<serde_json::Value> {
    let text = js_sys::JSON::stringify(&event.data()).ok()?.as_string()?;
    serde_json::from_str(&text).ok()
}

/// A value as the browser's own object, for `postMessage`.
fn to_js<T: serde::Serialize>(value: &T) -> Result<JsValue> {
    let text = serde_json::to_string(value).map_err(|e| Error(format!("the bootstrap did not write: {e}")))?;
    js_sys::JSON::parse(&text).map_err(|e| js_error("JSON.parse", e))
}

/// A fresh token from the browser's `crypto.getRandomValues`: the host's bootstrap and each of its
/// renewals ([`crate::session::Peer::awaiting_hello_with_token`]).
pub fn random_token() -> Result<Token> {
    let crypto = web_sys::window().ok_or_else(|| Error("no window".to_owned()))?.crypto().map_err(|e| js_error("crypto", e))?;
    let mut bytes = [0u8; TOKEN_BYTES];
    crypto.get_random_values_with_u8_array(&mut bytes).map_err(|e| js_error("crypto.getRandomValues", e))?;
    Ok(Token::from_bytes(bytes))
}

/// The host's half: answers the guest page's ask once. Dropping it stops listening.
pub struct HostBootstrap {
    _listener: Listener,
}

impl HostBootstrap {
    /// Answer the first `asks` [`Ready`]s from `guest_window` at `guest`, each with a fresh token
    /// and channel, the far port posted to `guest` only, giving this side's transport halves and
    /// the token to `docked`. A page asks once each time it loads, so an ask after the first is
    /// the page loaded again; one past `asks` gets nothing.
    pub fn listen(
        guest_window: Window,
        guest: Origin,
        asks: usize,
        mut docked: impl FnMut(Halves, Token) + 'static,
        loading: impl FnMut(Loaded) + 'static,
    ) -> Result<HostBootstrap> {
        let mut left = asks;
        // A page that is no session's new page has no page leaving to hand it the compiled app.
        Self::answer(guest_window.clone(), guest.clone(), loading, None, move || {
            if left == 0 {
                return None;
            }
            match offer(&guest_window, &guest, Bootstrap::new, None) {
                Ok((halves, token)) => {
                    left -= 1;
                    docked(halves, token);
                }
                Err(e) => log::warn!("dock: could not hand the port to {guest}: {e}"),
            }
            Some(())
        })
    }

    /// Answer the first [`Ready`] from `guest_window` at `guest`, the page session `session` moves
    /// to, with a fresh token and channel and `moving`, the move's port, beside it; `docked` gets
    /// this side's halves and the token. The move's port goes once: the page loaded again gets
    /// nothing.
    pub fn resuming(
        guest_window: Window,
        guest: Origin,
        session: String,
        moving: MessagePort,
        leaving: Window,
        docked: impl FnOnce(Halves, Token) + 'static,
    ) -> Result<HostBootstrap> {
        let mut once = Some((session, moving, docked));
        // A page the session moves to loads in a window of its own, which shows its own progress;
        // the page the session leaves, `leaving`, hands it the app it compiled.
        Self::answer(
            guest_window.clone(),
            guest.clone(),
            |_| {},
            Some(leaving),
            move || {
                let (session, moving, docked) = once.take()?;
                match offer(&guest_window, &guest, |token| Bootstrap::resuming(token, session), Some(&moving)) {
                    Ok((halves, token)) => docked(halves, token),
                    Err(e) => log::warn!("dock: could not hand the port to {guest}: {e}"),
                }
                Some(())
            },
        )
    }

    /// Call `answer` at each [`Ready`] from `guest_window` at `guest`, until it says it is done
    /// (`None`), and `loading` at each of its page's [`Loading`]s before. Its first ask for the
    /// compiled app ([`Compiled`]) is connected to `leaving`, the page a session leaves for it;
    /// every other ask is answered that there is none.
    fn answer(
        guest_window: Window,
        guest: Origin,
        mut loading: impl FnMut(Loaded) + 'static,
        mut leaving: Option<Window>,
        mut answer: impl FnMut() -> Option<()> + 'static,
    ) -> Result<HostBootstrap> {
        let window = web_sys::window().ok_or_else(|| Error("no window".to_owned()))?;
        let mut done = false;
        let listener = Listener::add(&window, move |event: MessageEvent| {
            let from_guest = event.source().is_some_and(|source| js_sys::Object::is(&source, &guest_window));
            let Some(data) = data_json(&event) else { return };
            // Asked before its app loads, and answered always: the page waits for the answer.
            if accept_compiled_ask(from_guest, &event.origin(), &guest, &data) {
                if let Err(e) = hand_compiled(&guest_window, &guest, leaving.take().as_ref()) {
                    log::warn!("dock: the compiled app was not handed over: {e}");
                }
                return;
            }
            if done {
                return;
            }
            if let Some(loaded) = accept_loading(from_guest, &event.origin(), &guest, &data) {
                loading(loaded);
            } else if accept_ready(from_guest, &event.origin(), &guest, &data) {
                done = answer().is_none();
            }
        })?;
        Ok(HostBootstrap { _listener: listener })
    }
}

/// Post a bootstrap (`bootstrap` of a fresh token) and the far port of a fresh channel, then
/// `moving` when given, to `guest` only.
fn offer(guest_window: &Window, guest: &Origin, bootstrap: impl FnOnce(Token) -> Bootstrap, moving: Option<&MessagePort>) -> Result<(Halves, Token)> {
    let token = random_token()?;
    let (tx, rx, far) = channel().map_err(|e| Error(format!("channel: {e}")))?;
    let message = to_js(&bootstrap(token.clone()))?;
    let ports = js_sys::Array::of1(&far);
    if let Some(moving) = moving {
        ports.push(moving);
    }
    guest_window.post_message_with_transfer(&message, guest.as_str(), &ports).map_err(|e| js_error("postMessage", e))?;
    Ok(((tx, rx), token))
}

/// The element of a page that names the file of its app (Trunk's preload of it), whose address the
/// page a session moves to compares with its own ([`Compiled`]).
pub const APP_FILE: &str = r#"link[rel="preload"][as="fetch"][type="application/wasm"]"#;

/// Hand this page's compiled app over `port` to a session's new page: `{ module, wasm }`, its
/// `WebAssembly.Module` and the address of the file it was compiled from (`{ wasm: null }` when
/// the page names none). A page in another browser's agent cluster cannot take a module: it
/// hears a `messageerror`, and loads its own.
fn give_compiled(port: &MessagePort) {
    let wasm = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector(APP_FILE).ok().flatten())
        .and_then(|link| link.get_attribute("href"));
    let message = js_sys::Object::new();
    let set = |key: &str, value: &JsValue| js_sys::Reflect::set(&message, &JsValue::from_str(key), value);
    let given = match wasm {
        Some(wasm) => set("module", &wasm_bindgen::module()).and_then(|_| set("wasm", &JsValue::from_str(&wasm))),
        None => set("wasm", &JsValue::NULL),
    };
    if let Err(e) = given.and_then(|_| port.post_message(&message)) {
        log::warn!("dock: the compiled app was not handed over: {}", crate::js_failure("postMessage", &e));
    }
}

/// Answer the page in `asker` at `guest` that asked for the compiled app: connect it to `leaving`,
/// the page its session leaves, over a fresh channel; with none, say there is none.
fn hand_compiled(asker: &Window, guest: &Origin, leaving: Option<&Window>) -> Result<()> {
    let Some(leaving) = leaving else {
        return asker.post_message(&to_js(&Compiled::new(Step::None))?, guest.as_str()).map_err(|e| js_error("postMessage", e));
    };
    let (give, take) = super::moving::channel()?;
    leaving
        .post_message_with_transfer(&to_js(&Compiled::new(Step::Give))?, guest.as_str(), &js_sys::Array::of1(&give))
        .map_err(|e| js_error("postMessage", e))?;
    asker
        .post_message_with_transfer(&to_js(&Compiled::new(Step::Port))?, guest.as_str(), &js_sys::Array::of1(&take))
        .map_err(|e| js_error("postMessage", e))
}

/// Offer `port`, one end of a move's channel, to the page in `guest_window` at `guest` that a
/// session leaves ([`Move`]); the page the session moves to holds the other end.
pub fn offer_move(guest_window: &Window, guest: &Origin, port: &MessagePort) -> Result<()> {
    let message = to_js(&Move::new())?;
    guest_window.post_message_with_transfer(&message, guest.as_str(), &js_sys::Array::of1(port)).map_err(|e| js_error("postMessage", e))
}

/// What a guest page takes from its bootstrap.
pub struct Docked {
    pub halves: Halves,
    pub token: Token,
    /// The session the page resumes, and the move's port its state comes over; `None` for a new
    /// session.
    pub resume: Option<(String, MessagePort)>,
}

/// The guest's half: asks its host's window for its bootstrap and takes the first one from it at
/// an accepted host origin; then takes the host's offers of a move's port. Dropping it stops
/// listening.
pub struct GuestBootstrap {
    _listener: Listener,
}

impl GuestBootstrap {
    /// Whether this page is in a frame, where a host may dock it.
    pub fn framed() -> bool {
        web_sys::window().and_then(|w| w.parent().ok().flatten().map(|p| !js_sys::Object::is(&p, &w))).unwrap_or(false)
    }

    /// The window that may dock this page: its parent while it is framed, else the window that
    /// opened it (a host moves a session into a window of its own); `None` for a page on its own.
    pub fn host_window() -> Option<Window> {
        let window = web_sys::window()?;
        if Self::framed() {
            return window.parent().ok().flatten();
        }
        // A window of another origin is a cross-origin proxy, which `instanceof Window` (and so
        // `dyn_into`) does not recognise; `postMessage` is what it allows.
        let opener = window.opener().ok()?;
        (!opener.is_null() && !opener.is_undefined()).then(|| opener.unchecked_into::<Window>())
    }

    /// Listen for the bootstrap, then ask each of `hosts` for it at the host's window (the browser
    /// drops a message to an origin that is not that window's). `docked` gets what the bootstrap
    /// handed, once; after it `moves` gets each move's port the host offers. Every other message
    /// to the window is ignored.
    pub fn ask(hosts: Vec<Origin>, docked: impl FnOnce(Docked) + 'static, mut moves: impl FnMut(MessagePort) + 'static) -> Result<GuestBootstrap> {
        let window = web_sys::window().ok_or_else(|| Error("no window".to_owned()))?;
        let host = Self::host_window().ok_or_else(|| Error("no window docks this page".to_owned()))?;
        let mut docked = Some(docked);
        let own_host = host.clone();
        let accepted = hosts.clone();
        let listener = Listener::add(&window, move |event: MessageEvent| {
            let from_host = event.source().is_some_and(|source| js_sys::Object::is(&source, &own_host));
            let Some(data) = data_json(&event) else { return };
            let ports = event.ports();
            let posted = Posted { from_host, origin: &event.origin(), data: &data, ports: ports.length() as usize };
            let port = |at: u32| ports.get(at).dyn_into::<MessagePort>().ok();
            // The host connects this page to a session's new page, which takes the app compiled.
            if from_host && serde_json::from_value::<Compiled>(data.clone()).is_ok_and(|c| c == Compiled::new(Step::Give)) {
                if let Some(give) = port(0) {
                    give_compiled(&give);
                }
                return;
            }
            if docked.is_none() {
                match (accept_move(&posted, &accepted), port(0)) {
                    (Ok(()), Some(moving)) => moves(moving),
                    (Err(why), _) => log::debug!("dock: ignored a message to the window: {why:?}"),
                    (Ok(()), None) => {}
                }
                return;
            }
            let Accepted { token, resume } = match accept_bootstrap(&posted, &accepted) {
                Ok(accepted) => accepted,
                Err(why) => {
                    log::debug!("dock: ignored a message to the window: {why:?}");
                    return;
                }
            };
            let Some(session_port) = port(0) else { return };
            let resume = match resume {
                Some(session) => match port(1) {
                    Some(moving) => Some((session, moving)),
                    None => return,
                },
                None => None,
            };
            if let Some(docked) = docked.take() {
                log::info!("dock: docked by {}", event.origin());
                // The move is taken: loaded again, this page loads its own app.
                if resume.is_some()
                    && let Some(window) = web_sys::window()
                    && let Err(e) = window.set_name("")
                {
                    log::warn!("dock: the page keeps the move's name: {}", crate::js_failure("window.name", &e));
                }
                docked(Docked { halves: halves(session_port), token, resume });
            }
        })?;
        let ready = to_js(&Ready::new())?;
        for host_origin in &hosts {
            host.post_message(&ready, host_origin.as_str()).map_err(|e| js_error("postMessage", e))?;
        }
        Ok(GuestBootstrap { _listener: listener })
    }
}
