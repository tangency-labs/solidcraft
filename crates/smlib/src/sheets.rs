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

    /// [`Brep::stitch`] without raising the body's tolerance to cover the widest sewn item: the
    /// result keeps the tolerances SMLib's own stitch gives it.
    pub fn stitch_uncovered(&self, tolerance: f64) -> Result<(Brep, bool)> {
        let r = core::merge::stitch_uncovered(self.core(), tolerance).map(|(b, closed)| (Brep::made_core(b), closed));
        trace::call("stitch_uncovered", &[self], &r, |(b, _)| vec![b.id], || json!({"tolerance": tolerance}));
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
}
