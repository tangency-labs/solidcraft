//! The web binding (docs/docking-protocol.md, Transport › Web): one port of a `MessageChannel`,
//! each message one `postMessage` of a JSON value, in order. Messages carry no handles. A port
//! never says that the page at its other end went away, so this receiver delivers no `Closed`; the
//! session's liveness tells it.

use std::cell::RefCell;
use std::convert::Infallible;
use std::io;
use std::rc::Rc;

use serde::Serialize;
use serde::de::DeserializeOwned;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::closure::Closure;
use web_sys::{MessageChannel, MessageEvent, MessagePort};

use super::{Binding, MaybeSend, MessageReceiver, MessageSender, Received};

/// A browser call that failed, as the transport's error.
fn js_error(call: &str, e: &wasm_bindgen::JsValue) -> io::Error {
    io::Error::other(crate::js_failure(call, e))
}

/// A new channel: this side's two halves, and the far port to hand to the other side.
pub fn channel() -> io::Result<(Sender, Receiver, MessagePort)> {
    let channel = MessageChannel::new().map_err(|e| js_error("new MessageChannel", &e))?;
    let (tx, rx) = halves(channel.port1());
    Ok((tx, rx, channel.port2()))
}

/// The two halves over `port` (this side's end, or the one a bootstrap handed over).
pub fn halves(port: MessagePort) -> (Sender, Receiver) {
    (Sender { port: port.clone() }, Receiver { port })
}

/// The sending half.
pub struct Sender {
    port: MessagePort,
}

impl Sender {
    /// Close this side's end; the other side is not told.
    pub fn close(&self) {
        self.port.close();
    }
}

impl MessageSender for Sender {
    type Handle = Infallible;

    const BINDING: Binding = Binding::Web;

    fn send<M: Serialize>(&mut self, message: &M, _handles: Vec<Infallible>) -> io::Result<()> {
        let text = serde_json::to_string(message).map_err(io::Error::other)?;
        let value = js_sys::JSON::parse(&text).map_err(|e| js_error("JSON.parse", &e))?;
        self.port.post_message(&value).map_err(|e| js_error("postMessage", &e))
    }
}

/// The receiving half.
pub struct Receiver {
    port: MessagePort,
}

impl MessageReceiver for Receiver {
    type Handle = Infallible;

    /// Delivers from the port's own message event, so a session answers whether or not the page
    /// draws frames (a hidden `iframe` may get none).
    fn listen<M, F>(self, deliver: F) -> io::Result<()>
    where
        M: DeserializeOwned,
        F: FnMut(Received<M, Infallible>) + MaybeSend + 'static,
    {
        // One delivery for both events; the first malformed message is the last delivered.
        let deliver = Rc::new(RefCell::new(Some(deliver)));
        let on_data = Rc::clone(&deliver);
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let received = match decode(&event.data()) {
                Ok(message) => Received::Message(message, Vec::new()),
                Err(why) => Received::Malformed(why),
            };
            hand(&on_data, received);
        });
        let on_error = Closure::<dyn FnMut(MessageEvent)>::new(move |_: MessageEvent| {
            hand(&deliver, Received::Malformed("a message the browser could not read".to_owned()));
        });
        // The port owns its handlers from here on; setting `onmessage` also starts its queue.
        self.port.set_onmessageerror(Some(on_error.into_js_value().unchecked_ref()));
        self.port.set_onmessage(Some(on_message.into_js_value().unchecked_ref()));
        Ok(())
    }
}

/// Hand `received` on, unless a malformed message already ended the delivery.
fn hand<M, F: FnMut(Received<M, Infallible>)>(deliver: &RefCell<Option<F>>, received: Received<M, Infallible>) {
    let last = matches!(received, Received::Malformed(_));
    let mut slot = deliver.borrow_mut();
    if let Some(deliver) = slot.as_mut() {
        deliver(received);
    }
    if last {
        slot.take();
    }
}

/// A received `data` as the expected JSON: structured clone may carry values JSON has no form for.
fn decode<M: DeserializeOwned>(data: &wasm_bindgen::JsValue) -> Result<M, String> {
    let text = js_sys::JSON::stringify(data).map_err(|e| js_error("JSON.stringify", &e).to_string())?;
    let text = text.as_string().ok_or_else(|| "a message with no JSON form".to_owned())?;
    serde_json::from_str(&text).map_err(|e| format!("a message that is not an envelope: {e}"))
}
