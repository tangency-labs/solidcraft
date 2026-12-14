//! Handing the port and the token over (docs/docking-protocol.md, "Transport › Web"): the only
//! messages that go through `window.postMessage`. The guest page, once it listens, asks its parent
//! with a [`Ready`]; the host answers the first `Ready` from the guest's window at the guest's
//! origin with `{ craftDock: 2, token }` and one port of a fresh `MessageChannel`, posted to that
//! exact origin. Everything after goes over the port ([`crate::transport::web`]).

use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use web_sys::{MessageEvent, Window};

use super::{Bootstrap, Origin, Posted, Ready, TOKEN_BYTES, Token, accept_bootstrap, accept_ready};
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
    /// Answer the first [`Ready`] from `guest_window` at `guest` with a fresh token and channel,
    /// the far port posted to `guest` only, and give this side's transport halves and the token to
    /// `docked`. A later ask (the guest's page loaded again, or another page navigated into the
    /// frame) gets nothing: the port and token went once, and the session sees the old page go.
    pub fn listen(guest_window: Window, guest: Origin, docked: impl FnOnce(Halves, Token) + 'static) -> Result<HostBootstrap> {
        let window = web_sys::window().ok_or_else(|| Error("no window".to_owned()))?;
        let mut docked = Some(docked);
        let listener = Listener::add(&window, move |event: MessageEvent| {
            if docked.is_none() {
                return;
            }
            let from_frame = event.source().is_some_and(|source| js_sys::Object::is(&source, &guest_window));
            if !data_json(&event).is_some_and(|data| accept_ready(from_frame, &event.origin(), &guest, &data)) {
                return;
            }
            match offer(&guest_window, &guest) {
                Ok((halves, token)) => {
                    if let Some(docked) = docked.take() {
                        docked(halves, token);
                    }
                }
                Err(e) => log::warn!("dock: could not hand the port to {guest}: {e}"),
            }
        })?;
        Ok(HostBootstrap { _listener: listener })
    }
}

/// Post a bootstrap with a fresh token and the far port of a fresh channel to `guest` only.
fn offer(guest_window: &Window, guest: &Origin) -> Result<(Halves, Token)> {
    let token = random_token()?;
    let (tx, rx, far) = channel().map_err(|e| Error(format!("channel: {e}")))?;
    let message = to_js(&Bootstrap::new(token.clone()))?;
    guest_window.post_message_with_transfer(&message, guest.as_str(), &js_sys::Array::of1(&far)).map_err(|e| js_error("postMessage", e))?;
    Ok(((tx, rx), token))
}

/// The guest's half: asks the framing page for its bootstrap and takes the first one from its
/// parent at an accepted host origin. Dropping it stops listening.
pub struct GuestBootstrap {
    _listener: Listener,
}

impl GuestBootstrap {
    /// Whether this page is in a frame, where a host may dock it.
    pub fn framed() -> bool {
        web_sys::window().and_then(|w| w.parent().ok().flatten().map(|p| !js_sys::Object::is(&p, &w))).unwrap_or(false)
    }

    /// Listen for the bootstrap, then ask each of `hosts` for it (the browser drops a message to an
    /// origin that is not the parent's). `docked` gets the transport halves over the handed port
    /// and the token, once; every other message to the window is ignored.
    pub fn ask(hosts: Vec<Origin>, docked: impl FnOnce(Halves, Token) + 'static) -> Result<GuestBootstrap> {
        let window = web_sys::window().ok_or_else(|| Error("no window".to_owned()))?;
        let parent = window.parent().map_err(|e| js_error("window.parent", e))?.ok_or_else(|| Error("no parent window".to_owned()))?;
        let mut docked = Some(docked);
        let own_parent = parent.clone();
        let accepted = hosts.clone();
        let listener = Listener::add(&window, move |event: MessageEvent| {
            if docked.is_none() {
                return;
            }
            let from_parent = event.source().is_some_and(|source| js_sys::Object::is(&source, &own_parent));
            let Some(data) = data_json(&event) else { return };
            let ports = event.ports();
            let posted = Posted { from_parent, origin: &event.origin(), data: &data, ports: ports.length() as usize };
            let token = match accept_bootstrap(&posted, &accepted) {
                Ok(token) => token,
                Err(why) => {
                    log::debug!("dock: ignored a message to the window: {why:?}");
                    return;
                }
            };
            let Ok(port) = ports.get(0).dyn_into::<web_sys::MessagePort>() else { return };
            if let Some(docked) = docked.take() {
                log::info!("dock: docked by {}", event.origin());
                docked(halves(port), token);
            }
        })?;
        let ready = to_js(&Ready::new())?;
        for host in &hosts {
            parent.post_message(&ready, host.as_str()).map_err(|e| js_error("postMessage", e))?;
        }
        Ok(GuestBootstrap { _listener: listener })
    }
}
