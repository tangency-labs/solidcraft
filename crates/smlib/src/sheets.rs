//! SMLib's sheet operations: sewing a body's faces along the edges that coincide, and a sheet's
//! offset along its faces' normals. Each returns a new body and leaves its input unchanged;
//! tagged inputs ([`Brep::tagged`]) give results whose [`Brep::history`] says where each face and
//! edge came from.

use serde_json::json;
use solidcore_ops::net_sheet::{NetSheet, NetSheetRefusal};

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

    /// [`Brep::stitch`] for sheets a user sees each side of: where more than two end on one seam,
    /// two that run on into each other across it are joined there if the stored order left them
    /// facing opposite ways.
    pub fn stitch_sheets(&self, tolerance: f64) -> Result<(Brep, bool)> {
        let r = core::merge::stitch_sheets(self.core(), tolerance).map(|(b, closed)| (Brep::made_core(b), closed));
        trace::call("stitch_sheets", &[self], &r, |(b, _)| vec![b.id], || json!({"tolerance": tolerance}));
        r
    }

    /// Sew with `tolerance` as the pairing distance, without widening it by entity uncertainty.
    pub fn stitch_at_requested_tolerance(&self, tolerance: f64) -> Result<(Brep, bool)> {
        let r = core::merge::stitch_at_requested_tolerance(self.core(), tolerance).map(|(b, closed)| (Brep::made_core(b), closed));
        trace::call("stitch_at_requested_tolerance", &[self], &r, |(b, _)| vec![b.id], || json!({"tolerance": tolerance}));
        r
    }

    /// [`Brep::stitch`] for a copy of what [`Brep::stitch_at_requested_tolerance`] sewed: solids
    /// whose faces lie on each other are each sewn alone, as they were there. With `sheets`, those
    /// at a seam are joined as [`Brep::stitch_sheets`] does.
    pub fn stitch_copy(&self, tolerance: f64, sheets: bool) -> Result<(Brep, bool)> {
        let r = core::merge::stitch_copy(self.core(), tolerance, sheets).map(|(b, closed)| (Brep::made_core(b), closed));
        trace::call("stitch_copy", &[self], &r, |(b, _)| vec![b.id], || json!({"tolerance": tolerance, "sheets": sheets}));
        r
    }

    /// [`Brep::stitch_at_requested_tolerance`] (without `requested`, [`Brep::stitch_copy`]) for a
    /// result kept a surface: it holds no material, so solids in it may overlap. With `sheets`,
    /// those at a seam are joined as [`Brep::stitch_sheets`] does.
    pub fn stitch_as_surface(&self, tolerance: f64, requested: bool, sheets: bool) -> Result<(Brep, bool)> {
        let r = core::merge::stitch_as_surface(self.core(), tolerance, requested, sheets).map(|(b, closed)| (Brep::made_core(b), closed));
        let args = || json!({"tolerance": tolerance, "requested": requested, "sheets": sheets});
        trace::call("stitch_as_surface", &[self], &r, |(b, _)| vec![b.id], args);
        r
    }

    /// This body sewn as a whole, as [`Brep::stitch_at_requested_tolerance`] (without `requested`,
    /// [`Brep::stitch_copy`]) would without telling solids apart whose faces lie on each other, for
    /// the order it gives their faces, with whether that call tells any apart. None where it doesn't,
    /// and where the whole is refused.
    pub fn stitch_whole(&self, tolerance: f64, requested: bool, sheets: bool) -> Result<(bool, Option<Brep>)> {
        let r = core::merge::stitch_whole(self.core(), tolerance, requested, sheets).map(|(apart, b)| (apart, b.map(Brep::made_core)));
        let args = || json!({"tolerance": tolerance, "requested": requested, "sheets": sheets});
        trace::call("stitch_whole", &[self], &r, |(_, b)| b.iter().map(|b| b.id).collect(), args);
        r
    }

    /// Where a solid of this sewn body cuts into another
    /// ([`solidcore_ops::stitch::solids_that_cross`]).
    pub fn solids_that_cross(&self) -> Result<Option<[f64; 3]>> {
        core::merge::solids_that_cross(self.core())
    }

    /// [`Brep::stitch_at_requested_tolerance`], joining sheets at a seam as [`Brep::stitch_sheets`]
    /// does.
    pub fn stitch_sheets_at_requested_tolerance(&self, tolerance: f64) -> Result<(Brep, bool)> {
        let r = core::merge::stitch_sheets_at_requested_tolerance(self.core(), tolerance).map(|(b, closed)| (Brep::made_core(b), closed));
        trace::call("stitch_sheets_at_requested_tolerance", &[self], &r, |(b, _)| vec![b.id], || json!({"tolerance": tolerance}));
        r
    }

    /// [`Brep::stitch`] without raising the body's tolerance to cover the widest sewn item: the
    /// result keeps the tolerances SMLib's own stitch gives it.
    pub fn stitch_uncovered(&self, tolerance: f64) -> Result<(Brep, bool)> {
        let r = core::merge::stitch_uncovered(self.core(), tolerance).map(|(b, closed)| (Brep::made_core(b), closed));
        trace::call("stitch_uncovered", &[self], &r, |(b, _)| vec![b.id], || json!({"tolerance": tolerance}));
        r
    }

    /// [`Brep::stitch`] of the faces a file's import read: in a part with very long edges, the long
    /// ones are sewn by the sampled distance of their trims, every other as [`Brep::stitch`] sews it.
    pub fn stitch_imported(&self, tolerance: f64) -> Result<(Brep, bool)> {
        let r = core::merge::stitch_imported(self.core(), tolerance).map(|(b, closed)| (Brep::made_core(b), closed));
        // (`imported`, so that a replay sews it the same way)
        trace::call("stitch", &[self], &r, |(b, _)| vec![b.id], || json!({"tolerance": tolerance, "imported": true}));
        r
    }

    /// A sheet of one face on the B-spline surface a control net gives, over its whole natural
    /// box (`solidcore_ops::net_sheet::sheet_from_net`: `points[i][j]` the point of u index `i`
    /// and v index `j`, `degree` `[u, v]`, full knot vectors or none for clamped uniform, weights
    /// laid out as the points for a rational surface), with what the sheet is. Traced as
    /// `sheet_from_net` with the net as its parameters, so the kernel rig replays it. The outer
    /// error is the call's; the inner one the net's typed refusal.
    #[allow(clippy::type_complexity)]
    pub fn sheet_from_net(
        degree: [usize; 2],
        knots: Option<[Vec<f64>; 2]>,
        points: &[Vec<[f64; 3]>],
        weights: Option<&[Vec<f64>]>,
    ) -> Result<std::result::Result<(Brep, NetSheet), NetSheetRefusal>> {
        let r = core::sheet_from_net(degree, knots.clone(), points, weights).map(|made| made.map(|(b, sheet)| (Brep::made_core(b), sheet)));
        let traced: Result<&Brep> = match &r {
            Ok(Ok((b, _))) => Ok(b),
            Ok(Err(why)) => Err(crate::Error::Solidcore(why.to_string())),
            Err(e) => Err(e.clone()),
        };
        trace::call(
            "sheet_from_net",
            &[],
            &traced,
            |b| vec![b.id],
            || json!({"degree": degree, "knots": knots, "points": points, "weights": weights}),
        );
        r
    }

    /// This sheet with every face moved onto its surface's offset by `distance` along its normal
    /// (negative: against it). A closed solid is [`crate::Error::Argument`].
    pub fn offset_sheet(&self, distance: f64) -> Result<Brep> {
        let r = core::offset::offset_sheet(self.core(), distance).map(Brep::made_core);
        trace::made("offset_sheet", &[self], &r, || json!({"distance": distance}));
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
