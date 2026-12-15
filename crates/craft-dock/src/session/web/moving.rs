//! Moving a guest's state from the page a session leaves to the page it moves to
//! (docs/docking-protocol.md, "Session › Undocking"), over the move's channel the host brokers: one
//! end goes to the new page in its bootstrap, the other to the old page ([`super::bootstrap`]).
//!
//! The old page sends the state once, `{ craftDock: 2, state, blobs }`: `state` a JSON value the
//! guest reads, `blobs` its bytes, each an `ArrayBuffer` transferred, never copied. The new page
//! answers once it holds it ([`Taken`]). Both are structured messages between the two pages:
//! nothing goes through storage, which the browser partitions by the page on top.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use web_sys::{MessageChannel, MessageEvent, MessagePort};

use super::{PROTOCOL, Taken};
use crate::{Error, Result};

/// The message's fields.
const CRAFT_DOCK: &str = "craftDock";
const STATE: &str = "state";
const BLOBS: &str = "blobs";

/// A guest's state as it moves: what the guest reads, and its bytes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub state: serde_json::Value,
    pub blobs: Vec<Vec<u8>>,
}

fn js_error(call: &str, e: &JsValue) -> Error {
    Error(crate::js_failure(call, e))
}

/// A move's channel: the end for the page the session leaves, and the end for the page it moves to.
pub fn channel() -> Result<(MessagePort, MessagePort)> {
    let channel = MessageChannel::new().map_err(|e| js_error("new MessageChannel", &e))?;
    Ok((channel.port1(), channel.port2()))
}

/// The page a session leaves: send `state` over `port`; `taken` hears the new page's answer, once.
/// The port goes with the answer.
pub fn send(port: MessagePort, state: State, taken: impl FnOnce(std::result::Result<(), String>) + 'static) -> Result<()> {
    let message = js_sys::Object::new();
    let set = |key: &str, value: &JsValue| js_sys::Reflect::set(&message, &JsValue::from_str(key), value).map_err(|e| js_error("Reflect.set", &e));
    set(CRAFT_DOCK, &JsValue::from(PROTOCOL))?;
    let text = serde_json::to_string(&state.state).map_err(|e| Error(format!("the state did not write: {e}")))?;
    set(STATE, &js_sys::JSON::parse(&text).map_err(|e| js_error("JSON.parse", &e))?)?;
    let blobs = js_sys::Array::new();
    let transfer = js_sys::Array::new();
    for blob in &state.blobs {
        let bytes = js_sys::Uint8Array::from(blob.as_slice());
        transfer.push(&bytes.buffer());
        blobs.push(&bytes);
    }
    set(BLOBS, &blobs)?;
    let taken = Rc::new(RefCell::new(Some(taken)));
    let answered = Rc::clone(&taken);
    let held = port.clone();
    let on_answer = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let answer = answer_of(&event.data());
        if let Some(taken) = answered.borrow_mut().take() {
            held.close();
            taken(answer);
        }
    });
    // The port owns its handler from here on; setting `onmessage` also starts its queue.
    port.set_onmessage(Some(on_answer.into_js_value().unchecked_ref()));
    port.post_message_with_transferable(&message, &transfer).map_err(|e| js_error("postMessage", &e))
}

/// The new page's answer, as the old page reads it.
fn answer_of(data: &JsValue) -> std::result::Result<(), String> {
    let text = js_sys::JSON::stringify(data).ok().and_then(|text| text.as_string()).ok_or("an answer with no JSON form")?;
    let taken: Taken = serde_json::from_str(&text).map_err(|e| format!("an answer that is not a move's: {e}"))?;
    taken.result()
}

/// How the page a session moves to answers the move, once it holds the state (or could not take it).
pub struct Reply {
    port: MessagePort,
}

impl Reply {
    /// Answer the page the session leaves; the port goes with it.
    pub fn taken(self, result: std::result::Result<(), String>) {
        let answer = serde_json::to_string(&Taken::new(result))
            .map_err(|e| Error(e.to_string()))
            .and_then(|text| js_sys::JSON::parse(&text).map_err(|e| js_error("JSON.parse", &e)));
        let sent = answer.and_then(|answer| self.port.post_message(&answer).map_err(|e| js_error("postMessage", &e)));
        if let Err(e) = sent {
            log::warn!("dock: the move was not answered: {e}");
        }
        self.port.close();
    }
}

/// The page a session moves to: `arrived` gets the state sent over `port`, once, with the [`Reply`]
/// that answers it; a message that is not a state is answered as not taken.
pub fn receive(port: MessagePort, arrived: impl FnOnce(State, Reply) + 'static) -> Result<()> {
    let arrived = Rc::new(RefCell::new(Some(arrived)));
    let held = port.clone();
    let on_state = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let Some(arrived) = arrived.borrow_mut().take() else { return };
        let reply = Reply { port: held.clone() };
        match state_of(&event.data()) {
            Ok(state) => arrived(state, reply),
            Err(why) => reply.taken(Err(why)),
        }
    });
    port.set_onmessage(Some(on_state.into_js_value().unchecked_ref()));
    Ok(())
}

/// A received message as a state.
fn state_of(data: &JsValue) -> std::result::Result<State, String> {
    let get = |key: &str| js_sys::Reflect::get(data, &JsValue::from_str(key)).map_err(|e| crate::js_failure("Reflect.get", &e));
    if get(CRAFT_DOCK)?.as_f64() != Some(f64::from(PROTOCOL)) {
        return Err("not a state of this docking protocol".to_owned());
    }
    let text = js_sys::JSON::stringify(&get(STATE)?).ok().and_then(|text| text.as_string()).ok_or("a state with no JSON form")?;
    let state = serde_json::from_str(&text).map_err(|e| format!("a state that does not read: {e}"))?;
    let blobs = get(BLOBS)?.dyn_into::<js_sys::Array>().map_err(|_| "a state whose blobs are not a list")?;
    let blobs = blobs
        .iter()
        .map(|blob| blob.dyn_into::<js_sys::Uint8Array>().map(|bytes| bytes.to_vec()).map_err(|_| "a blob that is not bytes".to_owned()))
        .collect::<std::result::Result<_, _>>()?;
    Ok(State { state, blobs })
}
