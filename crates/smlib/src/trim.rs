//! Untrim and extend of a sheet's faces, and a body trimmed along curves dropped square onto its
//! faces. Each returns a new body and leaves its input unchanged; faces, holes and regions are
//! chosen by points, as [`crate::ops`] chooses them.

use serde_json::json;
pub use solidcore_ops::extend::{ExtendNote, Measure, TurnRoom};
/// What [`Brep::untrim_face`] does with the face's outer boundary (`true` and `false` convert:
/// back on the surface's box, kept).
pub use solidcore_ops::untrim::Outer;

use crate::sweeps::Curve;
use crate::trace;
use crate::{Brep, Result, core};

/// How [`Brep::extend_sheet`] continues a surface past its side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Continuation {
    /// The surface's own geometry (a B-spline's end spans continued).
    Natural,
    /// A run-off tangent to the surface across the side (G1).
    Tangent,
    /// A run-off that also keeps the surface's curvature across the side (G2).
    Curvature,
    /// A flat run-off tangent to the surface across the side (G1): straight along the surface's
    /// tangent there, not bending.
    Ruled,
}

/// The inner loops [`Brep::untrim_face`] takes away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Holes<'a> {
    All,
    /// The inner loop nearest each point (within the tolerance, else [`crate::Error::NoMatch`]).
    At(&'a [[f64; 3]]),
}

/// `outer` as a trace records it: `true` or `false` as before [`Outer::Full`], which is `"full"`.
fn trace_outer(outer: Outer) -> serde_json::Value {
    match outer {
        Outer::Kept => json!(false),
        Outer::Span => json!(true),
        Outer::Full => json!("full"),
    }
}

/// What an extension of one face keeps for the faces it is to be sewn to again
/// ([`Brep::extend_sheet_keeping`]). Nothing by default: a sheet by itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct Keeping<'a> {
    /// The sides beside the picked edge that keep their corners there, each by a point on it: those
    /// whose corner another face of the sheet has too. A face that grows its surface past a side of
    /// its box, not its trim, lengthens its sides whole and reads none of them.
    pub corners: &'a [[f64; 3]],
    /// Whether interior split vertices along the ungrown sides of a whole-box face stay, for a sheet
    /// whose edge count or neighbour sewing relies on them.
    pub side_splits: bool,
    /// Whether a curved face's trim grows only as releases to 0.75.0 grew it, for a design made
    /// with one ([`solidcore_ops::extend::Keeping::geodesics_only`]).
    pub geodesics_only: bool,
}

impl Brep {
    /// A copy trimmed by the complete bounded cutting sheet, retaining the connected regions
    /// nearest `points`. The kernel's intersection edges separate regions; picks use exact
    /// trimmed faces. The operands and their provenance are preserved. A cutter that separates no
    /// region, and a pick on the cut, are [`crate::Error::Refused`] (`CurveDoesNotCut`,
    /// `Unsupported`).
    pub fn trim_sheet(&self, sheet: &Brep, points: &[[f64; 3]]) -> Result<Brep> {
        let r = core::call::ops_as("trim_sheet", &[("brep", self.core()), ("sheet", sheet.core())], trim_refusal, || {
            solidcore_ops::trim::trim_sheet(self.core(), sheet.core(), points)
        })
        .map(Brep::made_core);
        trace::made("trim_sheet", &[self, sheet], &r, || json!({"points": points}));
        r
    }

    /// A copy trimmed where the boundary of the closed solid `solid` meets it (its faces as they
    /// are), keeping every region on the side of the solid `side` is on (inside its material, or
    /// outside), or with `side` `None` the regions nearest `points`, as [`Brep::trim_sheet`]
    /// picks them ([`solidcore_ops::trim::trim_sheet_by_solid`]). The operands and their
    /// provenance are preserved. A solid that separates no region (or, keeping a side, leaves
    /// every region on it), and a pick on the boundary or the cut, are [`crate::Error::Refused`]
    /// (`CurveDoesNotCut`, `Unsupported`).
    pub fn trim_sheet_by_solid(&self, solid: &Brep, side: Option<[f64; 3]>, points: &[[f64; 3]]) -> Result<Brep> {
        use solidcore_ops::trim::SolidKeep;
        let keep = match side {
            Some(p) => SolidKeep::Side(p),
            None => SolidKeep::Regions(points),
        };
        let r = core::call::ops_as("trim_sheet_by_solid", &[("brep", self.core()), ("solid", solid.core())], trim_refusal, || {
            solidcore_ops::trim::trim_sheet_by_solid(self.core(), solid.core(), keep)
        })
        .map(Brep::made_core);
        trace::made("trim_sheet_by_solid", &[self, solid], &r, || json!({"side": side, "points": points}));
        r
    }

    /// Copies of `self`, one for each connected region the complete bounded cutting `sheet` cuts
    /// it into, as [`Brep::trim_sheet`] cuts it: the cutter's faces as they are, never extended.
    /// Each copy keeps one region and drops the others. Together they are the whole of `self`.
    /// The operands and their provenance are preserved. A cutter that separates no region is
    /// [`crate::Error::Refused`] with `CurveDoesNotCut`.
    pub fn split_sheet(&self, sheet: &Brep) -> Result<Vec<Brep>> {
        let r = core::call::ops_as("split_sheet", &[("brep", self.core()), ("sheet", sheet.core())], trim_refusal, || {
            solidcore_ops::trim::split_sheet(self.core(), sheet.core())
        })
        .map(|parts| parts.into_iter().map(Brep::made_core).collect::<Vec<_>>());
        trace::call("split_sheet", &[self, sheet], &r, |o| o.iter().map(|b| b.id).collect(), || json!({}));
        r
    }

    /// The face nearest `point` (within `tolerance`) restored towards its surface: the holes
    /// `holes` names taken away and its outer boundary as `outer` says ([`Outer`]): kept, or back
    /// on the surface's parameter box (a free-form surface's own, an analytic one's the box of the
    /// face's span; one all the way round closes on the surface's seam), or with
    /// [`Outer::Full`] a surface of revolution grown past the span to its full turn and its poles
    /// where it closes. The face alone, or
    /// with `in_place` the whole body with it replaced. Tags follow the face and its edges.
    pub fn untrim_face(&self, point: [f64; 3], tolerance: f64, holes: Holes, outer: impl Into<Outer>, in_place: bool) -> Result<Brep> {
        let outer = outer.into();
        let holes = match holes {
            Holes::All => None,
            Holes::At(at) => Some(at),
        };
        let r = core::trim::untrim_face(self.core(), point, tolerance, holes, outer, in_place).map(Brep::made_core);
        trace::made(
            "untrim_face",
            &[self],
            &r,
            || json!({"face": trace::picks(self, trace::PickKind::NearestFace, &[point], tolerance), "holes": holes, "outer": trace_outer(outer), "in_place": in_place}),
        );
        r
    }

    /// The one-face sheet `self`, whose face is its surface's whole parameter box, continued
    /// `distance` past the side its edge nearest `point` (within `tolerance`) runs along, as
    /// `how` says: SMLib's extended surface over the grown box, the face and its sides carrying
    /// the tags of those they continue. A sheet of another shape is [`crate::Error::Unsupported`].
    /// A distance too far for the surface (a pole, an apex or a full turn reached; a trimmed
    /// face's offset folding or leaving its surface) is [`crate::Error::ExtendTooFar`], with the
    /// kernel's reason and the longest distance that works when it names one.
    pub fn extend_sheet(&self, point: [f64; 3], tolerance: f64, distance: f64, how: Continuation) -> Result<Brep> {
        self.extend_sheet_measured(point, tolerance, distance, how, Measure::AllAlong).map(|(b, _)| b)
    }

    /// [`Brep::extend_sheet`] with the distance met where `measure` says: all along the edge
    /// (what [`Brep::extend_sheet`] asks), or at the middle of the side it runs along, for a
    /// caller that grows a sheet's faces one by one and sews them. With solidcore-ops' note on
    /// the extension, where it has one ([`ExtendNote::MiddleOnly`]: asked all along, the
    /// distance is met at the side's middle only).
    pub fn extend_sheet_measured(
        &self,
        point: [f64; 3],
        tolerance: f64,
        distance: f64,
        how: Continuation,
        measure: Measure,
    ) -> Result<(Brep, Option<ExtendNote>)> {
        self.extend_sheet_keeping(point, Keeping::default(), tolerance, distance, how, measure)
    }

    /// [`Brep::extend_sheet_measured`] for a face taken from a sheet of several, to be sewn to the
    /// others again, with what they need of it kept ([`Keeping`]).
    pub fn extend_sheet_keeping(
        &self,
        point: [f64; 3],
        keep: Keeping<'_>,
        tolerance: f64,
        distance: f64,
        how: Continuation,
        measure: Measure,
    ) -> Result<(Brep, Option<ExtendNote>)> {
        let (r, note) = match core::trim::extend_sheet_keeping(self.core(), point, keep, tolerance, distance, how, measure) {
            Ok((b, note)) => (Ok(Brep::made_core(b)), note),
            Err(e) => (Err(e), None),
        };
        trace::made("extend_sheet", &[self], &r, || {
            let how = match how {
                Continuation::Natural => "natural",
                Continuation::Tangent => "tangent",
                Continuation::Curvature => "curvature",
                Continuation::Ruled => "ruled",
            };
            let edge = trace::picks(self, trace::PickKind::NearestEdge, &[point], tolerance);
            let mut params = match measure {
                Measure::AllAlong => json!({"edge": edge, "distance": distance, "how": how}),
                Measure::AllAlongItsSide => json!({"edge": edge, "distance": distance, "how": how, "measure": "side"}),
                Measure::AtMiddle => json!({"edge": edge, "distance": distance, "how": how, "measure": "middle"}),
                Measure::ToTarget => json!({"edge": edge, "distance": distance, "how": how, "measure": "target"}),
            };
            if let (false, Some(params)) = (keep.corners.is_empty(), params.as_object_mut()) {
                params.insert("kept".into(), trace::picks(self, trace::PickKind::NearestEdge, keep.corners, tolerance));
            }
            if let (true, Some(params)) = (keep.geodesics_only, params.as_object_mut()) {
                params.insert("geodesics_only".into(), json!(true));
            }
            params
        });
        r.map(|b| (b, note))
    }

    /// The edge, by its index in SMLib's order, that [`Brep::extend_sheet`] picks at `point`: the one
    /// nearest it within `tolerance`, on a sheet of one face the first of equal ones in the face's
    /// loop order. `None` where it is near none.
    pub fn extend_pick(&self, point: [f64; 3], tolerance: f64) -> Result<Option<usize>> {
        core::trim::extend_pick(self.core(), point, tolerance)
    }

    /// Whether the edge [`Brep::extend_pick`] picks at `point` (within `tolerance`), extended as
    /// `how` says, grows the surface of `self` by one distance all along it, leaving the face its
    /// surface's whole box: solidcore-ops' [`solidcore_ops::extend::side_is_uniform`]. `None` where
    /// the edge is not all of one side of the box of a curved one-face sheet. Nothing is built. For a
    /// caller that extends several sides and has to choose their order.
    pub fn side_is_uniform(&self, point: [f64; 3], tolerance: f64, how: Continuation) -> Result<Option<bool>> {
        core::trim::side_is_uniform(self.core(), point, tolerance, how)
    }

    /// How far each edge of `self` nearest one of `points` (within `tolerance`) moves across its
    /// face when they are extended `distance` together as `how` says, in the order of the points:
    /// the distance, or farther for a face whose trimmed edge moves on to meet its neighbour's at
    /// a side they share, so both end on one point of it (solidcore's `trim_extend::corner`).
    /// Each face is then extended alone by its distance ([`Brep::extend_sheet`]). A corner the
    /// solve does not take (unsupported geometry, faces that part) is [`crate::Error::Unported`]
    /// with the reason; one it takes but does not settle within the kernel's tolerance (the
    /// secant rule not converging, an offset not met to the kernel's stop) is
    /// [`crate::Error::NotExact`]; a distance too far for a face's surface is
    /// [`crate::Error::ExtendTooFar`]; bad picks are [`crate::Error::NoMatch`] or
    /// [`crate::Error::Argument`].
    /// With `geodesics_only` the faces grow as [`Keeping::geodesics_only`] says.
    pub fn extend_distances_at_corners(
        &self,
        points: &[[f64; 3]],
        tolerance: f64,
        distance: f64,
        how: Continuation,
        geodesics_only: bool,
    ) -> Result<Vec<f64>> {
        core::trim::extend_distances_at_corners(self.core(), points, tolerance, distance, how, geodesics_only)
    }

    /// How far the edges of `self` nearest `points` (within `tolerance`) may be extended together
    /// naturally before the sheet meets itself again round the cylinder their faces lie on, read
    /// off the sheet's own boundary (solidcore's `trim_extend::turn`): the point whose edge has
    /// the least room, the limit, and the distance to name as building where every edge builds at
    /// it. Each point picks the edge [`Brep::extend_sheet_measured`] extends there. `None`
    /// where no edge's room is certain. Bad picks are [`crate::Error::NoMatch`] or
    /// [`crate::Error::Argument`].
    pub fn extend_room_to_a_turn(&self, points: &[[f64; 3]], tolerance: f64) -> Result<Option<TurnRoom>> {
        core::trim::extend_room_to_a_turn(self.core(), points, tolerance)
    }

    /// A point inside each face, in SMLib's face order: on the face's surface, inside its trims
    /// (`SmFace::CalculateAnInternalPoint`).
    pub fn face_points(&self) -> Result<Vec<[f64; 3]>> {
        core::trim::face_points(self.core())
    }

    /// A point inside face `face` in SMLib's face order: the one [`Self::face_points`] gives it,
    /// with no other face looked at. `None` for a body with no such face.
    pub fn face_point(&self, face: usize) -> Result<Option<[f64; 3]>> {
        core::trim::face_point(self.core(), face)
    }

    /// A copy cut along `chains` (each a list of curves meeting end to end) dropped square onto its
    /// faces (each point of a curve to its foot on the face's surface, within `tolerance`), keeping
    /// the regions the faces nearest `points` lie in: solidcore's `trim::trim_by_dropped_curves`. A
    /// face a chain bounds nothing on stays whole. Tags follow each face to its pieces. A chain that
    /// divides no face, a curve that lands on no face and a point as near one region as another are
    /// [`crate::Error::Refused`] with solidcore-ops' own refusal (`CurveDoesNotCut`, `Unsupported`).
    pub fn trim_by_dropped_curves(&self, chains: &[Vec<Curve>], points: &[[f64; 3]], tolerance: f64) -> Result<Brep> {
        let dropped: Vec<Vec<solidcore_ops::sweep::Curve>> = chains.iter().map(|chain| chain.iter().map(ops_curve).collect()).collect();
        let r = core::call::ops_as("trim_by_dropped_curves", &[("brep", self.core())], trim_refusal, || {
            solidcore_ops::trim::trim_by_dropped_curves(self.core(), &dropped, points, tolerance)
        })
        .map(Brep::made_core);
        trace::made(
            "trim_by_dropped_curves",
            &[self],
            &r,
            || json!({"chains": chains.iter().map(|chain| trace::curves(chain)).collect::<Vec<_>>(), "points": points, "tolerance": tolerance}),
        );
        r
    }
}

impl Brep {
    /// A copy with each face cut along its own `chains` (the face, in SMLib's face order, and
    /// curves on it meeting end to end), keeping the regions the faces nearest `points` lie in:
    /// solidcore's `trim::trim_faces_by_curves`. A chain that bounds nothing is left out; the
    /// refusals are [`Brep::trim_by_dropped_curves`]'s.
    pub fn trim_faces_by_curves(&self, chains: &[(usize, Vec<Curve>)], points: &[[f64; 3]], tolerance: f64) -> Result<Brep> {
        let given: Vec<(usize, Vec<solidcore_ops::sweep::Curve>)> =
            chains.iter().map(|(face, chain)| (*face, chain.iter().map(ops_curve).collect())).collect();
        let r = core::call::ops_as("trim_faces_by_curves", &[("brep", self.core())], trim_refusal, || {
            solidcore_ops::trim::trim_faces_by_curves(self.core(), &given, points, tolerance)
        })
        .map(Brep::made_core);
        trace::made(
            "trim_faces_by_curves",
            &[self],
            &r,
            || json!({"chains": chains.iter().map(|(face, chain)| json!({"face": face, "curves": trace::curves(chain)})).collect::<Vec<_>>(), "points": points, "tolerance": tolerance}),
        );
        r
    }
}

/// A trim's refusals an application words itself (a dropped-curve or a whole-sheet trim's),
/// carried as solidcore-ops types them; any other error as every call's ([`core::call::error`]).
fn trim_refusal(call: &'static str, e: solidcore_ops::Error, detail: Option<String>) -> crate::Error {
    match e {
        e @ (solidcore_ops::Error::CurveDoesNotCut | solidcore_ops::Error::Unsupported(_)) => crate::Error::Refused(e),
        e => core::call::error(call, e, detail),
    }
}

/// This crate's curve as solidcore-ops' (the same lines, arcs and NURBS, field for field).
fn ops_curve(c: &Curve) -> solidcore_ops::sweep::Curve {
    use solidcore_ops::sweep::Curve as Ops;
    match c {
        Curve::Line { start, end } => Ops::Line { start: *start, end: *end },
        Curve::Arc { center, axis, reference, radius, start, end } => {
            Ops::Arc { center: *center, axis: *axis, reference: *reference, radius: *radius, start: *start, end: *end }
        }
        Curve::Nurbs { degree, points, knots } => Ops::Nurbs { degree: *degree, points: points.clone(), knots: knots.clone() },
    }
}
