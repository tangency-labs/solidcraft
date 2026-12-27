//! Commands evaluated ahead in another instance of the app: the web app's compute worker, which
//! runs the same wasm beside the page. The web has no threads, so this is how it gets what the
//! desktop gets from [`Session::ahead`] on a thread: the page goes on drawing while the worker
//! evaluates, then the page primes its session with what came back ([`Session::prime`]) and runs
//! the commands for real, taking every feature result whose inputs match instead of computing it.
//!
//! What goes over is a design container: the request holds the document as it is before the
//! commands, the reply the document they end with and its model cache (every feature's result in
//! the native B-rep encoding, as a saved design keeps them, [`solidcraft_doc::Model::saved`]).
//! Nothing here can change a result: priming only offers results, and a feature takes one only
//! where its inputs on the page are the ones it was evaluated for. A worker that evaluated
//! something else (a linked file it could not read, a design changed meanwhile) just leaves the
//! page to evaluate those features itself, as it does today.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::sync::Arc;

use serde_json::Value;

use crate::{EngineError, Evaluated, Result, Session};

const MAGIC: &[u8; 4] = b"SCA1";
/// Largest request: the design as it stands, without its model.
pub const MAX_REQUEST: usize = 512 << 20;
/// Largest reply: the design the commands end with and its model cache.
pub const MAX_REPLY: usize = 1 << 30;
/// Most commands one request evaluates.
const MAX_COMMANDS: usize = 10_000;

fn bad(message: impl Into<String>) -> EngineError {
    EngineError::Other(format!("evaluating ahead in the browser worker: {}", message.into()))
}

/// The request for evaluating `commands` ahead of `session`, starting from `start` (the
/// session's document, or the one an undo or redo step goes back to, with no commands).
pub fn request(start: &solidcraft_doc::Document, commands: &[(String, Value)]) -> Result<Vec<u8>> {
    if commands.len() > MAX_COMMANDS {
        return Err(bad("too many commands"));
    }
    let listed: Vec<Value> = commands.iter().map(|(id, params)| serde_json::json!([id, params])).collect();
    let listed = solidcraft_doc::json_layout::to_compact_bytes(&listed).map_err(|e| bad(e.to_string()))?;
    let design =
        solidcraft_io::write_design_container_with_compression(start, solidcraft_io::DesignCompression::Fast).map_err(|e| bad(e.to_string()))?;
    let length = u32::try_from(listed.len()).map_err(|_| bad("commands too long"))?;
    let mut bytes = Vec::with_capacity(MAGIC.len() + 4 + listed.len() + design.len());
    bytes.extend(MAGIC);
    bytes.extend(length.to_le_bytes());
    bytes.extend(listed);
    bytes.extend(design);
    if bytes.len() > MAX_REQUEST {
        return Err(bad("the design is too large to send"));
    }
    Ok(bytes)
}

fn read_request(bytes: &[u8]) -> Result<(Vec<(String, Value)>, solidcraft_doc::Document)> {
    if bytes.len() > MAX_REQUEST {
        return Err(bad("request too large"));
    }
    let rest = bytes.strip_prefix(MAGIC.as_slice()).ok_or_else(|| bad("not a request"))?;
    let (length, rest) = rest.split_at_checked(4).ok_or_else(|| bad("truncated request"))?;
    let length = u32::from_le_bytes(length.try_into().map_err(|_| bad("truncated request"))?) as usize;
    let (listed, design) = rest.split_at_checked(length).ok_or_else(|| bad("truncated request"))?;
    let listed: Vec<(String, Value)> = serde_json::from_slice(listed).map_err(|e| bad(e.to_string()))?;
    if listed.len() > MAX_COMMANDS {
        return Err(bad("too many commands"));
    }
    let (doc, _) = solidcraft_io::read_design_with_model(design).map_err(|e| bad(e.to_string()))?;
    Ok((listed, doc))
}

/// The worker's side: a session it keeps from one request to the next, so the features a request
/// leaves as they were come from its evaluation cache rather than being evaluated again.
#[derive(Default)]
pub struct Mirror(Option<Session>);

impl Mirror {
    /// Evaluate a [`request`]'s commands and reply with the document they end with and its model.
    /// No commands (an undo or redo step) evaluates the design the request holds, as it is.
    pub fn answer(&mut self, request: &[u8]) -> Result<Vec<u8>> {
        let (commands, doc) = read_request(request)?;
        let session = self.0.get_or_insert_with(Session::default);
        session.doc = Arc::new(doc);
        let (doc, saved) = if commands.is_empty() {
            session.refresh();
            let doc = session.doc.clone();
            let saved = session.model.saved(&doc);
            (doc, saved)
        } else {
            let (doc, evaluated) = session.ahead().evaluate_with_document(&commands, &std::sync::atomic::AtomicUsize::new(0), false)?;
            let saved = evaluated.0.saved(&doc);
            (doc, saved)
        };
        let saved = saved.ok_or_else(|| bad("the evaluation has no model to keep"))?;
        // Written for the page next door, not for a disk: Deflate's fastest level.
        let fastest = *solidcraft_io::SAVED_MODEL_LEVELS.start();
        let reply = solidcraft_io::with_saved_model_level(Some(fastest), || {
            solidcraft_io::write_design_container_with_cache(&doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved))
        })
        .map_err(|e| bad(e.to_string()))?;
        if reply.len() > MAX_REPLY {
            return Err(bad("the evaluation is too large to send"));
        }
        Ok(reply)
    }
}

/// The page's side: what a worker's [`Mirror::answer`] evaluated, for [`Session::prime`].
pub fn evaluated(reply: &[u8]) -> Result<Evaluated> {
    if reply.len() > MAX_REPLY {
        return Err(bad("reply too large"));
    }
    let (doc, saved) = solidcraft_io::read_design_with_model(reply).map_err(|e| bad(e.to_string()))?;
    let saved = saved.ok_or_else(|| bad("the reply holds no model"))?;
    solidcraft_doc::Model::adopt_whole(&doc, &saved).map(Evaluated).map_err(|e| bad(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use solidcraft_geom::MeshGeom;

    fn run(s: &mut Session, id: &str, params: Value) -> Value {
        s.execute(id, &params).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    fn part() -> Session {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "40 mm"}));
        run(&mut s, "solid.box", json!({"length": "w", "width": 30, "height": 10, "body_name": "Block"}));
        run(&mut s, "solid.chamfer", json!({"edges": [[10, 0, 10]], "distance": 1}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 20, "corner": [2, 2, 0], "operation": "cut"}));
        s
    }

    /// Evaluated in another instance and sent back as bytes, the commands are not evaluated
    /// again on the page: every feature is taken from the reply, and the bodies are the same as
    /// evaluating them here.
    #[test]
    fn commands_evaluated_in_the_worker_are_not_evaluated_again() {
        let mut s = part();
        let commands = vec![("parameters.change".to_string(), json!({"name": "w", "expression": "50 mm"}))];
        let mut worker = Mirror::default();
        let reply = worker.answer(&request(&s.doc, &commands).unwrap()).unwrap();
        let ahead = evaluated(&reply).unwrap();
        let mut here = s.scratch();
        s.model.cache = Default::default();
        s.prime(&ahead);
        let r = run(&mut s, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
        s.unprime();
        assert_eq!((&r["recomputed"], &r["restored"]), (&json!(0), &json!(3)), "every feature taken from the worker: {r}");
        here.model.cache = Default::default();
        let r = run(&mut here, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
        assert_eq!(r["recomputed"], 3, "without it, all evaluated again: {r}");
        for (a, b) in s.model.state().bodies.iter().zip(&here.model.state().bodies) {
            assert_eq!((&a.name, a.mesh().bounds()), (&b.name, b.mesh().bounds()));
        }
    }

    /// The worker keeps its session: a second request evaluates only what changed there, and its
    /// reply still primes every feature on the page.
    #[test]
    fn the_worker_evaluates_only_what_changed_since_its_last_request() {
        let mut s = part();
        let mut worker = Mirror::default();
        let first = vec![("parameters.change".to_string(), json!({"name": "w", "expression": "50 mm"}))];
        worker.answer(&request(&s.doc, &first).unwrap()).unwrap();
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
        let move_cut = vec![("timeline.roll_to".to_string(), json!({"position": 2}))];
        let reply = worker.answer(&request(&s.doc, &move_cut).unwrap()).unwrap();
        let ahead = evaluated(&reply).unwrap();
        s.model.cache = Default::default();
        s.prime(&ahead);
        let r = run(&mut s, "timeline.roll_to", json!({"position": 2}));
        s.unprime();
        assert_eq!(r.get("recomputed").cloned().unwrap_or(json!(0)), json!(0), "{r}");
    }

    /// Undo and redo send no command, only the design their step goes back to: the worker
    /// evaluates that design as it is, and the page's undo or redo then takes every feature from
    /// the reply, with the bodies the page would have evaluated itself.
    #[test]
    fn undo_and_redo_evaluated_in_the_worker_are_not_evaluated_again() {
        let mut s = part();
        // As a page whose undo steps have lost their evaluations, with nothing cached.
        s.set_keep_step_evaluations(false);
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "50 mm"}));
        let mut worker = Mirror::default();
        for step in ["edit.undo", "edit.redo"] {
            let start = if step == "edit.undo" { &s.undo } else { &s.redo };
            let start = start.last().map(|snapshot| snapshot.doc.clone()).unwrap();
            let reply = worker.answer(&request(&start, &[]).unwrap()).unwrap();
            let ahead = evaluated(&reply).unwrap();
            let mut here = s.scratch();
            here.undo.clone_from(&s.undo);
            here.redo.clone_from(&s.redo);
            here.model.cache = Default::default();
            s.model.cache = Default::default();
            s.prime(&ahead);
            run(&mut s, step, json!({}));
            s.unprime();
            assert_eq!(s.model.last_recomputed, 0, "{step}: every feature taken from the worker");
            run(&mut here, step, json!({}));
            assert!(here.model.last_recomputed > 0, "{step}: without it, evaluated again");
            let bounds = |s: &Session| s.model.state().bodies.iter().map(|b| (b.name.clone(), b.mesh().bounds())).collect::<Vec<_>>();
            assert_eq!(bounds(&s), bounds(&here), "{step}: the same bodies");
        }
    }

    /// A request or reply that isn't one, or is cut short, is refused, never a panic.
    #[test]
    fn malformed_requests_and_replies_are_refused() {
        let s = part();
        let bytes = request(&s.doc, &[]).unwrap();
        let mut worker = Mirror::default();
        for cut in [0, 3, 4, 7, 9, bytes.len() / 2, bytes.len() - 1] {
            assert!(worker.answer(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        assert!(worker.answer(b"SCA1\xff\xff\xff\xff").is_err());
        assert!(evaluated(b"").is_err());
        assert!(evaluated(&bytes).is_err(), "a request is not a reply");
    }
}
