//! What a feature's material does when it is joined: the test the feature windows use to choose
//! Join, New Body or Cut by themselves (#6901). It runs the Join itself, so it agrees with the
//! result OK makes, and with the warning a Join apart gets (#4434).

use serde_json::Value;

use crate::Session;

/// The most commands a feature window previews at once.
const MAX_COMMANDS: usize = 64;

/// What a feature's material makes, joined to the bodies it may join.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Addition {
    /// It would be a separate piece (or there is no body to join): a New Body.
    Apart,
    /// It makes one body with what it touches: a Join.
    Joins,
    /// It adds no material: it lies inside a body (a Cut, where the window offers one).
    Inside,
}

/// What `cmds` (a feature window's commands, with operation New Body or Join) make when run with
/// Join (see [`crate::Ahead::addition`]).
pub fn addition(s: &Session, cmds: &[(String, Value)], inside: bool) -> Option<Addition> {
    s.ahead().addition(cmds, inside).0
}

impl crate::Ahead {
    /// What `cmds` (a feature window's commands, with operation New Body or Join) make when run
    /// with Join, and, when they join, the Join evaluated (OK takes it rather than computing it
    /// again, [`crate::Session::prime`]). `inside`: tell material lying inside a body
    /// ([`Addition::Inside`]) from material that joins. None when they have no such operation
    /// (Combine, a Cut chosen by hand, a feature without one), the model has no body, or the Join
    /// fails.
    ///
    /// Material that touches no body can't be fused to one: that is found from the material alone
    /// and a contact test, without waiting for the Join (a boolean that takes seconds on a large
    /// body), which runs beside them and is stopped then.
    pub fn addition(self, cmds: &[(String, Value)], inside: bool) -> (Option<Addition>, Option<crate::Evaluated>) {
        let s = self.0;
        let before = s.model.state();
        if cmds.is_empty() || cmds.len() > MAX_COMMANDS || before.bodies.is_empty() {
            return (None, None);
        }
        let (Some(alone), Some(joined)) = (with_operation(cmds, "new"), with_operation(cmds, "join")) else { return (None, None) };
        // The Join starts now, beside the material alone and its contact test (T-4536): both
        // build the tool, and the Join waited for the other's build and test before its own.
        // When the material turns out to touch nothing, the Join is asked to stop.
        let material = s.scratch();
        let join = Joining::start(s, joined.clone());
        let s = material;
        let Ok(tools) = s.preview(&alone) else {
            join.stop();
            return (None, None);
        };
        let tools: Vec<&solidcraft_doc::ModelBody> = tools.after.bodies.iter().filter(|b| tools.before.body(&b.name).is_none()).collect();
        // Every body the Join could take part in (its scope is narrower): none touched, none joined.
        let named: Vec<String> = joined
            .iter()
            .flat_map(|(_, p)| {
                let p = p.get("params").filter(|_| p.get("command").is_some()).unwrap_or(p);
                crate::params::string_list_or_default(p, "targets").into_iter().chain(crate::params::string_list_or_default(p, "participants"))
            })
            .collect();
        let candidates: Vec<&solidcraft_doc::ModelBody> = before
            .bodies
            .iter()
            .filter(|b| named.is_empty() || named.iter().any(|n| n == "*" || *n == b.name))
            .filter(|b| !b.body.is_mesh())
            .collect();
        // A body named in another component is stored in that component's own frame, not the
        // tool's: only the Join, which places it, can tell whether they meet (#32041).
        let elsewhere = !named.is_empty() && candidates.iter().any(|b| s.doc.model_body_component(b) != s.active_component);
        if !elsewhere && !tools.is_empty() && !tools.iter().any(|t| candidates.iter().any(|b| t.body.meets(&b.body).unwrap_or(true))) {
            join.stop();
            return (Some(Addition::Apart), None);
        }
        let Some(after) = join.finish() else { return (None, None) };
        let state = after.model.state();
        // A Join with nothing to join makes a new body.
        if state.bodies.iter().any(|b| before.body(&b.name).is_none()) || !solidcraft_doc::join_pieces_added(&before, &state).is_empty() {
            return (Some(Addition::Apart), None);
        }
        if inside && adds_nothing(&before, &state, &tools) {
            return (Some(Addition::Inside), None);
        }
        if let Ok(world) = after.world_state() {
            world.warm_display();
        }
        (Some(Addition::Joins), Some(crate::Evaluated(after.model)))
    }
}

/// The Join of [`crate::Ahead::addition`], evaluated on its own thread beside the material alone
/// (one after the other where there are no threads).
struct Joining {
    #[cfg(not(target_arch = "wasm32"))]
    running: Option<(std::sync::mpsc::Receiver<Option<crate::Session>>, std::sync::Arc<solidcraft_doc::progress::Progress>)>,
    #[cfg(target_arch = "wasm32")]
    waiting: Option<(crate::Session, Vec<(String, Value)>)>,
}

impl Joining {
    #[cfg(not(target_arch = "wasm32"))]
    fn start(s: crate::Session, joined: Vec<(String, Value)>) -> Joining {
        let (tx, rx) = std::sync::mpsc::channel();
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        let watching = progress.clone();
        let spawned = solidcraft_kernel::kernel_thread("join ahead").spawn(solidcraft_doc::worker_scope::carrying(move || {
            let stop = s.stop.clone();
            let after = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let runs_on = s.doc.runs_on.clone();
                runs_on.run(|| {
                    stop.within(|| solidcraft_doc::progress::watch(watching, || s.preview_in_place(&joined, None).ok().map(|(after, _)| after)))
                })
            }))
            .ok()
            .flatten();
            let _ = tx.send(after);
        }));
        Joining { running: spawned.ok().map(|_| (rx, progress)) }
    }

    #[cfg(target_arch = "wasm32")]
    fn start(s: crate::Session, joined: Vec<(String, Value)>) -> Joining {
        Joining { waiting: Some((s, joined)) }
    }

    /// The material touches nothing (or has none): the Join is not wanted.
    fn stop(self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((_, progress)) = &self.running {
            progress.cancel();
        }
    }

    /// The session after the Join; None when it failed, or its watcher stopped it.
    #[cfg(not(target_arch = "wasm32"))]
    fn finish(self) -> Option<crate::Session> {
        let (rx, progress) = self.running?;
        loop {
            match rx.recv_timeout(std::time::Duration::from_millis(20)) {
                Ok(after) => return after.filter(|_| !progress.is_cancelled()),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
                // The check this runs in was stopped (its window closed, or its inputs changed):
                // the Join stops with it.
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if solidcraft_doc::progress::cancelled() => progress.cancel(),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn finish(self) -> Option<crate::Session> {
        let (s, joined) = self.waiting?;
        s.preview_in_place(&joined, None).ok().map(|(after, _)| after)
    }
}

/// Whether the Join from `before` to `after` added (next to) no volume: its material lies inside
/// the bodies.
fn adds_nothing(before: &solidcraft_doc::ModelState, after: &solidcraft_doc::ModelState, tools: &[&solidcraft_doc::ModelBody]) -> bool {
    let vol = |b: &solidcraft_doc::ModelBody| b.body.volume_at(0.0).unwrap_or(0.0);
    let (mut had, mut have) = (0.0, 0.0);
    for was in &before.bodies {
        match after.body(&was.name) {
            Some(now) if now.body.same_shape(&was.body) => {}
            Some(now) => {
                had += vol(was);
                have += vol(now);
            }
            None => had += vol(was),
        }
    }
    let material: f64 = tools.iter().map(|t| vol(t)).sum();
    material > 0.0 && (have - had) < material * 0.01
}

/// `cmds` with their New Body or Join operation set to `op`; None when none has one.
fn with_operation(cmds: &[(String, Value)], op: &str) -> Option<Vec<(String, Value)>> {
    let mut out = cmds.to_vec();
    let mut any = false;
    for (command, p) in &mut out {
        let inner = p.get("command").and_then(Value::as_str).unwrap_or(command.as_str());
        if inner == "solid.combine" {
            return None;
        }
        let fields = if p.get("command").is_some() { p.get_mut("params")? } else { p };
        if let Some(o) = fields.get_mut("operation")
            && o.as_str().is_some_and(|o| o == "new" || o == "join")
        {
            *o = Value::from(op);
            any = true;
            // Whether the body a Join runs to joins too belongs to a Join alone: a New Body
            // refuses it.
            if op != "join"
                && let Some(map) = fields.as_object_mut()
            {
                map.remove("to_body_apart");
            }
        }
    }
    any.then_some(out)
}

#[cfg(test)]
#[path = "join_pieces_tests.rs"]
mod tests;
