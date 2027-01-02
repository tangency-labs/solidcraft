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

/// The design as a client may rely on it: which one, its revision and the file it saves to.
pub(crate) struct Mark {
    /// `None`: it could not be asked for (an app at work, or none).
    design: Option<(String, u64)>,
    /// Only a design in this process says it. Over the bridge `saved` of [`SharedDesign::after`]
    /// stands in for it.
    path: Option<String>,
}

impl Mark {
    fn take(b: &mut dyn Backend) -> Self {
        Self { design: b.design_state().map(|s| (s.document_id, s.revision)), path: b.design_path() }
    }
    /// Whether the design is another than `before`. One that could not be asked for tells nothing.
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
    /// A call the app was still at work on when its client got the reply: that client, and the
    /// design before the call. Whether it changed the design shows once the app answers again.
    unsettled: Option<(String, Mark)>,
}

impl SharedDesign {
    /// The next call comes from `client`. One new here knows nothing of the design that could be
    /// out of date.
    pub(crate) fn set_client(&mut self, client: &str) {
        self.client = Some(client.to_owned());
        self.seen.entry(client.to_owned()).or_insert(self.changes);
    }

    /// Forget the clients that are not `open` any more.
    pub(crate) fn keep_clients(&mut self, open: &dyn Fn(&str) -> bool) {
        self.seen.retain(|client, _| open(client));
    }

    /// The design before a call that may change it, when there is another client to tell of it.
    pub(crate) fn before(&mut self, b: &mut dyn Backend) -> Option<Mark> {
        if self.client.is_none() || self.seen.len() < 2 {
            return None;
        }
        let now = Mark::take(b);
        self.settle(&now);
        Some(now)
    }

    /// After such a call: whether another client had changed the design since this one last saw
    /// it. From here on this client has seen it. `running`: the app is still at work on the call.
    /// `saved`: the call saved the design to a file it named, where `Mark` can't tell.
    pub(crate) fn after(&mut self, b: &mut dyn Backend, before: Option<Mark>, running: bool, saved: bool) -> bool {
        let Some(client) = self.client.clone() else { return false };
        let now = before.is_some().then(|| Mark::take(b));
        if let Some(now) = &now {
            self.settle(now);
        }
        let behind = self.seen.get(&client).is_some_and(|seen| *seen < self.changes);
        if let (Some(before), Some(now)) = (before, now) {
            if saved || now.differs(&before) {
                self.changes += 1;
            } else if running && now.design.is_none() && before.design.is_some() {
                self.unsettled = Some((client.clone(), before));
            }
        }
        self.seen.insert(client, self.changes);
        behind
    }

    /// The client read the design itself.
    pub(crate) fn read(&mut self, b: &mut dyn Backend) {
        if self.unsettled.is_some() {
            let now = Mark::take(b);
            self.settle(&now);
        }
        if let Some(client) = &self.client {
            self.seen.insert(client.clone(), self.changes);
        }
    }

    /// Count the change of the call left at work, once the design can be asked for again. It is no
    /// news to the client that made it.
    fn settle(&mut self, now: &Mark) {
        if now.design.is_none() {
            return;
        }
        if let Some((client, before)) = self.unsettled.take()
            && now.differs(&before)
        {
            let changes = self.changes;
            self.changes += 1;
            if let Some(seen) = self.seen.get_mut(&client).filter(|seen| **seen == changes) {
                *seen = self.changes;
            }
        }
    }
}

/// Whether tool `name` with `args` shows the design as it stands, so that its client knows it again.
pub(crate) fn reads_design(name: &str, args: &Value) -> bool {
    let command = match name {
        "inspect_design" => return true,
        "execute" => args.get("command"),
        "call_command" => args.get("id"),
        _ => None,
    };
    command
        .and_then(Value::as_str)
        .and_then(solidcraft_engine::find_command)
        .is_some_and(|spec| matches!(spec.id, "document.inspect" | "document.revision"))
}
