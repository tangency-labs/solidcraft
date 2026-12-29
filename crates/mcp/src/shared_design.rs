//! Clients of one HTTP server share one design (`solidcraft-cli mcp --http`), so a client's edit can
//! land on a design another client changed since it last called (#31720). The server says in the
//! reply to that edit that the design was not as the client left it.
//!
//! Only what a client's own calls change is counted: each call that may change the design is
//! compared with the design before it, so nothing is asked twice and a client is never told of its
//! own work.

use std::collections::HashMap;

use serde_json::Value;

use crate::backend::Backend;

/// What the reply to an edit carries when another client changed the design since this client's
/// last call.
pub(crate) const NOTE: &str = "Another client of this server changed the design (or opened, saved or replaced it) since your last call, and this call \
     ran on the design as that client left it. Read it again (`inspect_design`) before relying on names, picks or the file it saves to.";

/// Clients remembered. More than a server admits at once (`HttpConfig`'s default), so only clients
/// long gone are forgotten; one forgotten is taken for new and told nothing.
const MAX_CLIENTS: usize = 512;

/// The design as a client may rely on it: which one, its revision and the file it saves to.
pub(crate) struct Mark {
    design: Option<(String, u64)>,
    path: Option<String>,
}

impl Mark {
    fn take(b: &mut dyn Backend) -> Self {
        Self { design: b.design_state().map(|s| (s.document_id, s.revision)), path: b.design_path() }
    }
    /// Whether the design is another than `before`. A design that could not be asked for (an app
    /// that does not answer) tells nothing.
    fn differs(&self, before: &Self) -> bool {
        self.path != before.path || matches!((&self.design, &before.design), (Some(now), Some(then)) if now != then)
    }
}

/// How often clients changed the design, and how much of it each has seen.
#[derive(Default)]
pub(crate) struct SharedDesign {
    /// The client the call being answered comes from: `None` on a server with one client.
    client: Option<String>,
    /// Calls that changed the design so far.
    changes: u64,
    /// For each client, `changes` as it was when it last saw the design.
    seen: HashMap<String, u64>,
}

impl SharedDesign {
    /// The next call comes from `client`.
    pub(crate) fn set_client(&mut self, client: &str) {
        self.client = Some(client.to_owned());
        if !self.seen.contains_key(client) {
            // New here: it knows nothing of the design that could be out of date.
            if self.seen.len() >= MAX_CLIENTS
                && let Some(oldest) = self.seen.iter().min_by_key(|(_, seen)| **seen).map(|(id, _)| id.clone())
            {
                self.seen.remove(&oldest);
            }
            self.seen.insert(client.to_owned(), self.changes);
        }
    }

    /// The design before a call that may change it, when there is another client to tell of it.
    pub(crate) fn before(&self, b: &mut dyn Backend) -> Option<Mark> {
        (self.client.is_some() && self.seen.len() > 1).then(|| Mark::take(b))
    }

    /// After such a call: whether another client had changed the design since this one last saw
    /// it. From here on this client has seen it.
    pub(crate) fn after(&mut self, b: &mut dyn Backend, before: Option<Mark>) -> bool {
        let Some(client) = &self.client else { return false };
        let behind = self.seen.get(client).is_some_and(|seen| *seen < self.changes);
        if before.is_some_and(|before| Mark::take(b).differs(&before)) {
            self.changes += 1;
        }
        self.seen.insert(client.clone(), self.changes);
        behind
    }

    /// The client read the design itself.
    pub(crate) fn read(&mut self) {
        if let Some(client) = &self.client {
            self.seen.insert(client.clone(), self.changes);
        }
    }
}

/// Whether tool `name` with `args` shows the design as it stands, so that its client knows it again.
pub(crate) fn reads_design(name: &str, args: &Value) -> bool {
    // Another tab of the app than the one shown.
    if args.get("document").is_some_and(|d| !d.is_null()) {
        return false;
    }
    let command = match name {
        "inspect_design" => return true,
        "execute" => args.get("command"),
        "call_command" => args.get("id"),
        _ => None,
    };
    command
        .and_then(Value::as_str)
        .and_then(solidcraft_engine::normalize_command_id)
        .is_some_and(|id| matches!(id, "document.inspect" | "document.revision"))
}
