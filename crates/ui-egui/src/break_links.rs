//! Break Link from the ribbon, a menu, a key or command search: the link of each component asked
//! for, one undo step each, computed beside the window ([`crate::deferred`]) since the linked
//! design's whole history comes in (#37964). The status line says so once the last one is broken.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use solidcraft_engine::io::vfs::ThreadContext;

use crate::SolveApp;

pub(crate) const COMMAND: &str = "component.break_link";

/// The links one press breaks.
pub(crate) struct BreakLinks {
    /// Those still computing or waiting their turn, in order.
    waiting: Vec<Waiting>,
    /// The names of the components whose link is broken.
    broken: Vec<String>,
    /// One was broken with warnings or notices: they stay on the status line, not the plain done
    /// (#34020, #36025).
    said: bool,
    /// Asked for in a component's menu, where a failure is said as any menu command's is.
    menu: bool,
    /// The files whoever asked may read, for the worker and for a link that starts later.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    files: ThreadContext,
}

struct Waiting {
    component: u64,
    name: String,
    /// Its operation ([`crate::operations::serial`]).
    serial: u64,
}

impl BreakLinks {
    /// Say which links were broken, as nothing else on the screen changes.
    fn report(self, app: &mut SolveApp) {
        if !self.said && !self.broken.is_empty() {
            app.set_localized_status(tr!(app, "ui.break_link_done", name = &self.broken.join(", ")), false);
        }
    }
}

/// Break the links of `components`, in order; the first that fails ends it, and those broken
/// before it stay broken. A link already being broken is left to the press that asked first.
pub(crate) fn start(app: &mut SolveApp, components: Vec<u64>, menu: bool) {
    forget_dropped(app);
    let under_way: BTreeSet<u64> = app.breaking_links.iter().flat_map(|links| &links.waiting).map(|w| w.component).collect();
    let waiting: Vec<Waiting> = components
        .into_iter()
        .filter(|component| !under_way.contains(component))
        .map(|component| Waiting {
            component,
            name: app.session.doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap_or_default(),
            serial: crate::operations::serial(),
        })
        .collect();
    if waiting.is_empty() {
        return;
    }
    let asked: Vec<(u64, u64)> = waiting.iter().map(|w| (w.component, w.serial)).collect();
    app.breaking_links.push(BreakLinks { waiting, broken: Vec::new(), said: false, menu, files: ThreadContext::current() });
    for (component, serial) in asked {
        if at(app, serial).is_none() {
            // One before it failed.
            return;
        }
        let result = app.run_heavy_as(COMMAND, json!({ "component": component }), serial);
        if !app.heavy_waiting(serial) {
            finished(app, serial, &result);
        }
    }
}

/// Which press the operation `serial` belongs to.
fn at(app: &SolveApp, serial: u64) -> Option<usize> {
    app.breaking_links.iter().position(|links| links.waiting.iter().any(|w| w.serial == serial))
}

/// The files the operation `serial` may read.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn files(app: &SolveApp, serial: u64) -> Option<ThreadContext> {
    app.breaking_links.get(at(app, serial)?).map(|links| links.files.clone())
}

/// The operation `serial` ran: when it broke a link, the next one goes on or the last one says so.
pub(crate) fn finished(app: &mut SolveApp, serial: u64, result: &Result<Value, String>) {
    let Some(at) = at(app, serial) else { return };
    let mut links = app.breaking_links.remove(at);
    match result {
        Ok(reply) => {
            links.said |= ["warnings", "notices"].iter().any(|key| reply.get(*key).and_then(Value::as_array).is_some_and(|w| !w.is_empty()));
            if let Some(done) = links.waiting.iter().position(|w| w.serial == serial) {
                links.broken.push(links.waiting.remove(done).name);
            }
            if links.waiting.is_empty() {
                links.report(app);
            } else {
                app.breaking_links.insert(at, links);
            }
        }
        Err(why) => {
            app.deferred_queue.retain(|(_, _, queued)| !links.waiting.iter().any(|w| w.serial == *queued));
            if !links.menu {
                app.set_status(why.clone(), true);
            }
        }
    }
}

/// Links whose computation was dropped (Cancel) keep their file; those broken before are said.
pub(crate) fn forget_dropped(app: &mut SolveApp) {
    for mut links in std::mem::take(&mut app.breaking_links) {
        links.waiting.retain(|w| app.heavy_waiting(w.serial));
        if links.waiting.is_empty() {
            links.report(app);
        } else {
            app.breaking_links.push(links);
        }
    }
}
