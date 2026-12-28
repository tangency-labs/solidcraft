//! Surface placement recipe shared by spatial input and exact entry.

use crate::{InstanceEpoch, NodeId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

pub const VERSION: u16 = 1;
const MAX_INDEXED_TURNS: usize = 256;

/// Owner-resolved occurrence and named face. A transient face index is never sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Support {
    pub occurrence: NodeId,
    pub face: NodeId,
}

/// Both the draft and the evaluated model must still match the description.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    pub instance: InstanceEpoch,
    pub draft: u64,
    pub model: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Turn {
    Orientation,
    /// Strictly increasing canonical radians, starting from the tool's datum.
    Indexed {
        #[schemars(length(min = 1, max = 256))]
        radians: Vec<f64>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Heading {
    Radians(f64),
    Index(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Span {
    pub min_mm: f64,
    pub max_mm: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    #[schemars(range(min = 1, max = 1))]
    pub version: u16,
    pub revision: Revision,
    pub support: Support,
    /// A named attachment already selected by the owner (for example a sketch point).
    pub attachment: Option<NodeId>,
    pub turn: Option<Turn>,
    /// Absent when the mode has no editable extent, including Through All.
    pub span: Option<Span>,
}

fn orientation(angle: f64) -> bool {
    (0.0..TAU).contains(&angle)
}

impl Recipe {
    /// Issue a new description for an explicit support pick. Keep its attachment
    /// and modes until the owner explicitly edits them. The resolver still has
    /// to check that the attachment lies on the newly selected face.
    pub fn reselect(&self, revision: Revision, support: Support) -> Option<Self> {
        (self.is_valid()
            && revision.instance == self.revision.instance
            && revision.draft > self.revision.draft
            && revision.model >= self.revision.model)
            .then(|| Self { revision, support, ..self.clone() })
    }

    pub fn is_valid(&self) -> bool {
        self.version == VERSION
            && self.turn.as_ref().is_none_or(|turn| match turn {
                Turn::Orientation => true,
                Turn::Indexed { radians } => {
                    (1..=MAX_INDEXED_TURNS).contains(&radians.len())
                        && radians.iter().copied().all(orientation)
                        && radians.windows(2).all(|pair| pair[0] < pair[1])
                }
            })
            && self.span.is_none_or(|span| span.min_mm.is_finite() && span.max_mm.is_finite() && span.min_mm <= span.max_mm)
    }

    pub fn accepts(&self, heading: Option<Heading>, span_mm: Option<f64>) -> bool {
        if !self.is_valid() {
            return false;
        }
        let heading_valid = match (&self.turn, heading) {
            (None, None) => true,
            (Some(Turn::Orientation), Some(Heading::Radians(angle))) => orientation(angle),
            (Some(Turn::Indexed { radians }), Some(Heading::Index(index))) => usize::from(index) < radians.len(),
            _ => false,
        };
        heading_valid
            && match (self.span, span_mm) {
                (None, None) => true,
                (Some(span), Some(value)) => (span.min_mm..=span.max_mm).contains(&value),
                _ => false,
            }
    }
}

/// Absolute placement evaluated in the occurrence's coordinate system at this revision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub revision: Revision,
    pub support: Support,
    pub attachment: Option<NodeId>,
    pub point_mm: [f64; 3],
    pub uv: [f64; 2],
    pub normal: [f64; 3],
    pub heading: Option<Heading>,
    pub span_mm: Option<f64>,
}

/// The support picker and coordinates that remain available in exact-only hosts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub support: NodeId,
    pub coordinates: [NodeId; 3],
    pub accept: NodeId,
    pub cancel: NodeId,
}

impl Binding {
    pub fn actions(&self, revision: u64) -> Result<[NodeId; 2], crate::IdError> {
        let revision = revision.to_string();
        Ok([self.accept.child(&revision)?, self.cancel.child(&revision)?])
    }
}

/// One absolute location. The selector indexes the captured support list:
/// zero is the recipe's support, followed by its declared transitions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Location {
    pub support: u16,
    pub point_mm: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<NodeId>,
}

/// Identity shared by the picker and a consumer's exact sketch-point resolver.
pub fn sketch_point_attachment(sketch: u64, point: &str) -> Result<NodeId, crate::IdError> {
    NodeId::new(format!("sketch-point/{sketch}"))?.child(point)
}

pub fn sketch_point_reference(attachment: &NodeId) -> Option<(u64, &str)> {
    let (sketch, point) = attachment.as_str().strip_prefix("sketch-point/")?.split_once('/')?;
    let id: u64 = sketch.parse().ok()?;
    (id.to_string() == sketch && !point.contains('/')).then_some((id, point))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub binding: Binding,
    pub recipe: Recipe,
    #[schemars(length(max = 255))]
    pub transitions: Vec<Support>,
}

impl Motion {
    pub fn support(&self, index: u16) -> Option<&Support> {
        match index {
            0 => Some(&self.recipe.support),
            index => self.transitions.get(usize::from(index) - 1),
        }
    }

    pub fn accepts(&self, location: &Location) -> bool {
        self.support(location.support).is_some() && location.point_mm.iter().all(|n| n.is_finite())
    }

    pub fn is_valid(&self) -> bool {
        let mut supports = std::collections::BTreeSet::new();
        self.recipe.is_valid()
            && self.transitions.len() <= 255
            && std::iter::once(&self.recipe.support).chain(&self.transitions).all(|support| supports.insert((&support.occurrence, &support.face)))
    }
}
