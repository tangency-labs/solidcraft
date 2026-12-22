//! SMLib's sheet operations: sewing a body's faces along the edges that coincide, and a sheet's
//! offset along its faces' normals. Each returns a new body and leaves its input unchanged;
//! tagged inputs ([`Brep::tagged`]) give results whose [`Brep::history`] says where each face and
//! edge came from.

use serde_json::json;

use crate::trace;
use crate::{Brep, Result, core};

impl Brep {
    /// The faces sewn along the vertices and edges that coincide within `tolerance` mm, oriented
    /// outward where they close into a solid, else only made to agree across their shared edges;
    /// with whether the result is a closed solid.
    pub fn stitch(&self, tolerance: f64) -> Result<(Brep, bool)> {
        let r = core::merge::stitch(self.core(), tolerance).map(|(b, closed)| (Brep::made_core(b), closed));
        trace::call("stitch", &[self], &r, |(b, _)| vec![b.id], || json!({"tolerance": tolerance}));
        r
    }

    /// Sew with `tolerance` as the pairing distance, without widening it by entity uncertainty.
    pub fn stitch_at_requested_tolerance(&self, tolerance: f64) -> Result<(Brep, bool)> {
        let r = core::merge::stitch_at_requested_tolerance(self.core(), tolerance).map(|(b, closed)| (Brep::made_core(b), closed));
        trace::call("stitch_at_requested_tolerance", &[self], &r, |(b, _)| vec![b.id], || json!({"tolerance": tolerance}));
        r
    }

    /// [`Brep::stitch`] without raising the body's tolerance to cover the widest sewn item: the
    /// result keeps the tolerances SMLib's own stitch gives it.
    pub fn stitch_uncovered(&self, tolerance: f64) -> Result<(Brep, bool)> {
        let r = core::merge::stitch_uncovered(self.core(), tolerance).map(|(b, closed)| (Brep::made_core(b), closed));
        trace::call("stitch_uncovered", &[self], &r, |(b, _)| vec![b.id], || json!({"tolerance": tolerance}));
        r
    }

    /// This sheet with every face moved onto its surface's offset by `distance` along its normal
    /// (negative: against it). A closed solid is [`crate::Error::Argument`].
    pub fn offset_sheet(&self, distance: f64) -> Result<Brep> {
        let r = core::offset::offset_sheet(self.core(), distance).map(Brep::made_core);
        trace::made("offset_sheet", &[self], &r, || json!({"distance": distance}));
        r
    }

    /// [`Brep::offset_sheet`], each spline face's offset kept as its definition (its base, the
    /// distance and its net's bound) where it has a certified net it can keep
    /// (tangency-labs/solidcraft#32919).
    pub fn offset_sheet_defined(&self, distance: f64) -> Result<Brep> {
        let r = core::offset::offset_sheet_defined(self.core(), distance).map(Brep::made_core);
        trace::made("offset_sheet_defined", &[self], &r, || json!({"distance": distance}));
        r
    }

    /// This sheet's faces moved by `distance` along their normals as one sheet
    /// (tangency-labs/solidcraft#32027): across a sharp edge the faces are extended until their
    /// offsets meet, or trimmed where they cross; faces that close give the offset solid. A tagged
    /// input's [`Brep::history`] names each face's source. Faces that do not face one way across
    /// their shared edges are the caller's to turn first.
    pub fn offset_sheet_joined(&self, distance: f64) -> Result<Brep> {
        let r = core::offset::offset_sheet_joined(self.core(), distance).map(Brep::made_core);
        trace::made("offset_sheet_joined", &[self], &r, || json!({"distance": distance}));
        r
    }

    /// Whether two faces of this sheet turn sharply across an edge they share, for an offset by
    /// `distance` (as the joined offset's construction classifies the edge): a sheet
    /// [`Brep::offset_sheet_joined`] joins (one without is single or smooth faces).
    pub fn turns_sharply(&self, distance: f64) -> Result<bool> {
        core::offset::sheet_turns_sharply(self.core(), distance)
    }
}
