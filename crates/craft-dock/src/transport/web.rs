//! The web binding (docs/docking-protocol.md, Transport › Web): one port of a `MessageChannel`,
//! each message one `postMessage` of an array, in order: the envelope (a JSON value), then the
//! handles beside it, `ArrayBuffer`s transferred with it (bytes the message names). A port
//! never says that the page at its other end went away, so this receiver delivers no `Closed`; the
//! session's liveness tells it.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;

use serde::Serialize;
use serde::de::DeserializeOwned;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::closure::Closure;
use web_sys::{MessageChannel, MessageEvent, MessagePort};

use super::{Binding, Blob, MaybeSend, MessageReceiver, MessageSender, Received};

/// What travels beside a message: bytes, transferred, never copied through JSON.
pub type Handle = js_sys::ArrayBuffer;

impl Blob for js_sys::ArrayBuffer {
    fn of(bytes: &[u8]) -> io::Result<Self> {
        Ok(js_sys::Uint8Array::from(bytes).buffer())
    }

    fn read(self, len: u64) -> io::Result<Vec<u8>> {
        super::whole(js_sys::Uint8Array::new(&self).to_vec(), len)
    }
}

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
    type Handle = Handle;

    const BINDING: Binding = Binding::Web;

    fn send<M: Serialize>(&mut self, message: &M, handles: Vec<Handle>) -> io::Result<()> {
        let text = serde_json::to_string(message).map_err(io::Error::other)?;
        let value = js_sys::JSON::parse(&text).map_err(|e| js_error("JSON.parse", &e))?;
        let data = js_sys::Array::of1(&value);
        let transfer = js_sys::Array::new();
        for handle in handles {
            data.push(&handle);
            transfer.push(&handle);
        }
        self.port.post_message_with_transferable(&data, &transfer).map_err(|e| js_error("postMessage", &e))
    }
}

/// The receiving half.
pub struct Receiver {
    port: MessagePort,
}

impl MessageReceiver for Receiver {
    type Handle = Handle;

    /// Delivers from the port's own message event, so a session answers whether or not the page
    /// draws frames (a hidden `iframe` may get none).
    fn listen<M, F>(self, deliver: F) -> io::Result<()>
    where
        M: DeserializeOwned,
        F: FnMut(Received<M, Handle>) + MaybeSend + 'static,
    {
        // One delivery for both events; the first malformed message is the last delivered.
        let deliver = Rc::new(RefCell::new(Some(deliver)));
        let on_data = Rc::clone(&deliver);
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let received = match decode(&event.data()) {
                Ok((message, handles)) => Received::Message(message, handles),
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
fn hand<M, F: FnMut(Received<M, Handle>)>(deliver: &RefCell<Option<F>>, received: Received<M, Handle>) {
    let last = matches!(received, Received::Malformed(_));
    let mut slot = deliver.borrow_mut();
    if let Some(deliver) = slot.as_mut() {
        deliver(received);
    }
    if last {
        slot.take();
    }
}

/// A received `data`: its envelope as the expected JSON (structured clone may carry values JSON has
/// no form for), and the `ArrayBuffer`s after it.
fn decode<M: DeserializeOwned>(data: &wasm_bindgen::JsValue) -> Result<(M, Vec<Handle>), String> {
    let parts: &js_sys::Array = data.dyn_ref().ok_or_else(|| "a message that is not an array".to_owned())?;
    let text = js_sys::JSON::stringify(&parts.get(0)).map_err(|e| js_error("JSON.stringify", &e).to_string())?;
    let text = text.as_string().ok_or_else(|| "a message with no JSON form".to_owned())?;
    let message = serde_json::from_str(&text).map_err(|e| format!("a message that is not an envelope: {e}"))?;
    let handles = (1..parts.length())
        .map(|at| parts.get(at).dyn_into::<Handle>().map_err(|_| "a handle that is not an ArrayBuffer".to_owned()))
        .collect::<Result<_, _>>()?;
    Ok((message, handles))
}
