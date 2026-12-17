use std::borrow::Borrow;
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{HostInstance, IdError, InstanceEpoch, Intent, Node, NodeId, Outcome, Role, RowWindow};

/// A module can discover stale state or reject the payload after routing.
#[derive(Debug, PartialEq)]
pub enum Rejection {
    Stale(Box<Intent>),
    /// Reject the input without changing the set of fetched targets.
    Invalid,
    /// Reject the input and revoke previously fetched fill or row IDs that
    /// disappeared from this module. List every removed target, including descendants.
    Invalidated(Vec<NodeId>),
}

/// The single path segment shared by the module root and all of its descendants.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "String")]
#[schemars(!try_from)]
pub struct ModuleId(#[schemars(with = "String", length(min = 1, max = 256), regex(pattern = r"^[a-z0-9_.:-]+$"))] NodeId);

impl ModuleId {
    pub fn new(segment: impl Into<String>) -> Result<Self, IdError> {
        Self::try_from(segment.into())
    }

    pub fn as_node_id(&self) -> &NodeId {
        &self.0
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl TryFrom<String> for ModuleId {
    type Error = IdError;

    fn try_from(segment: String) -> Result<Self, IdError> {
        let id = NodeId::new(segment)?;
        if id.as_str().contains('/') {
            return Err(IdError::InvalidSegment);
        }
        Ok(Self(id))
    }
}

impl Borrow<str> for ModuleId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for ModuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

pub trait Module<Cx> {
    /// Stable throughout registration. The description's root must have this exact id.
    fn id(&self) -> &ModuleId;
    fn role(&self) -> Role;
    /// Changes when the module's subject is replaced.
    fn instance(&self) -> InstanceEpoch;
    fn describe(&self, cx: &Cx) -> Node;
    /// Content for a separately placed surface. A module may retain this snapshot
    /// or limit it to the active page. Discovery always uses the full description.
    fn placement(&self, cx: &Cx) -> std::sync::Arc<crate::Described> {
        std::sync::Arc::new(crate::Described { module: self.id().clone(), role: self.role(), instance: self.instance(), root: self.describe(cx) })
    }
    fn handle(&mut self, cx: &mut Cx, intent: Intent) -> Outcome;

    /// The queue stamps the source. Never infer ownership from a wire payload.
    fn handle_from(&mut self, cx: &mut Cx, _host: HostInstance, intent: Intent) -> Result<Outcome, Rejection> {
        Ok(self.handle(cx, intent))
    }

    fn fill(&self, _cx: &Cx, _key: &str) -> Option<Node> {
        None
    }

    fn rows(&self, _cx: &Cx, _collection: &NodeId, _start: u32, _len: u32) -> Option<RowWindow> {
        None
    }
}
