//! A drawing's edge indications (#37705): how far an edge of undefined shape may be from sharp
//! ([`Indication`], ISO 13715), placed on a view and pointing at one of its edges.
//!
//! - **What it points at** is an edge by name, as a dimension's is; its leader ends `along` it, or
//!   in its middle. A lost edge loses only the leader ([`Document::resolve_edge_indication`]): the
//!   symbol stays where it is until it is removed.
//! - **The place** is the corner of the symbol's two legs, in millimetres of paper from its view's
//!   centre: it moves with the view, not with the model.
//! - It says what is asked of the edge and never changes the model.
//!
//! At most [`MAX_EDGE_INDICATIONS`], listed by id. The view is one of the drawing's, its edge keeps
//! a dimension's reference rules, its place is on paper and its [`Indication`] validates.

use serde::{Deserialize, Serialize};
use solidcraft_geom::edge_indication::Indication;

use cad_values::Vec3;

use super::Drawing;
use super::by_id::Record;
use super::dimension::{ModelEdge, Status};
use super::gdt::{Controls, check_at};
use crate::{DocError, Document, Model, Result};

/// The most edge indications a drawing may have.
pub const MAX_EDGE_INDICATIONS: usize = 10_000;

/// One edge indication on a view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeIndication {
    #[serde(with = "crate::ids")]
    pub id: u64,
    /// The view it sits in and moves with.
    #[serde(with = "crate::ids")]
    pub view: u64,
    pub edge: ModelEdge,
    /// Where on the edge its leader ends, as a part of its length from its start; none leaves the
    /// sheet to choose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub along: Option<f64>,
    /// The corner of its symbol's legs, in millimetres of paper from its view's centre.
    pub at: [f64; 2],
    pub indication: Indication,
}

impl Record for EdgeIndication {
    fn id(&self) -> u64 {
        self.id
    }
}

impl EdgeIndication {
    /// Its edge as the other annotations name what they point at: one set of rules checks,
    /// resolves and draws the leader of them all.
    pub fn controls(&self) -> Controls {
        Controls::Edge { edge: self.edge.clone(), along: self.along }
    }
}

impl Drawing {
    /// Edge indication `id`.
    pub fn edge_indication(&self, id: u64) -> Option<&EdgeIndication> {
        self.edge_indications.by_id(id)
    }

    pub(super) fn check_edge_indications(&self) -> Result<()> {
        self.edge_indications.check(MAX_EDGE_INDICATIONS, "edge indication", |e| {
            self.check_controls(e.view, &e.controls())?;
            check_at(e.at)?;
            e.indication.validate().map_err(|e| DocError::Invalid(e.0.into()))
        })
    }
}

impl Document {
    /// Where the edge `indication` points at stands with the model now, and the model point its
    /// leader ends on.
    pub fn resolve_edge_indication(&self, model: &Model, indication: &EdgeIndication) -> (Status, Option<Vec3>) {
        self.edge_along(model, &indication.edge, indication.along)
    }
}

#[cfg(test)]
#[path = "edge_indication_tests.rs"]
mod tests;
