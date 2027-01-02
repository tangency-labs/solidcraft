//! Extrusions, revolutions, sweeps, lofts and screw sweeps through SMLib: the profile's
//! segments go to SMLib as 3D curves (lines, circular arcs, Béziers and conics as NURBS), SMLib
//! sweeps them, and the result comes back through its schema 4 record as a kernel body. A result
//! SMLib's own check refuses is an error, never a body. An option SMLib has no sweep for is "not
//! supported yet".
//!
//! A sweep that twists, scales, keeps an orientation direction or follows guide rails, and a
//! loft that follows guide rails, place the profile at stations by the laws the kernel's own
//! sweeps and lofts define ([`crate::sweep_path`], [`crate::loft_rails`]); each section is the
//! profile's exact image, and SMLib skins the walls through them.
//!
//! History is in the builders' vocabulary ([`FaceOrigin::Profile`], [`FaceOrigin::Cap`]), found
//! from the result's geometry ([`crate::provenance`] does the same for operations without exact
//! history): a wall comes from the profile segments whose curves its edge at the start runs
//! along (a wall SMLib makes over several tangent segments comes from all of them), and from
//! those whose middles it holds half-way along the sweep where that is known (extrusions,
//! revolutions); the face in the start plane is the start cap, the one in the end plane (or,
//! where the sweep has no end plane, the planar face left over) the end cap.

use solidcore_record::{Plane, Region2, Seg2, Vec3};
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::numbered::{NumberedLoop, NumberedRegion};
use crate::{KernelError, Result};

/// A profile segment as SMLib gets it, with the profile segments it stands for.
#[derive(Clone)]
pub(crate) struct Piece {
    pub seg: Seg2,
    pub numbers: Vec<usize>,
    /// The segment as drawn that names it: itself, or for collinear lines joined into one, the
    /// first of them.
    pub drawn: Seg2,
    /// It carries on the piece before it as one curve (pieces of one ellipse or spline): SMLib
    /// gets the run as one B-spline and sweeps one wall over it.
    pub joins_previous: bool,
}

/// The segments of `loops` as pieces, loop after loop.
pub(crate) fn pieces<'a>(loops: impl IntoIterator<Item = &'a NumberedLoop>) -> Vec<Piece> {
    loops
        .into_iter()
        .flat_map(|l| l.lp.segs.iter().enumerate().map(|(i, s)| Piece { seg: *s, numbers: l.numbers(i).to_vec(), drawn: *s, joins_previous: false }))
        .collect()
}

/// The pieces of `joined` (`drawn` with its ends put together and collinear lines joined): outer
/// loop, then holes, each named by the segment as drawn that it stands for, a joined line by the
/// first line drawn under it.
pub(crate) fn region_pieces(joined: &NumberedRegion, drawn: &NumberedRegion) -> Vec<Piece> {
    pieces(joined.loops()).into_iter().zip(drawn.firsts(joined)).map(|(x, first)| Piece { drawn: first.unwrap_or(x.seg), ..x }).collect()
}

fn not_supported(what: &str) -> KernelError {
    KernelError::Failed(format!("not supported yet: {what}"))
}

/// How an extrusion's walls lean.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Draft {
    /// Radians; positive grows the profile (as [`crate::extrude_tapered`] takes it).
    pub taper: f64,
    /// A height (less than the distance) the walls first stand straight for, before they slope
    /// on to the same far end ([`crate::extrude_tapered_between`]'s foot).
    pub foot: f64,
    /// How the sharp corners close.
    pub corner: crate::DraftCorner,
}

pub(crate) use imp::first_sound;
pub(crate) use imp::{drop_path_onto_face, project_path_onto_face};

pub(crate) use imp::{
    body_from_record, curve, curve_tolerance, cylinder, edge_curve, extrude, extrude_drafted_with_holes, extrude_loops, extrusion_sources,
    face_section, loft, loft_centerline, loft_curves, loft_joined, loft_joined_end_frames, loft_many_rails, loft_sections_to_point,
    loft_sections_to_point_with_rails, loft_to_point, loft_to_point_tangent, loft_to_point_with_rails, nearest_on_chain, path_curve, path_runs,
    placed_at_path_start, project_onto_face, project_onto_face_with_turns, project_past_face, rail_curves, railed_skin, revolve, screw,
    screw_holds_axis, screw_radial, sheet_curves, skin_sections, sphere, sweep, sweep_controlled, torus,
};

pub(crate) use imp::extrude_box;

#[cfg(test)]
pub(crate) use imp::{at_path_start, loft_joined_turns_back, loft_piece_by_piece};
#[cfg(feature = "backend-occt")]
pub(crate) use imp::{
    cylinder_circle, extrusion_curves, loft_curves_of, name_extrusion, name_loft, name_loft_to_point, name_revolution, revolution_curves,
    section_curves,
};
pub(crate) use imp::{name_cylinder, name_revolved_primitive};

/// `parts` joined in order in a balanced tree: each part with its neighbour, then each pair with
/// the next pair, and so on, a part left over at the end of a level carried up as it is. Every
/// join is of two neighbouring stretches, the left one first, and every part takes part in about
/// log2(n) joins; joining each part onto all those before it instead hands the growing whole to
/// every join, n²/2 parts' worth of work in all. None for no parts.
fn union_tree<T>(parts: Vec<T>, mut join: impl FnMut(T, T) -> Result<T>) -> Result<Option<T>> {
    let mut level = parts;
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        let mut it = level.into_iter();
        while let Some(a) = it.next() {
            next.push(match it.next() {
                Some(b) => join(a, b)?,
                None => a,
            });
        }
        level = next;
    }
    Ok(level.pop())
}

#[cfg(test)]
thread_local! {
    /// The runs' pieces the unions joining a cornered sweep's runs have taken in on this thread,
    /// both operands counted: how the joining's work grows with the number of corners.
    pub(crate) static UNION_LOAD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Refuses what no SMLib sweep does, before any work.
pub(crate) fn refuse(what: &str) -> KernelError {
    not_supported(&format!("SMLib {what}"))
}

mod imp {
    use cad_geom::about_line::lean;
    use cad_geom::det::DetMath;
    use cad_geom::mitre_box::MitreBox;
    use cad_geom::path_corner::{CollapsedMitre, CornerSide, MitreAdjustment, MitreCut, PathCorner, SectionReach};
    use std::collections::BTreeSet;

    use solidcore_ops::sweep::Curve as SkinCurve;
    use solidcore_ops::sweep::LoftWalls;
    use solidcore_ops::sweep::railed::{RailFit as SkinFit, RailLoft, SpaceRailSection as SkinSection};
    use solidcraft_smlib::Brep;
    use solidcraft_smlib::sweeps::{Affine, Curve, DraftCorner, Ends, SweepFrame};

    use solidcore_record::{Loop2, Vec2};

    use super::*;
    use crate::history::FaceProv;
    use crate::record;

    fn failed(what: &str, e: impl crate::Cause) -> KernelError {
        crate::smlib_error(format!("SMLib {what}"), e)
    }

    /// A failed drafted extrusion that starts `from` along itself from its profile's plane, before
    /// any foot: where a wall closes is said from the profile, which a caller's distance runs from
    /// ([`solidcraft_smlib::sweeps::WallClosing::from_profile`]). With a foot, whose slope is
    /// steeper than the taper asked for, it is not said.
    fn draft_failed(e: solidcraft_smlib::Error, from: f64, d: Draft) -> KernelError {
        let e = match e {
            solidcraft_smlib::Error::Corner { why, at, closing } => {
                let closing = closing.filter(|_| !(d.foot > 0.0)).and_then(|c| c.from_profile(from, d.taper));
                solidcraft_smlib::Error::Corner { why, at, closing }
            }
            e => e,
        };
        failed("extrude", e)
    }

    fn corner(c: crate::DraftCorner) -> DraftCorner {
        match c {
            crate::DraftCorner::PreserveCurvature => DraftCorner::Curvature,
            crate::DraftCorner::Tangent => DraftCorner::Tangent,
            crate::DraftCorner::Round => DraftCorner::Round,
        }
    }

    fn p(v: Vec3) -> [f64; 3] {
        [v.x, v.y, v.z]
    }

    /// The segment in 3D on `plane`, as SMLib's curve.
    pub(crate) fn curve(plane: &Plane, s: &Seg2) -> Result<Curve> {
        let w = |q: Vec2| p(plane.to_world(q));
        let n = plane.x.cross(plane.y).normalized().ok_or_else(|| KernelError::Invalid("profile plane".into()))?;
        let bezier = |pts: &[Vec2], weights: &[f64]| {
            let degree = pts.len().saturating_sub(1);
            let points = pts.iter().zip(weights).map(|(q, wt)| {
                let [x, y, z] = w(*q);
                [x, y, z, *wt]
            });
            let knots = std::iter::repeat_n(0.0, degree + 1).chain(std::iter::repeat_n(1.0, degree + 1)).collect();
            Curve::Nurbs { degree, points: points.collect(), knots }
        };
        Ok(match *s {
            Seg2::Line { a, b } => Curve::Line { start: w(a), end: w(b) },
            Seg2::Arc { center, radius, start, sweep } => {
                // A full circle re-split for a loft may come out a rounding over one turn.
                if !(sweep.abs() <= std::f64::consts::TAU * (1.0 + 1e-9)) {
                    return Err(KernelError::Invalid("an arc turns more than once".into()));
                }
                let sweep = sweep.clamp(-std::f64::consts::TAU, std::f64::consts::TAU);
                // Clockwise in the plane is counter-clockwise about the other normal, where a
                // plane angle t is the angle -t.
                let (axis, a0) = if sweep >= 0.0 { (n, start) } else { (-n, -start) };
                Curve::Arc { center: w(center), axis: p(axis), reference: p(plane.x), radius, start: a0, end: a0 + sweep.abs() }
            }
            Seg2::Cubic { p0, p1, p2, p3 } => bezier(&[p0, p1, p2, p3], &[1.0; 4]),
            Seg2::Conic { a, apex, b, w: wt } => bezier(&[a, apex, b], &[1.0, wt, 1.0]),
            Seg2::Bezier { n: degree, p: pts } => {
                let pts = pts.get(..=usize::from(degree)).ok_or_else(|| KernelError::Invalid("Bézier degree".into()))?;
                bezier(pts, &vec![1.0; pts.len()])
            }
        })
    }

    /// The pieces as SMLib's curves: one each, but one B-spline for each run of pieces that join
    /// the one before them ([`Piece::joins_previous`]). A Bézier piece whose control points turn
    /// back on themselves goes in as its halves ([`unfolded`]): the same curve.
    fn curves(plane: &Plane, pieces: &[Piece]) -> Result<Vec<Curve>> {
        let mut out = Vec::new();
        let mut run = Vec::new();
        for x in pieces {
            if !x.joins_previous && !run.is_empty() {
                out.push(joined(std::mem::take(&mut run))?);
            }
            run.extend(unfolded(curve(plane, &x.seg)?, UNFOLD_DEPTH));
        }
        if !run.is_empty() {
            out.push(joined(run)?);
        }
        Ok(out)
    }

    /// The curves a sheet sweeps for `pieces` on `plane` ([`curves`]: one B-spline for each run
    /// of pieces of one curve), each closed run that turns back at its own start broken half-way
    /// round as an extrusion's is ([`broken_at_seams`]), with the pieces as they are swept.
    pub(crate) fn sheet_curves(plane: &Plane, pieces: &[Piece]) -> Result<(Vec<Curve>, Vec<Piece>)> {
        let pieces = broken_at_seams(plane, pieces)?;
        Ok((curves(plane, &pieces)?, pieces))
    }

    /// How sharply a Bézier piece's control polygon may turn back between neighbouring steps
    /// before the piece goes in as its halves (cosine of the turn, 160°). SMLib's check refuses
    /// a swept wall whose control net turns back by more than 170° ("Bad NonMonotonic CPts",
    /// #13243, #12107), though the curve itself may be smooth: a lettering outline drawn with
    /// one handle pulled past the other. Its halves are the same curve on control polygons
    /// closer to it, which turn less; 160° leaves the halves room below SMLib's 170°.
    const UNFOLD_TURN: f64 = -0.939_692_620_785_908_4;

    /// How many times a piece is halved at most: a curve that really turns back on itself (a
    /// cusp) has a control polygon that does at any depth, and goes in as it is.
    const UNFOLD_DEPTH: usize = 4;

    /// `c` as it goes into a sweep: a Bézier piece whose control polygon turns back by more than
    /// [`UNFOLD_TURN`] as its two halves at the middle of its parameter (de Casteljau, in
    /// homogeneous points, so a rational piece is split exactly too), each again so up to
    /// `depth` times; anything else as it is. [`joined`] takes the halves back as one B-spline:
    /// one curve, one wall.
    fn unfolded(c: Curve, depth: usize) -> Vec<Curve> {
        let Curve::Nurbs { degree, points, knots } = &c else { return vec![c] };
        if depth == 0 || points.len() != degree + 1 || knots.len() != 2 * (degree + 1) || !turns_back(points) {
            return vec![c];
        }
        let (left, right) = halves(points);
        let piece = |points: Vec<[f64; 4]>| Curve::Nurbs { degree: *degree, points, knots: knots.clone() };
        let mut out = unfolded(piece(left), depth - 1);
        out.extend(unfolded(piece(right), depth - 1));
        out
    }

    /// Whether the control polygon `points` (`[x, y, z, weight]`) turns back by more than
    /// [`UNFOLD_TURN`] between two steps, a step too short to have a direction passed over.
    fn turns_back(points: &[[f64; 4]]) -> bool {
        let at = |q: &[f64; 4]| Vec3::new(q[0], q[1], q[2]);
        let size = points.iter().map(|q| at(q).len()).fold(1.0, f64::max);
        let mut last: Option<Vec3> = None;
        for w in points.windows(2) {
            let [a, b] = w else { continue };
            let d = at(b) - at(a);
            let Some(step) = d.normalized().filter(|_| d.len() > size * 1e-12) else { continue };
            if last.is_some_and(|l| l.dot(step) < UNFOLD_TURN) {
                return true;
            }
            last = Some(step);
        }
        false
    }

    /// The control points of the two halves of the Bézier `points` (`[x, y, z, weight]`) split
    /// at the middle of its parameter, by de Casteljau's construction on the homogeneous points.
    fn halves(points: &[[f64; 4]]) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
        let hom = |q: &[f64; 4]| [q[0] * q[3], q[1] * q[3], q[2] * q[3], q[3]];
        let euclid = |h: [f64; 4]| if h[3] != 0.0 { [h[0] / h[3], h[1] / h[3], h[2] / h[3], h[3]] } else { h };
        let mut row: Vec<[f64; 4]> = points.iter().map(hom).collect();
        let (mut left, mut right) = (Vec::with_capacity(row.len()), Vec::with_capacity(row.len()));
        while let (Some(first), Some(last)) = (row.first().copied(), row.last().copied()) {
            left.push(euclid(first));
            right.push(euclid(last));
            let mid = |a: &[f64; 4], b: &[f64; 4]| [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), 0.5 * (a[2] + b[2]), 0.5 * (a[3] + b[3])];
            row = row.iter().zip(row.iter().skip(1)).map(|(a, b)| mid(a, b)).collect();
        }
        right.reverse();
        (left, right)
    }

    /// How sharply a closed run of pieces of one curve may turn back where it meets its own start
    /// before it is broken (cosine of the turn, 169.9°). SMLib's check refuses a closed wall
    /// whose control net turns back by more than 170° across its seam (#13243 is the same check
    /// within a piece): a section drawn as one closed spline round a trailing edge sharper than
    /// 10°. Just under 170°, so a run SMLib takes as it is stays one wall.
    const SEAM_TURN: f64 = -0.984_503_179_974_436_7;

    /// `pieces` with each closed run of pieces of one curve ([`Piece::joins_previous`]) that turns
    /// back by more than [`SEAM_TURN`] where it meets its own start broken half-way round: the
    /// same curve as two walls SMLib's check takes, each named by its first piece. A run that
    /// turns back between two of its pieces is taken as it is.
    fn broken_at_seams(plane: &Plane, pieces: &[Piece]) -> Result<Vec<Piece>> {
        // The directions a free-form piece leaves its start and reaches its end in, along its
        // control polygon as SMLib's control net has it.
        let legs = |x: &Piece| -> Result<Option<(Vec3, Vec3)>> {
            let Curve::Nurbs { points, .. } = curve(plane, &x.seg)? else { return Ok(None) };
            let at = |q: &[f64; 4]| Vec3::new(q[0], q[1], q[2]);
            let (Some(first), Some(last)) = (points.first().map(at), points.last().map(at)) else { return Ok(None) };
            let tiny = 1e-12 * first.len().max(last.len()).max(1.0);
            let leaves = points.iter().map(at).find(|q| q.dist(first) > tiny).and_then(|q| (q - first).normalized());
            let reaches = points.iter().rev().map(at).find(|q| q.dist(last) > tiny).and_then(|q| (last - q).normalized());
            Ok(leaves.zip(reaches))
        };
        let mut out = pieces.to_vec();
        let mut i = 0;
        while i < out.len() {
            let j = i + 1 + out.iter().skip(i + 1).take_while(|x| x.joins_previous).count();
            if j - i > 1
                && let (Some(x), Some(y)) = (out.get(j - 1), out.get(i))
                && x.seg.end().dist(y.seg.start()) <= 1e-9 * (1.0 + y.seg.start().len())
                && matches!((legs(x)?, legs(y)?), (Some((_, end)), Some((start, _))) if end.dot(start) < SEAM_TURN)
                && let Some(half) = out.get_mut(i + (j - i) / 2)
            {
                half.joins_previous = false;
            }
            i = j;
        }
        Ok(out)
    }

    /// Bézier curves of one degree, each starting where the one before ends, as the one B-spline
    /// they are, exactly, by solidcore (`solidcore_ops::sweep::join_profile_pieces`): their control
    /// points in a row on knots repeated the degree times at each joint, each piece's knot span as
    /// long as keeps the speed through the joint the same on both sides, so pieces meeting
    /// tangentially (the pieces of one ellipse or spline) join with a continuous first derivative:
    /// SMLib makes one wall over a curve that is, and splits it where the derivative jumps.
    fn joined(run: Vec<Curve>) -> Result<Curve> {
        if run.len() == 1 {
            return run.into_iter().next().ok_or_else(|| KernelError::Invalid("an empty run of curves".into()));
        }
        solidcore_ops::sweep::join_profile_pieces(&run)
            .map_err(|_| KernelError::Invalid("the pieces of one curve are not Béziers of one degree".into()))
    }

    /// A solidcore loft curve (homogeneous points) as SMLib's curve (points with their weights).
    fn ops_nurbs(c: solidcore_ops::sweep::LoftCurve) -> Curve {
        Curve::Nurbs { degree: c.degree, points: c.points.iter().map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3], h[3]]).collect(), knots: c.knots }
    }

    /// A chain of sketch segments on `plane` as SMLib's curves, one each, exactly (lines, arcs,
    /// Béziers and conics as NURBS): what SMLib's sweeps take as a profile or a path.
    #[allow(dead_code)] // For the sheet builders, which still build their own wires.
    pub(crate) fn chain_curves(plane: &Plane, segs: &[Seg2]) -> Result<Vec<Curve>> {
        segs.iter().map(|s| curve(plane, s)).collect()
    }

    /// The kernel body of an SMLib result: checked here when the evaluation's validation mode
    /// checks each step, left with the body for the feature's end when it checks each feature,
    /// and not checked otherwise (`crate::validation`).
    fn body_of(brep: Brep, what: &str) -> Result<Body> {
        body_of_ordered(brep, what).map(|(body, _)| body)
    }

    /// [`body_of`], with where each of the SMLib result's faces and edges is in the body's order.
    fn body_of_ordered(brep: Brep, what: &str) -> Result<(Body, Option<solidcraft_smlib::history::Order>)> {
        use crate::validation::Step;
        let step = crate::validation::step();
        let (body, order) = {
            let _span = solidcraft_profile::span("kernel", "body_from_smlib");
            crate::native::body_from_smlib_ordered(&brep)?
        };
        drop(brep);
        if step == Step::Check
            && let crate::validation::DecodedCheck::Refused(detail) = crate::validation::check_decoded(&format!("SMLib {what}"), body.record())?
        {
            return Err(failed(what, format!("SMLib's check refuses the result: {detail}")));
        }
        Ok((if step == Step::Defer { body.left_unchecked(&format!("SMLib {what}"), &[]) } else { body }, order))
    }

    /// [`body_of`] for a result valid by construction (a straight prism over a region proven
    /// simple): checked at once where every step is ([`crate::validation::Step::Check`]: the rig
    /// and the tests that ask for it keep proving the construction), and otherwise left to the
    /// feature's end as proved ([`Body::left_proved`]), which makes its SMLib form there, beside
    /// the evaluation, as the check made it, without the check.
    fn body_of_certified(brep: Brep, what: &str) -> Result<Body> {
        use crate::validation::Step;
        let step = crate::validation::step();
        let body = crate::native::body_from_smlib(&brep)?;
        drop(brep);
        if step == Step::Check
            && let crate::validation::DecodedCheck::Refused(detail) = crate::validation::check_decoded(&format!("SMLib {what}"), body.record())?
        {
            return Err(failed(what, format!("SMLib's check refuses the result: {detail}")));
        }
        // Valid by construction: a blend of it takes it as checked instead of running the check this
        // step skipped (check-once). Known before its SMLib form is made: a blend asks for that form
        // first, and a record SMLib's import refuses gives it none.
        crate::validation::know(&body, |k| k.constructed = true);
        Ok(if step == Step::Defer { body.left_proved(&format!("SMLib {what}")) } else { body })
    }

    /// The body (a solid or a sheet) a schema 4 record describes, taken by SMLib as a
    /// modeller's own record (no healing) and checked there.
    pub(crate) fn body_from_record(record: &solidcore_record::brep::Brep, what: &str) -> Result<Body> {
        let brep = Brep::from_record(record, true).map_err(|e| failed(what, e))?;
        body_of(brep, what)
    }

    /// [`body_from_record`], with the record face each face of the body was built from. SMLib's
    /// face `i` is record face `i`, and the order says where in the body each of its faces is;
    /// `None` where the import kept another number of faces.
    fn body_from_record_ordered(record: &solidcore_record::brep::Brep, what: &str) -> Result<(Body, Option<Vec<usize>>)> {
        let brep = Brep::from_record(record, true).map_err(|e| failed(what, e))?;
        let [kept, ..] = brep.counts().map_err(|e| failed(what, e))?;
        let (body, order) = body_of_ordered(brep, what)?;
        let from = order.filter(|_| kept == record.faces.len()).and_then(|o| {
            let mut from = vec![None; body.face_count()];
            for face in 0..kept {
                let at = if o.faces.is_empty() { face } else { *o.faces.get(face)? };
                *from.get_mut(at)? = Some(face);
            }
            from.into_iter().collect()
        });
        Ok((body, from))
    }

    /// The sketch segments `segs` on `plane` projected along `direction` onto the face of
    /// `body` at `face_at`: SMLib's projection (smlib_project_curves), each projected curve the
    /// B-spline SMLib made, as a record curve on its interval, within a millionth of the body's
    /// size of the true projection.
    pub(crate) fn project_onto_face(
        body: &Body,
        face_at: Vec3,
        plane: &Plane,
        segs: &[Seg2],
        direction: Vec3,
    ) -> Result<Vec<(solidcore_record::brep::Curve, [f64; 2])>> {
        let c = segs.iter().map(|s| curve(plane, s)).collect::<Result<Vec<_>>>()?;
        project_curves_onto_face(body, face_at, &c, direction)
    }

    /// The path spans `path` (sketch pieces or curves in space) projected along `direction`
    /// onto the face of `body` at `face_at`, as [`project_onto_face`].
    pub(crate) fn project_path_onto_face(
        body: &Body,
        face_at: Vec3,
        path: &[crate::PathSeg],
        direction: Vec3,
    ) -> Result<Vec<(solidcore_record::brep::Curve, [f64; 2])>> {
        let c = path.iter().map(path_curve).collect::<Result<Vec<_>>>()?;
        project_curves_onto_face(body, face_at, &c, direction)
    }

    fn project_curves_onto_face(body: &Body, face_at: Vec3, c: &[Curve], direction: Vec3) -> Result<Vec<(solidcore_record::brep::Curve, [f64; 2])>> {
        let out = body
            .smlib()?
            .project_curves(p(face_at), pick_reach(body), c, p(direction), curve_tolerance(body))
            .map_err(|e| curves_error("curve projection", e))?;
        record_curves(out, "curve projection")
    }

    /// The path spans `path` dropped onto the face of `body` at `face_at` square to its surface:
    /// SMLib's surface drop (each point to its foot on the surface, over the face's parameter
    /// box), each curve within a millionth of the body's size, as record curves on their
    /// intervals. A path only partly over the face, or dropped only in part, is refused.
    pub(crate) fn drop_path_onto_face(body: &Body, face_at: Vec3, path: &[crate::PathSeg]) -> Result<Vec<(solidcore_record::brep::Curve, [f64; 2])>> {
        let c = path.iter().map(path_curve).collect::<Result<Vec<_>>>()?;
        let out = body
            .smlib()?
            .drop_path(p(face_at), pick_reach(body), &c, curve_tolerance(body))
            .map_err(|e| curves_error("curve drop along the face's normal", e))?;
        match out {
            solidcraft_smlib::sweeps::DroppedPath::Whole(out) => record_curves(out, "curve drop along the face's normal"),
            solidcraft_smlib::sweeps::DroppedPath::RunsOff => Err(KernelError::Invalid(
                "the curve dropped along the face's normal runs off the face's edge; project it along a direction, or pick a face it lies over".into(),
            )),
            solidcraft_smlib::sweeps::DroppedPath::Incomplete => Err(KernelError::Invalid(
                "the curve could not be dropped whole along the face's normal: a part of it would be missing; project it along a direction, or split the curve"
                    .into(),
            )),
        }
    }

    /// [`project_path_onto_face`], each curve with the parameters where it turns back at the face's
    /// outline seen along `direction` (smlib_project_curves_with_turns).
    pub(crate) fn project_onto_face_with_turns(body: &Body, face_at: Vec3, path: &[crate::PathSeg], direction: Vec3) -> Result<Vec<crate::Turning>> {
        let c = path.iter().map(path_curve).collect::<Result<Vec<_>>>()?;
        let out = body
            .smlib()?
            .project_curves_with_turns(p(face_at), pick_reach(body), &c, p(direction), curve_tolerance(body))
            .map_err(|e| curves_error("curve projection", e))?;
        let (curves, turns): (Vec<_>, Vec<_>) = out.into_iter().map(|(c, interval, turns)| ((c, interval), turns)).unzip();
        let curves = record_curves(curves, "curve projection")?;
        Ok(curves.into_iter().zip(turns).map(|((curve, interval), turns)| crate::Turning { curve, interval, turns }).collect())
    }

    /// [`project_path_onto_face`] with each piece on the face continued past the face's edges on the
    /// face's surface extended (smlib_project_curves_past_face): per piece, the face's curves,
    /// their continuation (`None` where there is none) and whether it stops short of the curve's
    /// end at the extension's limit, as record curves on their intervals.
    pub(crate) fn project_past_face(body: &Body, face_at: Vec3, path: &[crate::PathSeg], direction: Vec3) -> Result<Vec<crate::PastFace>> {
        let c = path.iter().map(path_curve).collect::<Result<Vec<_>>>()?;
        let out = body
            .smlib()?
            .project_curves_past_face(p(face_at), pick_reach(body), &c, p(direction), curve_tolerance(body))
            .map_err(|e| curves_error("curve projection", e))?;
        out.into_iter()
            .map(|(on_face, whole, cut)| {
                let whole = whole.map(|w| record_curves(vec![w], "curve projection")).transpose()?.and_then(|mut w| w.pop());
                Ok(crate::PastFace { on_face: record_curves(on_face, "curve projection")?, whole, cut })
            })
            .collect()
    }

    /// The face of `body` at `face_at` cut by the plane through `plane_point` square to `normal`,
    /// SMLib's section curves on that face, as record curves on their intervals.
    pub(crate) fn face_section(
        body: &Body,
        face_at: Vec3,
        plane_point: Vec3,
        normal: Vec3,
    ) -> Result<Vec<(solidcore_record::brep::Curve, [f64; 2])>> {
        let out = body
            .smlib()?
            .face_section(p(face_at), pick_reach(body), p(plane_point), p(normal), curve_tolerance(body))
            .map_err(|e| curves_error("face section", e))?;
        record_curves(out, "face section")
    }

    /// How far a point may be from the face it picks: the kernel's picking reach.
    fn pick_reach(body: &Body) -> f64 {
        body.size().max(1e-9) * 1e-3 + 1e-6
    }

    /// How close a curve SMLib makes on a body's faces keeps to the true one: a millionth of the
    /// body's size.
    pub(crate) fn curve_tolerance(body: &Body) -> f64 {
        (body.size() * 1e-6).max(1e-6)
    }

    fn curves_error(what: &str, e: solidcraft_smlib::Error) -> KernelError {
        match e {
            solidcraft_smlib::Error::Empty => KernelError::Invalid(format!("{what}: no curve on the face")),
            solidcraft_smlib::Error::NoMatch { .. } => KernelError::Invalid(format!("{what}: no face of the body at the point")),
            e => failed(what, e),
        }
    }

    /// SMLib's NURBS curves as record curves (rational splines) on their intervals.
    fn record_curves(out: Vec<(Curve, [f64; 2])>, what: &str) -> Result<Vec<(solidcore_record::brep::Curve, [f64; 2])>> {
        out.into_iter()
            .map(|(c, interval)| match c {
                Curve::Nurbs { points, knots, .. } => {
                    let homogeneous = points.iter().map(|q| [q[0] * q[3], q[1] * q[3], q[2] * q[3], q[3]]).collect();
                    Ok((solidcore_record::brep::Curve::RationalSpline { knots, homogeneous }, interval))
                }
                _ => Err(failed(what, "a curve SMLib made is not a B-spline")),
            })
            .collect()
    }

    /// The closed `loops` of a flat face (the curves of each in order) carried `distance` along
    /// `way`, the face's unit normal: a line sweeps a plane and an arc a cylinder. The body has no
    /// history: the caller names its faces.
    pub(crate) fn extrude_loops(loops: &[Curve], way: Vec3, distance: f64) -> Result<Body> {
        body_of(Brep::extrude(loops, p(way), distance, 0.0, DraftCorner::default(), true).map_err(|e| failed("extrude", e))?, "extrude")
    }

    /// Cylinder built via `Brep::extrude` of the single circle arc on `plane` spanning `[lo, hi]`
    /// along `plane.normal()` with its seam at [`crate::build::SEAM_ANGLE`]. Produces the exact
    /// same B-rep as general `extrude` (with `solidcore`'s ray-free `stitch_solid` for a single
    /// right cylinder) while skipping `number_regions`, `broken_at_seams`, and `roles()` curve
    /// sampling. Carries the exact same cap/wall history and construction sources.
    pub(crate) fn cylinder(plane: &Plane, radius: f64, lo: f64, hi: f64, region: &Region2) -> Result<Body> {
        let (circle, n) = cylinder_circle(plane, radius, lo);
        let brep = Brep::extrude(&[circle], n, hi - lo, 0.0, DraftCorner::default(), true).map_err(|e| failed("extrude", e))?;
        let body = body_of(brep, "extrude")?;
        name_cylinder(body, plane, lo, hi, region)
    }

    /// The circle [`cylinder`] extrudes, at `lo` along the normal of `plane`, and the unit normal
    /// it goes along.
    pub(crate) fn cylinder_circle(plane: &Plane, radius: f64, lo: f64) -> (Curve, [f64; 3]) {
        let base = plane.offset(lo);
        let n = plane.normal();
        let circle = Curve::Arc {
            center: p(base.origin),
            axis: p(n),
            reference: p(plane.x),
            radius,
            start: crate::build::SEAM_ANGLE,
            end: crate::build::SEAM_ANGLE + std::f64::consts::TAU,
        };
        (circle, p(n))
    }

    /// `body`, a cylinder from `lo` to `hi` along `plane`'s normal, with the history and
    /// construction sources [`cylinder`] gives its own: the wall swept from the circle, the caps.
    pub(crate) fn name_cylinder(body: Body, plane: &Plane, lo: f64, hi: f64, region: &Region2) -> Result<Body> {
        let distance = hi - lo;
        let base = plane.offset(lo);
        let top = plane.offset(hi);
        // Each face's surface: from the record, or for a body another kernel holds (another
        // kernel's cylinder, adopted), what its kernel gives of each face, so no record is made.
        let surfaces: Vec<solidcore_record::brep::Surface> = if body.held_body().is_some() {
            (0..body.face_count()).map(|f| body.face_exact(f).map(|exact| exact.surface)).collect::<Option<_>>()
        } else {
            Some(body.kernel_record().faces.iter().map(|face| face.surface.clone()).collect())
        }
        .ok_or_else(|| failed("cylinder", "a face's surface is not given"))?;
        let size = body.size().max(1e-9);
        let tol = (size * 1e-5 + 1e-9).min(0.25 * distance);
        let seg = region.outer.segs.first().copied().ok_or_else(|| KernelError::Failed("cylinder profile segment".into()))?;
        let low_plane = Plane { origin: base.origin, x: plane.x, y: -plane.y };
        let cap_points = |surface: &solidcore_record::brep::Surface| -> Option<[Vec3; 3]> {
            match surface {
                solidcore_record::brep::Surface::Plane { origin, u_axis, v_axis } => {
                    let fo = crate::body::v3(*origin);
                    Some([fo, fo + crate::body::v3(*u_axis), fo + crate::body::v3(*v_axis)])
                }
                solidcore_record::brep::Surface::PlaneThrough { origin, u_point, v_point } => {
                    Some([crate::body::v3(*origin), crate::body::v3(*u_point), crate::body::v3(*v_point)])
                }
                _ => None,
            }
        };
        let mut prov = Vec::with_capacity(surfaces.len());
        let mut sources = Vec::with_capacity(surfaces.len());
        let (mut starts, mut ends, mut walls) = (0usize, 0usize, 0usize);
        for surface in &surfaces {
            if matches!(surface, solidcore_record::brep::Surface::Cylinder { .. }) {
                walls += 1;
                prov.push(record::profile(&[0usize]));
                sources.push(Some(crate::FaceSource::ExtrudeSide { segment: seg, plane: None, coalesced: false }));
            } else if let Some(pts) = cap_points(surface) {
                if pts.iter().all(|pt| base.height(*pt).abs() <= tol) {
                    starts += 1;
                    prov.push(record::cap(false));
                    sources.push(Some(crate::FaceSource::ExtrudeCap { high: false, region: region.clone(), plane: low_plane }));
                } else if pts.iter().all(|pt| top.height(*pt).abs() <= tol) {
                    ends += 1;
                    prov.push(record::cap(true));
                    sources.push(Some(crate::FaceSource::ExtrudeCap { high: true, region: region.clone(), plane: top }));
                } else {
                    return Err(failed("cylinder", "unexpected planar face on cylinder"));
                }
            } else {
                return Err(failed("cylinder", "unexpected surface on cylinder"));
            }
        }
        if (starts, ends, walls) != (1, 1, 1) {
            return Err(failed("cylinder", format!("unexpected cylinder face roles: start={starts}, end={ends}, wall={walls}")));
        }
        let body = body.with_face_sources(Some(std::sync::Arc::new(sources)));
        Ok(record::attach(body, &[], Some(prov), &[]))
    }

    /// SMLib's sphere about `center`, each face swept from the arc (segment 0) of the half disc
    /// a sphere revolves.
    pub(crate) fn sphere(center: Vec3, radius: f64) -> Result<Body> {
        let brep = Brep::make_sphere(p(center), radius).map_err(|e| failed("sphere", e))?;
        name_revolved_primitive(body_of(brep, "sphere")?)
    }

    /// A sphere's or torus's history as [`sphere`] and [`torus`] give it: every face swept from
    /// the one profile segment the solid revolves.
    pub(crate) fn name_revolved_primitive(body: Body) -> Result<Body> {
        let faces = body.face_count();
        Ok(record::attach(body, &[], Some(vec![record::profile(&[0usize]); faces]), &[]))
    }

    /// SMLib's torus about the Z axis through `center`, each face swept from the circle
    /// (segment 0) a torus revolves.
    pub(crate) fn torus(center: Vec3, major: f64, minor: f64) -> Result<Body> {
        let brep = Brep::make_torus(p(center), major, minor).map_err(|e| failed("torus", e))?;
        name_revolved_primitive(body_of(brep, "torus")?)
    }

    /// A point a wall is known by: on its edge in the start plane, or inside it; and the piece
    /// (by index) that sweeps it.
    struct Seed {
        at: Vec3,
        piece: usize,
        /// The point lies on its own edges but for rounding, and a neighbour closer than the usual
        /// nearness is not its own (a box's sides). Extrusions keep the usual nearness: designs
        /// have saved the names it gives the walls beside a very short side.
        exact: bool,
    }

    fn seeds(plane: &Plane, pieces: &[Piece], to: impl Fn(Vec3) -> Vec3) -> Vec<Seed> {
        pieces.iter().enumerate().map(|(piece, x)| Seed { at: to(plane.to_world(x.seg.point_at(0.5))), piece, exact: false }).collect()
    }

    /// What a face of a swept body is.
    #[derive(Clone, Debug, PartialEq)]
    enum Role {
        Start,
        End,
        /// A wall, swept from these pieces.
        Wall(BTreeSet<usize>),
        Unknown,
    }

    /// The role of each face of `body` swept from the profile in `start` (see the module notes),
    /// from the body's exact geometry: a face on the start plane is the start cap where a point
    /// of `edges` lies on it, one on `end` the end cap (with `end` unset and `rest_is_end`, a
    /// planar face nothing else claims); a wall comes from each piece whose point in `edges` lies
    /// on its edge in the start plane, or whose point in `inside` lies on it. Each point names
    /// the nearest edges or faces: one where SMLib split a curve or a wall lies on both.
    fn roles(body: &Body, start: &Plane, end: Option<&Plane>, edges: &[Seed], inside: &[Seed], rest_is_end: bool) -> Result<Vec<Role>> {
        use solidcore_ops::eval_curve::ExactCurve;
        use solidcore_record::brep::{Curve as RecordCurve, Surface};
        let r = body.kernel_record();
        let size = body.size().max(1e-9);
        // A cap lies on its plane to the evaluation's precision. Sized to the body, that can exceed
        // the gap between parallel start and end planes (a box 0.1 µm thick in a 14 mm body), which
        // would put each cap on both: it stays under a quarter of that gap.
        let gap = end
            .map(|e| start.height(e.origin).abs())
            .filter(|g| end.is_some_and(|e| e.normal().cross(start.normal()).len() < 1e-9) && *g > size * 1e-9)
            .unwrap_or(f64::INFINITY);
        let tol = (size * 1e-5 + 1e-9).min(0.25 * gap);
        let vertex = |v: u32| r.vertices.get(v as usize).map(|v| crate::body::v3(v.point));
        // A planar face's point and unit normal.
        let flat = |f: &solidcore_record::brep::Face| {
            let (o, u, v) = match &f.surface {
                Surface::Plane { origin, u_axis, v_axis } => (crate::body::v3(*origin), crate::body::v3(*u_axis), crate::body::v3(*v_axis)),
                Surface::PlaneThrough { origin, u_point, v_point } => {
                    let o = crate::body::v3(*origin);
                    (o, crate::body::v3(*u_point) - o, crate::body::v3(*v_point) - o)
                }
                _ => return None,
            };
            u.cross(v).normalized().map(|n| (o, n))
        };
        let on = |f: &solidcore_record::brep::Face, pl: &Plane| {
            flat(f).is_some_and(|(o, n)| n.dot(pl.normal()).abs() >= 1.0 - 1e-9 && pl.height(o).abs() <= tol)
        };
        // The edges in the start plane: their ends and middle on it.
        let mut base = Vec::new();
        for (i, e) in r.edges.iter().enumerate() {
            let (Some(a), Some(b)) = (vertex(e.vertices[0]), vertex(e.vertices[1])) else { continue };
            // An edge SMLib made within its own tolerance of the curve it stands for (a screw's
            // start) is taken to that tolerance.
            let reach = tol.max(e.tolerance);
            if start.height(a).abs() > reach || start.height(b).abs() > reach {
                continue;
            }
            let curve = ExactCurve::read(e.parameters()).map_err(|err| KernelError::Failed(format!("extrude history: edge {i}: {err}")))?;
            let [t0, t1] = e.interval;
            let mid = curve.point(0.5 * (t0 + t1)).ok_or_else(|| KernelError::Failed(format!("extrude history: edge {i} has no middle")))?;
            if start.height(mid).abs() > reach {
                continue;
            }
            // The curve's control points bound it.
            let mut bounds = solidcraft_geom::Aabb3::EMPTY;
            match e.parameters() {
                RecordCurve::Line { .. } => [a, b].into_iter().for_each(|q| bounds.add(q)),
                RecordCurve::Spline { points, .. } => points.iter().for_each(|q| bounds.add(crate::body::v3(*q))),
                RecordCurve::RationalSpline { homogeneous, .. } if homogeneous.iter().all(|h| h[3] > 0.0) => {
                    homogeneous.iter().for_each(|h| bounds.add(Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])))
                }
                _ => {
                    bounds = solidcraft_geom::Aabb3 { min: Vec3::new(-f64::MAX, -f64::MAX, -f64::MAX), max: Vec3::new(f64::MAX, f64::MAX, f64::MAX) }
                }
            }
            // A line by its ends; a curve searched from eight samples a knot span.
            let samples = match e.parameters() {
                RecordCurve::Line { .. } => None,
                RecordCurve::Spline { knots, .. } | RecordCurve::RationalSpline { knots, .. } => {
                    Some(8 * knots.windows(2).filter(|w| w[1] > w[0]).count().max(8))
                }
                _ => Some(64),
            };
            // Each knot span lies in the box of the control points it uses (the convex-hull
            // property, rational ones with positive weights too): a point farther than `reach`
            // from every span's box and from both ends is farther from the curve than any match
            // ([`super::spans_near`]).
            let spans = super::span_boxes(e.parameters()).map(|boxes| boxes.into_iter().map(|b| b.inflated(reach)).collect::<Vec<_>>());
            base.push((i, curve, e.interval, [a, b], samples, reach, bounds.inflated(reach), spans));
        }
        // Each seed's nearest edges, and the faces on them.
        let mut matched: Vec<(usize, usize)> = Vec::new();
        for s in edges {
            let ds: Vec<(usize, f64, f64)> = base
                .iter()
                .filter(|(_, _, _, ends, _, reach, bounds, spans)| bounds.contains(s.at) && super::spans_near(spans.as_deref(), *ends, *reach, s.at))
                .map(|(i, curve, interval, [a, b], samples, reach, ..)| {
                    let Some(samples) = samples else { return (*i, s.at.dist_to_segment(*a, *b), *reach) };
                    let along = crate::surfaces::nearest_parameter_in(curve, *interval, s.at, *samples).map_or(f64::INFINITY, |(_, d)| d);
                    (*i, along.min(s.at.dist(*a)).min(s.at.dist(*b)), *reach)
                })
                .collect();
            let nearest = ds.iter().map(|(_, d, _)| *d).fold(f64::INFINITY, f64::min);
            let tie = if s.exact { ((size + s.at.len()) * 1e-12).min(tol) } else { tol };
            matched.extend(ds.iter().filter(|(_, d, reach)| *d <= *reach && *d <= nearest + tie).map(|(i, ..)| (*i, s.piece)));
        }
        let faces_on = |e: usize| r.edges.get(e).into_iter().flat_map(|e| e.uses.iter().map(|u| u.face as usize));
        let touched: BTreeSet<usize> = matched.iter().flat_map(|(e, _)| faces_on(*e)).collect();
        let n = r.faces.len();
        // How far a point may lie off a face SMLib made to its own tolerance.
        let reach = r.edges.iter().map(|e| e.tolerance).fold(tol, f64::max);
        let ops = || body.ops_body().ok_or_else(|| KernelError::Failed("sweep history: the body is no SMLib body".into()));
        let points = |seeds: &[Seed]| seeds.iter().map(|s| p(s.at)).collect::<Vec<_>>();
        // A face in the start plane is the start cap where a profile point lies on it: on its edges
        // (an extrusion's), or inside it (a screw's start section, SMLib's approximation of the profile).
        let mut start_cap = Vec::with_capacity(r.faces.len());
        for (f, face) in r.faces.iter().enumerate() {
            let on_it = on(face, start)
                && (edges.is_empty() || touched.contains(&f) || {
                    let form = ops()?;
                    let (ops, order) = &*form;
                    let ds =
                        ops.face_distances(order, f, &points(edges)).map_err(|e| KernelError::Failed(format!("sweep history: face {f}: {e}")))?;
                    ds.iter().any(|d| d.is_some_and(|d| d <= reach))
                });
            start_cap.push(on_it);
        }
        let end_cap: Vec<bool> = r.faces.iter().map(|face| end.is_some_and(|e| on(face, e))).collect();
        let mut swept: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
        for (e, piece) in &matched {
            for f in faces_on(*e) {
                if !start_cap.get(f).copied().unwrap_or(false)
                    && !end_cap.get(f).copied().unwrap_or(false)
                    && let Some(set) = swept.get_mut(f)
                {
                    set.insert(*piece);
                }
            }
        }
        // Inside the walls: the faces nearest each point, as trimmed (a point on the edge between
        // two faces of one wall lies on both).
        if !inside.is_empty() {
            let form = ops()?;
            let (ops, order) = &*form;
            let points = points(inside);
            // Only a face within `reach` of a point can claim it below or be its nearest, so the
            // seam is asked about those alone and answers `None` for the rest: every face against
            // every point grew with the square of the profile's segment count (#15134).
            let ds =
                ops.face_distances_within(order, &points, reach).map_err(|e| KernelError::Failed(format!("sweep history: face distances: {e}")))?;
            for (j, s) in inside.iter().enumerate() {
                let d = |f: usize| ds.get(f).and_then(|d| d.get(j).copied().flatten()).unwrap_or(f64::INFINITY);
                let nearest = (0..n).map(d).fold(f64::INFINITY, f64::min);
                for f in (0..n).filter(|f| d(*f) <= reach && d(*f) <= nearest + tol) {
                    if !start_cap.get(f).copied().unwrap_or(false)
                        && !end_cap.get(f).copied().unwrap_or(false)
                        && let Some(set) = swept.get_mut(f)
                    {
                        set.insert(s.piece);
                    }
                }
            }
        }
        Ok(swept
            .into_iter()
            .enumerate()
            .map(|(f, set)| {
                if start_cap.get(f).copied().unwrap_or(false) {
                    Role::Start
                } else if end_cap.get(f).copied().unwrap_or(false) {
                    Role::End
                } else if !set.is_empty() {
                    Role::Wall(set)
                } else if end.is_none() && rest_is_end && r.faces.get(f).is_some_and(|face| flat(face).is_some()) {
                    Role::End
                } else {
                    log::debug!(target: "smlib", "sweep history: face {f} comes from no profile segment");
                    Role::Unknown
                }
            })
            .collect())
    }

    /// The pieces each profile curve of [`curves`] is made of: a piece that joins the one before
    /// it continues that curve.
    fn curve_pieces(pieces: &[Piece]) -> Vec<BTreeSet<usize>> {
        let mut out: Vec<BTreeSet<usize>> = Vec::new();
        for (i, x) in pieces.iter().enumerate() {
            match out.last_mut() {
                Some(run) if x.joins_previous => {
                    run.insert(i);
                }
                _ => out.push(BTreeSet::from([i])),
            }
        }
        out
    }

    /// The roles with each wall named by the pieces of the profile curve it comes from: `faces[i]`
    /// is that curve's index for face `i` of the body, `None` for a cap (its role stays).
    fn named_by_curve(roles: Vec<Role>, faces: &[Option<usize>], pieces: &[Piece]) -> Result<Vec<Role>> {
        if roles.len() != faces.len() {
            return Err(KernelError::Failed(format!("sweep history: {} faces, {} profile curves", roles.len(), faces.len())));
        }
        let curves = curve_pieces(pieces);
        roles
            .into_iter()
            .zip(faces)
            .map(|(role, face)| match face {
                None => Ok(role),
                Some(k) => curves
                    .get(*k)
                    .cloned()
                    .map(Role::Wall)
                    .ok_or_else(|| KernelError::Failed(format!("sweep history: profile curve {k} is no piece"))),
            })
            .collect()
    }

    /// The history the roles give: caps, and walls from their pieces' profile segments.
    fn history(roles: &[Role], pieces: &[Piece]) -> Vec<FaceProv> {
        roles
            .iter()
            .map(|r| match r {
                Role::Start => record::cap(false),
                Role::End => record::cap(true),
                Role::Wall(set) => record::profile(set.iter().filter_map(|i| pieces.get(*i)).flat_map(|x| x.numbers.iter())),
                Role::Unknown => record::generated(Vec::new()),
            })
            .collect()
    }

    fn with_history(body: Body, roles: &[Role], pieces: &[Piece]) -> Result<Body> {
        Ok(record::attach(body, &[], Some(history(roles, pieces)), &[]))
    }

    /// The profile `pieces` on `plane`, moved `from` along its normal, extruded `distance`
    /// along `sign` (±1) times the normal, straight or drafted.
    pub(crate) fn extrude(
        plane: &Plane,
        pieces: &[Piece],
        region: Option<&Region2>,
        from: f64,
        distance: f64,
        sign: f64,
        draft: Option<Draft>,
    ) -> Result<Body> {
        extrude_seeded(plane, pieces, region, from, distance, sign, draft, false)
    }

    /// [`extrude`] of a box's rectangle, straight along the plane's normal, with each wall named by
    /// its own side alone however thin the box is ([`Seed::exact`]).
    pub(crate) fn extrude_box(plane: &Plane, pieces: &[Piece], region: &Region2, from: f64, distance: f64) -> Result<Body> {
        extrude_seeded(plane, pieces, Some(region), from, distance, 1.0, None, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn extrude_seeded(
        plane: &Plane,
        pieces: &[Piece],
        region: Option<&Region2>,
        from: f64,
        distance: f64,
        sign: f64,
        draft: Option<Draft>,
        exact: bool,
    ) -> Result<Body> {
        let base = plane.offset(from);
        let n = profile_normal(plane)?;
        let dir = n * sign.signum();
        // Only extrusions take runs of pieces as one curve (`crate::build`).
        let pieces = &broken_at_seams(&base, pieces)?;
        let c = curves(&base, pieces)?;
        let top = plane.offset(from + sign.signum() * distance);
        let edges: Vec<Seed> = seeds(&base, pieces, |q| q).into_iter().map(|x| Seed { exact, ..x }).collect();
        let foot = draft.map_or(0.0, |d| d.foot);
        if let Some(d) = draft.filter(|d| d.foot > 0.0) {
            // A straight foot, then the walls sloping from its top to the far end the taper gives
            // from the base, joined face to face where they meet.
            if !(foot < distance) {
                return Err(KernelError::Invalid(format!("taper foot = {foot}")));
            }
            let knee = plane.offset(from + sign.signum() * foot);
            let lean = -(distance * d.taper.det_tan() / (distance - foot)).det_atan();
            let prism = Brep::extrude(&c, p(dir), foot, 0.0, DraftCorner::default(), true).map_err(|e| failed("extrude", e))?;
            let slope = Brep::extrude(&curves(&knee, pieces)?, p(dir), distance - foot, lean, corner(d.corner), true)
                .map_err(|e| draft_failed(e, from, d))?;
            let brep = prism.boolean(&slope, solidcraft_smlib::BooleanOp::Union).map_err(|e| failed("extrude", e))?;
            let brep = brep.ok_or_else(|| failed("extrude", "nothing is left"))?;
            let body = body_of(brep, "extrude")?;
            // The caps and the foot's walls from the base; the sloping walls (and the foot's again)
            // from the edges at the knee, which both stand on.
            let low = roles(&body, &base, Some(&top), &edges, &[], false)?;
            let high = roles(&body, &knee, Some(&top), &seeds(&knee, pieces, |q| q), &[], false)?;
            let roles: Vec<Role> = low
                .into_iter()
                .zip(high)
                .map(|(a, b)| match (a, b) {
                    (Role::Wall(mut x), Role::Wall(y)) => {
                        x.extend(y);
                        Role::Wall(x)
                    }
                    (Role::Unknown, w @ Role::Wall(_)) => w,
                    (a, _) => a,
                })
                .collect();
            return with_history(body, &roles, pieces);
        }
        // SMLib's draft is positive inward; the kernel's taper grows the profile.
        let lean = draft.map_or(0.0, |d| -d.taper);
        let rule = draft.map_or(DraftCorner::default(), |d| corner(d.corner));
        let brep = Brep::extrude(&c, p(dir), distance, lean, rule, true).map_err(|e| match draft {
            Some(d) => draft_failed(e, from * sign.signum(), d),
            None => failed("extrude", e),
        })?;
        // A straight prism over a region proven simple is a valid solid by construction.
        let certified = draft.is_none() && region.is_some_and(|r| cad_geom::simple_region::prism_proven(r, distance));
        let body = if certified { body_of_certified(brep, "extrude")? } else { body_of(brep, "extrude")? };
        named_extrusion(body, plane, pieces, region, &base, &top, &edges, draft.is_none() && sign > 0.0)
    }

    /// A straight extrusion's faces given their roles, construction sources (`sources`) and
    /// history, from the profile `pieces` as swept (broken at their seams).
    #[allow(clippy::too_many_arguments)]
    fn named_extrusion(
        body: Body,
        plane: &Plane,
        pieces: &[Piece],
        region: Option<&Region2>,
        base: &Plane,
        top: &Plane,
        edges: &[Seed],
        sources: bool,
    ) -> Result<Body> {
        let roles = roles(&body, base, Some(top), edges, &[], false)?;
        let sources = sources.then(|| extrude_sources(&roles, pieces, region, plane, base, top));
        let body = body.with_face_sources(sources.map(std::sync::Arc::new));
        with_history(body, &roles, pieces)
    }

    /// The curves another kernel extrudes for [`extrude`] without a draft along the normal
    /// (`sign` 1): the profile `pieces` moved `from` along `plane`'s normal and broken at their
    /// seams, each run of one curve as one curve, loop after loop, and the unit direction.
    #[cfg(feature = "backend-occt")]
    pub(crate) fn extrusion_curves(plane: &Plane, pieces: &[Piece], from: f64) -> Result<(Vec<Curve>, [f64; 3])> {
        let base = plane.offset(from);
        let n = profile_normal(plane)?;
        Ok((curves(&base, &broken_at_seams(&base, pieces)?)?, p(n)))
    }

    /// The unit normal of a profile's plane.
    fn profile_normal(plane: &Plane) -> Result<Vec3> {
        plane.x.cross(plane.y).normalized().ok_or_else(|| KernelError::Invalid("profile plane".into()))
    }

    /// The construction sources [`extrude`] gives its own faces, for another kernel's straight
    /// extrusion of `pieces` (as [`crate::build::extrusion_plans`] plans it) from `from` by
    /// `distance`, read from the history that kernel gives, renumbered (each wall's profile
    /// segments, each cap's end) instead of from the faces' geometry: a face whose history is
    /// none of those has none.
    pub(crate) fn extrusion_sources(
        history: &crate::history::History,
        plane: &Plane,
        pieces: &[Piece],
        region: &Region2,
        from: f64,
        distance: f64,
    ) -> Result<Vec<Option<crate::FaceSource>>> {
        use crate::history::FaceOrigin;
        let base = plane.offset(from);
        let pieces = &broken_at_seams(&base, pieces)?;
        let top = plane.offset(from + distance);
        let roles: Vec<Role> = history
            .faces
            .iter()
            .map(|f| match f.origins[..] {
                [FaceOrigin::Cap { end: false }] => Role::Start,
                [FaceOrigin::Cap { end: true }] => Role::End,
                ref origins => {
                    let segments: BTreeSet<usize> =
                        origins.iter().map_while(|o| if let FaceOrigin::Profile { segment } = o { Some(*segment) } else { None }).collect();
                    if segments.is_empty() || segments.len() != origins.len() {
                        return Role::Unknown;
                    }
                    // The pieces swept from those segments, and from no other.
                    let set: BTreeSet<usize> = pieces
                        .iter()
                        .enumerate()
                        .filter(|(_, x)| !x.numbers.is_empty() && x.numbers.iter().all(|n| segments.contains(n)))
                        .map(|(i, _)| i)
                        .collect();
                    if set.is_empty() { Role::Unknown } else { Role::Wall(set) }
                }
            })
            .collect();
        Ok(extrude_sources(&roles, pieces, Some(region), plane, &base, &top))
    }

    /// `body`, another kernel's extrusion of [`extrusion_curves`] by `distance`, with the roles,
    /// construction sources and history [`extrude`] gives its own.
    #[cfg(feature = "backend-occt")]
    pub(crate) fn name_extrusion(body: Body, plane: &Plane, pieces: &[Piece], region: Option<&Region2>, from: f64, distance: f64) -> Result<Body> {
        let base = plane.offset(from);
        let pieces = &broken_at_seams(&base, pieces)?;
        let top = plane.offset(from + distance);
        let edges = seeds(&base, pieces, |q| q);
        named_extrusion(body, plane, pieces, region, &base, &top, &edges, true)
    }

    /// The solid `pieces` (one closed loop) on `plane` sweep, moved `from` along its normal and
    /// drafted `d` over `distance` along `sign` × the normal, as [`extrude`] builds it, without
    /// its roles.
    fn drafted_loop(plane: &Plane, pieces: &[Piece], from: f64, distance: f64, sign: f64, d: Draft) -> Result<Brep> {
        let base = plane.offset(from);
        let n = profile_normal(plane)?;
        let dir = n * sign.signum();
        if d.foot > 0.0 {
            if !(d.foot < distance) {
                return Err(KernelError::Invalid(format!("taper foot = {}", d.foot)));
            }
            let knee = plane.offset(from + sign.signum() * d.foot);
            let lean = -(distance * d.taper.det_tan() / (distance - d.foot)).det_atan();
            let prism =
                Brep::extrude(&curves(&base, pieces)?, p(dir), d.foot, 0.0, DraftCorner::default(), true).map_err(|e| failed("extrude", e))?;
            let slope = Brep::extrude(&curves(&knee, pieces)?, p(dir), distance - d.foot, lean, corner(d.corner), true)
                .map_err(|e| draft_failed(e, from, d))?;
            let brep = prism.boolean(&slope, solidcraft_smlib::BooleanOp::Union).map_err(|e| failed("extrude", e))?;
            return brep.ok_or_else(|| failed("extrude", "nothing is left"));
        }
        Brep::extrude(&curves(&base, pieces)?, p(dir), distance, -d.taper, corner(d.corner), true)
            .map_err(|e| draft_failed(e, from * sign.signum(), d))
    }

    /// A drafted extrusion of a region with holes: SMLib's draft extrusion takes one loop, so the
    /// outer loop is drafted and each hole, turned counter-clockwise, is drafted the other way
    /// and cut from it. Every wall leans by the taper on the material's side, as a single
    /// drafted sweep would: a taper that narrows the outer boundary widens the holes. `outer` and
    /// `holes` are the loops' pieces at `from` as [`extrude`] takes them, `all` the region's
    /// pieces in their numbering (outer, then the holes as they bound the material), which the
    /// walls' roles name.
    pub(crate) fn extrude_drafted_with_holes(
        plane: &Plane,
        outer: &[Piece],
        holes: &[Vec<Piece>],
        all: &[Piece],
        from: f64,
        distance: f64,
        sign: f64,
        draft: Draft,
    ) -> Result<Body> {
        let mut brep = drafted_loop(plane, outer, from, distance, sign, draft)?;
        for h in holes {
            let cutter = drafted_loop(plane, h, from, distance, sign, Draft { taper: -draft.taper, ..draft })?;
            brep = brep
                .boolean(&cutter, solidcraft_smlib::BooleanOp::Subtract)
                .map_err(|e| failed("extrude", e))?
                .ok_or_else(|| KernelError::Invalid("the draft leaves nothing of the profile".into()))?;
        }
        let body = body_of(brep, "extrude")?;
        let base = plane.offset(from);
        let top = plane.offset(from + sign.signum() * distance);
        let low = roles(&body, &base, Some(&top), &seeds(&base, all, |q| q), &[], false)?;
        let roles: Vec<Role> = if draft.foot > 0.0 {
            // The sloping walls stand on their edges at the knee, as in [`extrude`].
            let knee = plane.offset(from + sign.signum() * draft.foot);
            let high = roles(&body, &knee, Some(&top), &seeds(&knee, all, |q| q), &[], false)?;
            low.into_iter()
                .zip(high)
                .map(|(a, b)| match (a, b) {
                    (Role::Wall(mut x), Role::Wall(y)) => {
                        x.extend(y);
                        Role::Wall(x)
                    }
                    (Role::Unknown, w @ Role::Wall(_)) => w,
                    (a, _) => a,
                })
                .collect()
        } else {
            low
        };
        with_history(body, &roles, all)
    }

    /// The construction sources of a straight extrusion's faces along the normal of `sketch`, as
    /// [`crate::extrude`] gives them: each cap the region at its end (both caps found once
    /// each), each wall swept from one piece that piece as drawn, a line's with the wall's plane.
    fn extrude_sources(
        roles: &[Role],
        pieces: &[Piece],
        region: Option<&Region2>,
        sketch: &Plane,
        base: &Plane,
        top: &Plane,
    ) -> Vec<Option<crate::FaceSource>> {
        let once = |role: &Role| roles.iter().filter(|r| *r == role).count() == 1;
        let caps = region.filter(|r| once(&Role::Start) && once(&Role::End) && numbered_segments(r) <= 4096);
        roles
            .iter()
            .map(|role| match role {
                Role::Start => caps.map(|r| crate::FaceSource::ExtrudeCap {
                    high: false,
                    region: r.clone(),
                    plane: Plane { origin: base.origin, x: sketch.x, y: -sketch.y },
                }),
                Role::End => caps.map(|r| crate::FaceSource::ExtrudeCap { high: true, region: r.clone(), plane: *top }),
                Role::Wall(set) if set.len() == 1 => set.first().and_then(|i| pieces.get(*i)).map(|x| {
                    let plane = match x.seg {
                        Seg2::Line { a, b } => (b - a).normalized().and_then(|d| {
                            let foot = a - d * a.dot(d);
                            Plane::new(sketch.to_world(foot), sketch.dir_to_world(d), sketch.normal())
                        }),
                        _ => None,
                    };
                    crate::FaceSource::ExtrudeSide { segment: x.drawn, plane, coalesced: false }
                }),
                // The one wall over a whole run of pieces of one curve: named by its first piece.
                Role::Wall(set) if run_starts(pieces, set).is_some() => run_starts(pieces, set)
                    .and_then(|i| pieces.get(i))
                    .map(|x| crate::FaceSource::ExtrudeSide { segment: x.drawn, plane: None, coalesced: false }),
                _ => None,
            })
            .collect()
    }

    /// The first piece of the run of joined pieces `set` is exactly (all of it, and nothing else).
    fn run_starts(pieces: &[Piece], set: &BTreeSet<usize>) -> Option<usize> {
        let (&first, &last) = (set.first()?, set.last()?);
        let run = pieces.get(first..=last)?;
        let whole = last - first + 1 == set.len()
            && run.first().is_some_and(|x| !x.joins_previous)
            && run.iter().skip(1).all(|x| x.joins_previous)
            && pieces.get(last + 1).is_none_or(|x| !x.joins_previous);
        (set.len() > 1 && whole).then_some(first)
    }

    fn numbered_segments(r: &Region2) -> usize {
        r.outer.segs.len() + r.holes.iter().map(|h| h.segs.len()).sum::<usize>()
    }

    /// `v` turned by `a` right-handed about the unit `k` (Rodrigues).
    fn turned(v: Vec3, k: Vec3, a: f64) -> Vec3 {
        v * a.det_cos() + k.cross(v) * a.det_sin() + k * (k.dot(v) * (1.0 - a.det_cos()))
    }

    /// The profile `pieces` on `plane` turned `angle` radians (signed, right-handed about `axis`)
    /// about the axis through `origin` (both in the plane). Segments on the axis sweep nothing.
    pub(crate) fn revolve(plane: &Plane, pieces: &[Piece], origin: Vec3, axis: Vec3, angle: f64, join_arcs: bool) -> Result<Body> {
        let (c, o, k, turn) = revolution_curves(plane, pieces, origin, axis, angle)?;
        let revolve = if join_arcs { Brep::revolve_joining_arcs } else { Brep::revolve };
        let brep = revolve(&c, o, k, turn, true).map_err(|e| failed("revolve", e))?;
        let body = body_of(brep, "revolve")?;
        name_revolution(body, plane, pieces, origin, Vec3::new(k[0], k[1], k[2]), turn)
    }

    /// The curves another kernel turns for [`revolve`] (arcs not joined), with the axis through
    /// `origin` along the unit axis and the angle (0 < angle <= 2π) it turns them by. A closed run
    /// that turns back at its own start is broken half-way round, as an extrusion's is
    /// ([`broken_at_seams`]).
    pub(crate) fn revolution_curves(
        plane: &Plane,
        pieces: &[Piece],
        origin: Vec3,
        axis: Vec3,
        angle: f64,
    ) -> Result<(Vec<Curve>, [f64; 3], [f64; 3], f64)> {
        let k = axis.normalized().ok_or_else(|| KernelError::Invalid("revolve axis".into()))?;
        let (k, turn) = if angle < 0.0 { (-k, -angle) } else { (k, angle) };
        let turn = turn.min(std::f64::consts::TAU);
        Ok((curves(plane, &broken_at_seams(plane, pieces)?)?, p(origin), p(k), turn))
    }

    /// `body`, a revolution of `pieces` by `turn` about the unit axis `k` through `origin`, with
    /// the roles and history [`revolve`] gives its own.
    pub(crate) fn name_revolution(body: Body, plane: &Plane, pieces: &[Piece], origin: Vec3, k: Vec3, turn: f64) -> Result<Body> {
        let size = body.size().max(1e-9);
        let off_axis = |q: Vec3| {
            let w = q - origin;
            (w - k * w.dot(k)).len() > size * 1e-7
        };
        let walls: Vec<Piece> = pieces
            .iter()
            .filter(|x| [0.0, 0.5, 1.0].iter().any(|t| off_axis(plane.to_world(x.seg.point_at(*t)))))
            .map(|x| Piece { seg: x.seg, numbers: x.numbers.clone(), drawn: x.drawn, joins_previous: false })
            .collect();
        let about = |q: Vec3, a: f64| origin + turned(q - origin, k, a);
        let full = turn >= std::f64::consts::TAU - 1e-9;
        let edges = seeds(plane, &walls, |q| q);
        let inside = seeds(plane, &walls, |q| about(q, turn * 0.5));
        let end = (!full).then(|| Plane { origin: about(plane.origin, turn), x: turned(plane.x, k, turn), y: turned(plane.y, k, turn) });
        // A full turn has no caps, and its profile plane holds seams only.
        let roles = if full {
            roles(&body, &plane.offset(size * 10.0), None, &[], &inside, false)?
        } else {
            roles(&body, plane, end.as_ref(), &edges, &inside, false)?
        };
        with_history(body, &roles, &walls)
    }

    /// Record curve `c` over `interval` as ONE SMLib curve, exactly: its path pieces
    /// ([`crate::point_path::curve_path`]: a line, a circle's arc, a polyline's lines, an
    /// ellipse's or a spline's rational Bézier spans), each as SMLib's curve ([`path_curve`]), and
    /// several joined as the one B-spline they are ([`joined`]; a line as the degree-1 Bézier it
    /// is). One edge in, one curve out: a cut along it makes one edge, as the edge was, where its
    /// pieces would make one edge each (a circle read back as its four quarter spans, #34058).
    pub(crate) fn edge_curve(c: &solidcore_record::brep::Curve, interval: [f64; 2]) -> Result<Curve> {
        let pieces = crate::point_path::curve_path(c, interval)?.iter().map(path_curve).collect::<Result<Vec<_>>>()?;
        if pieces.len() == 1 {
            return pieces.into_iter().next().ok_or_else(|| KernelError::Invalid("an edge with no curve".into()));
        }
        let bezier = |c: Curve| match c {
            Curve::Line { start: [ax, ay, az], end: [bx, by, bz] } => {
                Curve::Nurbs { degree: 1, points: vec![[ax, ay, az, 1.0], [bx, by, bz, 1.0]], knots: vec![0.0, 0.0, 1.0, 1.0] }
            }
            c => c,
        };
        joined(pieces.into_iter().map(bezier).collect())
    }

    /// A path segment as SMLib's curve, exactly.
    pub(crate) fn path_curve(s: &crate::PathSeg) -> Result<Curve> {
        Ok(match *s {
            crate::PathSeg::Line { a, b } => Curve::Line { start: p(a), end: p(b) },
            crate::PathSeg::Arc { a, center, axis, angle } => {
                let k = axis.normalized().ok_or_else(|| KernelError::Invalid("path arc axis".into()))?;
                let (k, turn) = if angle < 0.0 { (-k, -angle) } else { (k, angle) };
                let r = a - center;
                let radius = r.len();
                let reference = r.normalized().ok_or_else(|| KernelError::Invalid("path arc radius".into()))?;
                Curve::Arc { center: p(center), axis: p(k), reference: p(reference), radius, start: 0.0, end: turn }
            }
            crate::PathSeg::Curve { plane, seg } => curve(&plane, &seg)?,
            crate::PathSeg::Bezier(b) => {
                let degree = b.degree();
                let points = b.weighted_points().ok_or_else(|| KernelError::Invalid("a path span does not evaluate".into()))?;
                Curve::Nurbs { degree, points, knots: std::iter::repeat_n(0.0, degree + 1).chain(std::iter::repeat_n(1.0, degree + 1)).collect() }
            }
        })
    }

    /// The profile `pieces` on `plane` swept along `path`, turning with it, or only moving along
    /// it when `translate`. SMLib's sweep follows a smooth path; at a corner (the direction
    /// jumping) the path is swept piece by piece ([`cornered`]). A profile drawn away from the
    /// path's start is first carried there ([`profile_at_path_start`]).
    ///
    /// A profile that, carried to the start, would lie along the path there is looked at again
    /// where it is drawn: a closed path is begun at a joint of the drawn profile's plane instead
    /// ([`from_where_it_leaves_the_plane`]), so which curve the path is given from does not matter.
    pub(crate) fn sweep(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], translate: bool) -> Result<Body> {
        let carried = at_path_start(plane, segs_of(pieces), path, translate)?;
        let along = cad_geom::path::starts_square_to(path, carried.normal(), 1e-6);
        if !translate
            && along
            && let Some(path) = from_where_it_leaves_the_plane(plane, pieces, path)?
            && let Some((plane, path)) = begun_beside_its_corner(plane, path)?
            && mitre_cuts_only_the_ends(&plane, pieces, &path)?
        {
            return sweep_naming_folds(&plane, pieces, &path, false);
        }
        let carried = profile_at_path_start(plane, pieces, path, translate)?;
        sweep_naming_folds(&carried, pieces, path, translate)
    }

    /// [`sweep_from_start`], which says where a bend in the path folds the profile, should the
    /// sweep or its check fail ([`folding_refusal`]).
    fn sweep_naming_folds(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], translate: bool) -> Result<Body> {
        match sweep_from_start(plane, pieces, path, translate) {
            // A check left for the feature's end carries the reason, should it refuse.
            Ok(body) if !translate => Ok(match folding_refusal(plane, pieces, path) {
                Some(fold) => body.noting_fold(fold),
                None => body,
            }),
            // A fast run keeps its error: [`folded`]'s kind would leave out the certified run.
            Err(e @ (KernelError::Wrapper { .. } | KernelError::Failed(_)))
                if !translate && crate::rigor::rigor() == crate::rigor::Rigor::Certified =>
            {
                Err(match folding_refusal(plane, pieces, path) {
                    Some(fold) => crate::validation::folded(&fold, &e.to_string()),
                    None => e,
                })
            }
            other => other,
        }
    }

    /// A closed `path` with a side in the drawn profile's `plane`, where the profile stands, begun
    /// instead where it leaves that plane, at the corner nearest the profile
    /// ([`cad_geom::path::closed_path_leaving_plane`]).
    /// A closed path has no start of its own: a profile drawn on a plate's end face, for a sweep
    /// round the plate's top, has the end's edge in its plane, and the path's point nearest the
    /// profile is on that edge, along which the profile sweeps no volume (SMLib fails there with a
    /// bare status, #38042). None for any other path, and for a profile standing nearer a place
    /// where the path crosses its plane than any side in it. None too for a profile that reaches
    /// further inside than a round corner or bend of the path allows.
    ///
    /// Refused where the profile reaches so far inside that the mitres at a side's two corners
    /// cross within it, so the swept body would pass through itself.
    fn from_where_it_leaves_the_plane(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg]) -> Result<Option<Vec<crate::PathSeg>>> {
        const TOL: f64 = 1e-6;
        let inside: Vec<crate::PathSeg> = path.iter().filter(|s| s.lies_in(plane, CROSSING_SAMPLES, TOL)).copied().collect();
        let inside_lens: Vec<f64> = inside.iter().map(seg_len).collect();
        let from_inside = |q: Vec3| nearest_on_path(&inside, &inside_lens, q).map(|(p, _)| p.dist(q));
        let centre = middle_of(plane, segs_of(pieces));
        let Some(near) = from_inside(centre) else { return Ok(None) };
        let lens: Vec<f64> = path.iter().map(seg_len).collect();
        let drawn_across =
            crossings(plane, path, &lens).into_iter().any(|(q, _)| q.dist(centre) < near - TOL && from_inside(q).is_some_and(|d| d > TOL));
        if drawn_across {
            return Ok(None);
        }
        let outline: Vec<Vec3> =
            pieces.iter().flat_map(|x| (0..=8).map(move |i| x.seg.point_at(f64::from(i) / 8.0))).map(|q| plane.to_world(q)).collect();
        let Some(path) = cad_geom::path::closed_path_leaving_plane(path, plane, &outline, CROSSING_SAMPLES, TOL) else { return Ok(None) };
        // Swept from here, a profile that folds in a bend can come out as a closed body of the wrong size.
        let segs: Vec<Seg2> = pieces.iter().map(|x| x.seg).collect();
        if cad_geom::path::reaches_past_an_arc(&path, plane, &segs) || cad_geom::path::folding_bend(&path, plane, &segs).is_some() {
            return Ok(None);
        }
        if let Some(side) = cad_geom::path::side_short_of_its_mitres(&path, &outline, TOL) {
            let mm = |v: f64| match crate::blend::trimmed_mm(v) {
                zero if zero == "-0" => "0".to_owned(),
                v => v,
            };
            let at = |p: Vec3| format!("({}, {}, {})", mm(p.x), mm(p.y), mm(p.z));
            return Err(KernelError::Invalid(format!(
                "the profile reaches too far inside the path's corners at {} and {}: the side between them is {} mm long and this profile needs {} mm there, so the swept body would cross itself: make the profile narrower, or draw it on the outside of the path",
                at(side.from),
                at(side.to),
                mm(side.length),
                mm(side.needed)
            )));
        }
        Ok(Some(path))
    }

    /// The closed `path` begun at a corner, where the profile on `plane` stands, and the profile
    /// there. A path with no other corner is one smooth run, whose ends would meet at the corner
    /// unmitred: it is begun instead at the joint furthest from the corner along the path, with the
    /// profile carried there, so the corner lies between two long runs and [`cornered`] mitres it.
    /// None where a segment before every such joint is neither a line nor an arc, whose motion
    /// [`carried_along`] doesn't give, and where the mitre would cut more than the runs' own ends
    /// ([`mitre_cuts_only_the_ends`]).
    fn begun_beside_its_corner(plane: &Plane, path: Vec<crate::PathSeg>) -> Result<Option<(Plane, Vec<crate::PathSeg>)>> {
        if smooth_runs(&path)?.0.len() > 1 {
            return Ok(Some((*plane, path)));
        }
        let total: f64 = path.iter().map(seg_len).sum();
        let mut furthest: Option<(f64, Plane, Vec<crate::PathSeg>)> = None;
        for k in 1..path.len() {
            let Some((before, after)) = path.split_at_checked(k) else { break };
            let along: f64 = before.iter().map(seg_len).sum();
            let Some(motion) = carried_along(before, along) else { break };
            let away = along.min(total - along);
            if furthest.as_ref().is_none_or(|f| away > f.0) {
                furthest = Some((away, placed(plane, &motion), after.iter().chain(before).copied().collect()));
            }
        }
        Ok(furthest.map(|(_, plane, path)| (plane, path)))
    }

    /// Whether the mitre at the one corner of `path`, which starts at a smooth joint with the
    /// profile on `plane`, cuts only the ends of the two runs that meet there. What a mitre cuts
    /// away ([`mitre_cutter`]) is a block beside the corner: a run shorter than the profile reaches
    /// has nothing left to be cut back, and one that starts near the corner, or comes back past it,
    /// as along the other side of a thin plate, would lose a piece there too, with nothing to say
    /// so. In a tight round at the corner a part of the profile can also swing past the mitre beside
    /// the block, and would be left standing. Each run is looked at in sections along it, the block
    /// taken larger by the distance between the points looked at. False as well where a run's motion isn't known
    /// ([`carried_along`]).
    fn mitre_cuts_only_the_ends(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg]) -> Result<bool> {
        const SECTIONS: u32 = 512;
        const POINTS: u32 = 32;
        let (runs, _) = smooth_runs(path)?;
        let [first, second] = runs.as_slice() else { return Ok(true) };
        let (Some(arriving), Some(leaving)) = (path.get(first.clone()), path.get(second.clone())) else { return Ok(false) };
        let (Some(last), Some(next)) = (arriving.last(), leaving.first()) else { return Ok(false) };
        let (Some((_, t1)), Some((t2, _))) = (last.tangents(), next.tangents()) else { return Ok(false) };
        let length = |run: &[crate::PathSeg]| run.iter().map(seg_len).sum::<f64>();
        let Some(motion) = carried_along(arriving, length(arriving)) else { return Ok(false) };
        let m = mitre_of(seg_ends(last)?.1, t1, t2)?;
        let exit = placed(plane, &motion);
        let entry = turned_plane(&exit, m.at, m.axis, m.turn);
        let post = corner_mitre_lead(exit.origin, exit.x, exit.y, pieces, m, true);
        let pre = corner_mitre_lead(entry.origin, entry.x, entry.y, pieces, m, false);
        let cut_out = mitre_cutter(exit.origin, exit.x, exit.y, pieces, m.at, t1, m.normal, m.axis, post, arc_spec(last));
        let cut_in = mitre_cutter(entry.origin, entry.x, entry.y, pieces, m.at, -t2, -m.normal, m.axis, pre, arc_spec(next));
        let outline: Vec<Vec<Vec2>> =
            pieces.iter().map(|x| (0..=POINTS).map(|i| x.seg.point_at(f64::from(i) / f64::from(POINTS))).collect()).collect();
        let gap = outline.iter().flat_map(|side| side.windows(2)).map(|w| w[0].dist(w[1])).fold(0.0, f64::max);
        for (route, from, cut, arrives) in [(arriving, plane, &cut_out, true), (leaving, &entry, &cut_in, false)] {
            let whole = length(route);
            let step = whole / f64::from(SECTIONS);
            // the stretch at the corner that the mitre is there to cut
            let own = 1.1 * cut.back + 3.0 * (step + gap) / m.cos_half;
            if whole <= own {
                return Ok(false);
            }
            let mut before: Option<Plane> = None;
            for i in 0..=SECTIONS {
                let along = step * f64::from(i);
                let Some(motion) = carried_along(route, along) else { return Ok(false) };
                let at = placed(from, &motion);
                let away = if arrives { whole - along } else { along };
                let wrong = outline.iter().flatten().any(|q| {
                    let p = at.to_world(*q);
                    if away > own {
                        cut.holds(p, gap + before.as_ref().map_or(step, |b| b.to_world(*q).dist(p)))
                    } else {
                        // past the mitre and beside the block, as round a tight arc: left standing
                        cut.past(p) > 1e-6 && !cut.holds(p, 0.0)
                    }
                });
                if wrong {
                    return Ok(false);
                }
                before = Some(at);
            }
        }
        Ok(true)
    }

    /// [`sweep`] of a profile already where the sweep starts.
    fn sweep_from_start(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], translate: bool) -> Result<Body> {
        // An inner offset can consume a whole run. Resolve its supporting-line envelope before
        // making solids: trimming that run alone would be empty, and its surviving neighbours
        // must meet each other instead. The profile remains in its original world position.
        let section: Vec<Seg2> = pieces.iter().map(|p| p.seg).collect();
        let inset = if translate { None } else { cad_geom::path_corner::inset_past_consumed_runs(path, plane, &section) };
        let path = inset.as_deref().unwrap_or(path);
        if translate {
            // Every segment's direction of travel, at its ends and between them.
            let bad = || KernelError::Invalid("a path segment has no direction".into());
            let tangents = path
                .iter()
                .flat_map(|s| (0..=CROSSING_SAMPLES).map(move |i| seg_at(s, i as f64 / CROSSING_SAMPLES as f64).map(|(_, t)| t)))
                .collect::<Option<Vec<Vec3>>>()
                .ok_or_else(bad)?;
            crate::sweep_path::crossing_check(plane, &tangents, false)?;
        } else {
            turning_check(plane, pieces, path)?;
            in_path_plane_check(plane, path)?;
        }
        let (runs, closing_corner) = smooth_runs(path)?;
        if runs.len() > 1 || (!translate && closing_corner) {
            return mitred(plane, pieces, path, &runs, translate);
        }
        let (brep, [_, middle, last]) = swept_open(plane, pieces, path, translate)?;
        let body = body_of(brep, "sweep")?;
        // The walls known by the profile carried half way (past the start's edges: a wall the
        // start touches by no edge, as round a closed path), and half way along each segment of
        // the path (SMLib makes a wall along each segment of a path of several).
        let mut inside = seeds(plane, pieces, |q| apply(&middle, q));
        inside.extend(segment_seeds(plane, pieces, path, 0..path.len(), translate));
        let start = path.first().map(crate::PathSeg::start);
        let end = path.last().map(seg_ends).transpose()?.map(|(_, b)| b);
        let roles = match (start, end) {
            // Round a closed path there are no caps, and the start holds seams only.
            (Some(a), Some(b)) if a.dist(b) <= 1e-6 => roles(&body, &plane.offset(body.size().max(1e-9) * 10.0), None, &[], &inside, false)?,
            _ => roles(&body, plane, Some(&placed(plane, &last)), &seeds(plane, pieces, |q| q), &inside, false)?,
        };
        with_history(body, &roles, pieces)
    }

    /// [`crate::sweep_path::crossing_check`] with `turning` of the profile on `plane`, already where the
    /// sweep starts, against the path's direction there. It applies only to a profile the path
    /// starts in (the start point lies inside the profile or on its outline): that profile lies
    /// along the path. One that sits off the path, though its plane holds the direction, still
    /// sweeps a volume and is left to the sweep.
    fn turning_check(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg]) -> Result<()> {
        let (t0, _) =
            path.first().and_then(crate::PathSeg::tangents).ok_or_else(|| KernelError::Invalid("a path segment has no direction".into()))?;
        let Some(start) = path.first().map(crate::PathSeg::start) else { return Ok(()) };
        if path_starts_in(plane, pieces, start) {
            crate::sweep_path::crossing_check(plane, &[t0], true)?;
        }
        Ok(())
    }

    /// A profile turning with a path that runs in the profile's own plane all the way (every
    /// direction of travel square to the plane's normal, to 1e-6 rad) stays in that plane at
    /// every station and sweeps no volume, wherever it sits off the path: SMLib fails on it with a
    /// bare status (#29057). It is refused as [`turning_check`] refuses a profile the path starts
    /// in. So is one whose plane holds the direction at the start of a path with a straight line in
    /// it. Any other path that leaves the plane is left to the sweep, as a profile off the path
    /// whose plane holds only the start's direction sweeps a volume round an arc.
    fn in_path_plane_check(plane: &Plane, path: &[crate::PathSeg]) -> Result<()> {
        if cad_geom::path::runs_square_to(path, plane.normal(), CROSSING_SAMPLES, 1e-6) {
            return Err(KernelError::Invalid(
                "the profile lies in the path's own plane, so carried along the path it would stay in that plane and sweep no volume: draw the profile across the path".into(),
            ));
        }
        // The profile keeps its angle to the path, so one whose plane holds the direction at the
        // start holds it on every line of the path, and is carried along each within its own
        // plane, touching the path or not. Round an arc alone a profile off the path still turns.
        let start = path.first().and_then(crate::PathSeg::tangents);
        if let Some((t0, _)) = start
            && path.iter().any(|s| matches!(s, crate::PathSeg::Line { .. }))
        {
            crate::sweep_path::crossing_check(plane, &[t0], true)?;
        }
        Ok(())
    }

    /// Why a sweep that failed cannot be made, where the profile, turning with a free-form path,
    /// reaches further towards the inside of a bend than the bend allows: it folds back through
    /// itself there, which SMLib's check refuses in its own words (#30862). Names the place and
    /// the sizes; `None` where no bend folds it. Used only for a sweep or a check that failed, so
    /// no sweep the check passes is refused.
    fn folding_refusal(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg]) -> Option<String> {
        let segs: Vec<Seg2> = pieces.iter().map(|x| x.seg).collect();
        let bend = cad_geom::path::folding_bend(path, plane, &segs)?;
        let mm = crate::blend::trimmed_mm;
        let here = format!(
            "the profile reaches too far into a bend in the path: at ({}, {}, {}) the path's radius is {} mm",
            mm(bend.at.x),
            mm(bend.at.y),
            mm(bend.at.z),
            mm(bend.radius)
        );
        // Square to the path, what may be reached is the radius; tilted, it is less.
        Some(if (bend.allowed - bend.radius).abs() <= 1e-6 * bend.radius {
            format!(
                "{here} and the profile reaches {} mm towards the inside of the bend: keep it within the radius there, or widen the bend",
                mm(bend.reach)
            )
        } else if bend.reach > 1e-6 {
            format!(
                "{here} and the profile, tilted to the path as it is, reaches {} mm towards the inside of the bend, measured square to the path, where it may reach {} mm: keep it within that, or widen the bend",
                mm(bend.reach),
                mm(bend.allowed)
            )
        } else {
            format!(
                "{here} and the profile, tilted to the path as it is, folds back through itself there: draw it square to the path, or widen the bend"
            )
        })
    }

    /// Whether `start`, a point of `plane` (to the sweep's tolerance), lies inside the profile
    /// `pieces` by the even-odd rule on their outlines sampled at 64 points a piece, or within a
    /// millionth of the profile's size of one of those points.
    fn path_starts_in(plane: &Plane, pieces: &[Piece], start: Vec3) -> bool {
        const SAMPLES: usize = 64;
        let p = plane.to_local(start);
        let outline: Vec<Vec<Vec2>> = pieces.iter().map(|x| (0..=SAMPLES).map(|i| x.seg.point_at(i as f64 / SAMPLES as f64)).collect()).collect();
        let (mut lo, mut hi) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
        for q in outline.iter().flatten() {
            (lo, hi) = (Vec2::new(lo.x.min(q.x), lo.y.min(q.y)), Vec2::new(hi.x.max(q.x), hi.y.max(q.y)));
        }
        let near = 1e-6 * (hi - lo).len();
        if outline.iter().flatten().any(|q| (*q - p).len() <= near) {
            return true;
        }
        let mut crossings = 0;
        for chain in &outline {
            for w in chain.windows(2) {
                let (a, b) = (w[0], w[1]);
                if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
                    crossings += 1;
                }
            }
        }
        crossings % 2 == 1
    }

    /// The sweep of the profile on `plane` along `path`, with the rigid motions SMLib reports
    /// carrying the profile onto its first, middle and last sections.
    fn swept(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], translate: bool) -> Result<(Brep, [Affine; 3])> {
        let c = curves(plane, pieces)?;
        let route = path.iter().map(path_curve).collect::<Result<Vec<_>>>()?;
        let frame = if translate { SweepFrame::Translate } else { SweepFrame::Follow };
        Brep::sweep_placed(&c, &route, frame, true).map_err(|e| sweep_failed(path, e))
    }

    /// SMLib's refusal of a sweep along `path`, in words where its cause says why: an arc of the
    /// path is swept as a turn about the arc's axis, and the profile can reach across that axis,
    /// past the centre of the bend (#12126).
    fn sweep_failed(path: &[crate::PathSeg], e: solidcraft_smlib::Error) -> KernelError {
        let tightest = path
            .iter()
            .filter_map(|s| match *s {
                crate::PathSeg::Arc { a, center, .. } => Some(a.dist(center)),
                _ => None,
            })
            .min_by(f64::total_cmp);
        match tightest {
            Some(radius) if e.is_axis_inside_face() => KernelError::Invalid(format!(
                "the profile reaches past the centre of a bend in the path: it must stay inside the radius of every bend it turns towards (the tightest bend here is {} mm)",
                crate::blend::trimmed_mm(radius)
            )),
            _ => failed("sweep", e),
        }
    }

    /// `q` moved by the motion `a`.
    fn apply(a: &Affine, q: Vec3) -> Vec3 {
        let col = |i: usize| a.m.get(i).map_or(Vec3::ZERO, |c| Vec3::new(c[0], c[1], c[2]));
        col(0) * q.x + col(1) * q.y + col(2) * q.z + Vec3::new(a.t[0], a.t[1], a.t[2])
    }

    /// `pl` carried by the motion `a` (a rigid motion: its directions turn with it).
    fn placed(pl: &Plane, a: &Affine) -> Plane {
        let o = apply(a, Vec3::ZERO);
        Plane { origin: apply(a, pl.origin), x: apply(a, pl.x) - o, y: apply(a, pl.y) - o }
    }

    /// The path's segments in runs along which its direction carries on (within a thousandth of
    /// a radian across each joint): a new run starts at each corner. Also reports whether a closed
    /// path of two or more segments has a sharp corner at its closing joint.
    fn smooth_runs(path: &[crate::PathSeg]) -> Result<(Vec<std::ops::Range<usize>>, bool)> {
        let ends: Vec<(Vec3, Vec3)> = path
            .iter()
            .map(crate::PathSeg::tangents)
            .collect::<Option<_>>()
            .ok_or_else(|| KernelError::Invalid("a path segment has no direction".into()))?;
        let is_corner = |a: Vec3, b: Vec3| a.dot(b) < (1e-3f64).det_cos();
        let mut runs = Vec::new();
        let mut from = 0;
        for (i, w) in ends.windows(2).enumerate() {
            if is_corner(w[0].1, w[1].0) {
                runs.push(from..i + 1);
                from = i + 1;
            }
        }
        runs.push(from..path.len());
        let closing_corner = path.len() >= 2
            && path.first().zip(path.last()).is_some_and(|(f, l)| l.end().dist(f.start()) <= 1e-6)
            && ends.first().zip(ends.last()).is_some_and(|(&(t0, _), &(_, t1))| is_corner(t1, t0));
        Ok((runs, closing_corner))
    }

    /// `pl` carried rigidly by a turn of `angle` about the unit `k` through `center`.
    fn turned_plane(pl: &Plane, center: Vec3, k: Vec3, angle: f64) -> Plane {
        Plane { origin: center + turned(pl.origin - center, k, angle), x: turned(pl.x, k, angle), y: turned(pl.y, k, angle) }
    }

    fn moved_plane(pl: &Plane, by: Vec3) -> Plane {
        Plane { origin: pl.origin + by, ..*pl }
    }

    /// Where `s` starts and ends.
    fn seg_ends(s: &crate::PathSeg) -> Result<(Vec3, Vec3)> {
        Ok(match *s {
            crate::PathSeg::Line { a, b } => (a, b),
            crate::PathSeg::Arc { a, center, axis, angle } => {
                let k = axis.normalized().ok_or_else(|| KernelError::Invalid("path arc axis".into()))?;
                (a, crate::build::rotate_about(a, center, k, angle))
            }
            crate::PathSeg::Curve { plane, seg } => (plane.to_world(seg.start()), plane.to_world(seg.end())),
            crate::PathSeg::Bezier(b) => (b.start(), b.end()),
        })
    }

    /// The mitre plane at a sharp corner between two smooth runs: the corner point `at`, the
    /// unit `normal` halving the corner (`(t1 + t2).normalized()`, pointing from the incoming run
    /// into the outgoing run), the unit corner `axis` (`(t1 × t2).normalized()`, perpendicular to
    /// `normal`, `t1`, and `t2`), the in-plane `binormal` (`normal × axis`), the cosine of half
    /// the turn (`t1 · normal = t2 · normal`), and the turn angle in radians.
    #[derive(Clone, Copy)]
    struct CornerMitre {
        at: Vec3,
        normal: Vec3,
        axis: Vec3,
        binormal: Vec3,
        cos_half: f64,
        turn: f64,
    }

    /// The affine frame `(origin, x, y)` of `pl` carried by `map`.
    fn mapped_frame(pl: &Plane, map: &Affine) -> (Vec3, Vec3, Vec3) {
        (affine_apply(map, pl.origin), affine_turn(map, pl.x), affine_turn(map, pl.y))
    }

    /// How far a section (`pieces` in the affine frame `(origin, x, y)`) must extend straight
    /// along the run tangent past the corner `m` so every point crosses onto the cut side of the
    /// mitre plane (`+m.normal` at an exit corner, `-m.normal` at an entry corner). Only the
    /// component along `cut_normal` enters the lead, so an out-of-plane profile offset along the
    /// corner axis adds nothing (#23185).
    fn corner_mitre_lead(origin: Vec3, x: Vec3, y: Vec3, pieces: &[Piece], m: CornerMitre, is_exit: bool) -> f64 {
        let cut_normal = if is_exit { m.normal } else { -m.normal };
        let behind = reach_along(origin, x, y, pieces, m.at, -cut_normal).max(0.0);
        let ahead = reach_along(origin, x, y, pieces, m.at, cut_normal).max(0.0);
        let u_span = (reach_along(origin, x, y, pieces, m.at, m.axis) + reach_along(origin, x, y, pieces, m.at, -m.axis)).max(0.0);
        let v_span = (reach_along(origin, x, y, pieces, m.at, m.binormal) + reach_along(origin, x, y, pieces, m.at, -m.binormal)).max(0.0);
        let section_span = (ahead + behind).max(u_span).max(v_span);
        (behind / m.cos_half) * 1.1 + section_span * 1e-3 + 1e-6
    }

    /// The box a mitre cuts away ([`MitreBox`]) of the corner section, `pieces` in `(origin, x, y)`,
    /// swept along `dir`: [`mitre_cutter_solid`] extrudes it.
    #[allow(clippy::too_many_arguments)]
    fn mitre_cutter(
        origin: Vec3,
        x: Vec3,
        y: Vec3,
        pieces: &[Piece],
        at: Vec3,
        dir: Vec3,
        cut_normal: Vec3,
        axis: Vec3,
        lead: f64,
        adjacent_arc: Option<(Vec3, Vec3, f64)>,
    ) -> MitreBox {
        MitreBox::new(|from, d| reach_along(origin, x, y, pieces, from, d), at, dir, cut_normal, axis, lead, adjacent_arc)
    }

    /// What a mitre cuts away: the solid of [`mitre_cutter`].
    fn mitre_cutter_solid(b: &MitreBox) -> Result<Brep> {
        let [(u0, u1), (v0, v1)] = b.across;
        let c = [b.at + b.u * u0 + b.v * v0, b.at + b.u * u1 + b.v * v0, b.at + b.u * u1 + b.v * v1, b.at + b.u * u0 + b.v * v1];
        let rect: Vec<Curve> = (0..4).map(|i| Curve::Line { start: p(c[i]), end: p(c[(i + 1) % 4]) }).collect();
        Brep::extrude(&rect, p(b.n), b.depth, 0.0, DraftCorner::default(), true).map_err(|e| failed("mitre", e))
    }

    /// Whether the profile carried along `route[range]` enters the interior of `cutter` (the
    /// oriented box of a corner mitre at the other end of the same run). Used so an unreached
    /// smooth run is split off from its corner stretch only when the mitre box would otherwise
    /// cut into distant segments of the same run (#40044).
    fn segments_overlap_mitre_box(
        plane: &Plane,
        pieces: &[Piece],
        route: &[crate::PathSeg],
        range: std::ops::Range<usize>,
        cutter: &MitreBox,
    ) -> bool {
        const TOL: f64 = 1e-6;
        let [(u0, u1), (v0, v1)] = cutter.across;
        let mut before = 0.0;
        for (idx, s) in route.iter().enumerate() {
            let len = seg_len(s);
            if range.contains(&idx) {
                for step in 0..=4 {
                    let along = before + len * (f64::from(step) / 4.0);
                    let Some(m) = carried_along(route, along) else {
                        return false;
                    };
                    let pl = placed(plane, &m);
                    let sn_max = reach_along(pl.origin, pl.x, pl.y, pieces, cutter.at, cutter.n);
                    if sn_max <= TOL {
                        continue;
                    }
                    let sn_min = -reach_along(pl.origin, pl.x, pl.y, pieces, cutter.at, -cutter.n);
                    if sn_min >= cutter.depth - TOL {
                        continue;
                    }
                    let su_max = reach_along(pl.origin, pl.x, pl.y, pieces, cutter.at, cutter.u);
                    let su_min = -reach_along(pl.origin, pl.x, pl.y, pieces, cutter.at, -cutter.u);
                    if su_max <= u0 + TOL || su_min >= u1 - TOL {
                        continue;
                    }
                    let sv_max = reach_along(pl.origin, pl.x, pl.y, pieces, cutter.at, cutter.v);
                    let sv_min = -reach_along(pl.origin, pl.x, pl.y, pieces, cutter.at, -cutter.v);
                    if sv_max > v0 + TOL && sv_min < v1 - TOL {
                        return true;
                    }
                }
            }
            before += len;
        }
        false
    }

    /// The mitres of a sweep that lie so near the plane halving their corner that a cut on it gives
    /// the same volume ([`cad_geom::path_corner::MitreCut::near_plane`]).
    #[derive(Default)]
    struct NearMitres {
        /// Whether the sweep has one.
        seen: bool,
        /// Whether they are cut on the plane.
        flat: bool,
    }

    /// What the mitre of the corner between `runs` (the smooth run into it and the one out of it)
    /// takes from the sweep along the run on `side`, where that mitre is no plane: beside an arc
    /// the two runs' walls meet inside the corner on a parabola, an ellipse or a hyperbola, and
    /// the plane that halves the corner left out what lies between the two (#40574). `section` is
    /// the profile's plane at the corner on that side, `lead` how far the run is carried on past
    /// it, `past` how far the two runs are at their other ends ([`run_leads`]). `None` where the
    /// plane is the mitre, and also where the curved one is not known: beside a free curve (an
    /// ellipse or a spline), for a profile not square to the path or one reaching an arc's centre.
    /// The caller cuts on the plane then ([`mitre_cutter`]), which beside a free curve still leaves
    /// out what lies between the two runs. `near` says what to do with a mitre that near to the
    /// plane that both give the same volume.
    fn curved_mitre_cutter(
        runs: Option<(&[crate::PathSeg], &[crate::PathSeg])>,
        side: CornerSide,
        section: &Plane,
        pieces: &[Piece],
        lead: f64,
        past: [f64; 2],
        near: &mut NearMitres,
    ) -> Result<Option<Brep>> {
        let corner = runs.and_then(|(before, after)| PathCorner::new(before, after)).map(|c| c.carried_on(past));
        let Some(corner) = corner.filter(|c| c.is_square(section, side)) else { return Ok(None) };
        let reach = |d: Vec3| reach_along(section.origin, section.x, section.y, pieces, corner.at(), d);
        let (inward, axis) = (corner.inward(side), corner.axis());
        let reach = SectionReach { inner: reach(inward), outer: reach(-inward), up: reach(axis), down: reach(-axis) };
        let Some(cut) = corner.cut(side, &reach, lead) else { return Ok(None) };
        near.seen |= cut.near_plane;
        if cut.near_plane && near.flat {
            return Ok(None);
        }
        mitre_prism(&cut).map(Some)
    }

    /// The solid a corner's mitre takes away.
    fn mitre_prism(cut: &MitreCut) -> Result<Brep> {
        let outline = cut.outline.segs.iter().map(|s| curve(&cut.plane, s)).collect::<Result<Vec<_>>>()?;
        Brep::extrude(&outline, p(cut.direction), cut.height, 0.0, DraftCorner::default(), true).map_err(|e| failed("mitre", e))
    }

    /// What the corner between `runs` takes from a round tube of `radius` along the run into it and
    /// the one out of it, each carried on by its `lead` along itself ([`PathCorner::round_cut`]).
    /// `past`: how far the two are carried on at their other ends. `None` where that is not known:
    /// the runs then cut each other ([`past_corner`]).
    fn round_cuts(before: &[crate::PathSeg], after: &[crate::PathSeg], radius: f64, leads: [f64; 2], past: [f64; 2]) -> Option<[MitreCut; 2]> {
        let corner = PathCorner::new(before, after)?.carried_on(past);
        let [into, out] = leads;
        Some([corner.round_cut(CornerSide::Before, radius, into)?, corner.round_cut(CornerSide::After, radius, out)?])
    }

    /// Continue a plane cutter on the direct mitre of the outer runs
    /// after the middle offset run disappears. The kernel computes the event and change;
    /// this only sequences the two exact booleans.
    fn adjusted_mitre_cutter(cut: Brep, corner: Option<CollapsedMitre>, side: CornerSide, section: &Plane, pieces: &[Piece]) -> Result<Brep> {
        let Some(corner) = corner.filter(|c| c.is_square(section, side)) else { return Ok(cut) };
        let at = corner.at(side);
        let reach = |d: Vec3| reach_along(section.origin, section.x, section.y, pieces, at, d);
        let (inward, axis) = (corner.inward(side), corner.axis());
        let reach = SectionReach { inner: reach(inward), outer: reach(-inward), up: reach(axis), down: reach(-axis) };
        let Some(change) = corner.adjustment(side, &reach) else { return Ok(cut) };
        let (prism, op) = match change {
            MitreAdjustment::Remove(p) => (p, solidcraft_smlib::BooleanOp::Subtract),
            MitreAdjustment::Add(p) => (p, solidcraft_smlib::BooleanOp::Union),
        };
        let outline = prism.outline.segs.iter().map(|s| curve(&prism.plane, s)).collect::<Result<Vec<_>>>()?;
        let prism = Brep::extrude(&outline, p(prism.direction), prism.height, 0.0, DraftCorner::default(), true)
            .map_err(|e| failed("mitre adjustment", e))?;
        combined(&cut, &prism, op, "mitre adjustment")
    }

    /// Center, axis, and sweep angle of `s` when it is a circular arc, else `None`.
    fn arc_spec(s: &crate::PathSeg) -> Option<(Vec3, Vec3, f64)> {
        match *s {
            crate::PathSeg::Arc { center, axis, angle, .. } => Some((center, axis, angle)),
            _ => None,
        }
    }

    fn combined(a: &Brep, b: &Brep, op: solidcraft_smlib::BooleanOp, what: &str) -> Result<Brep> {
        a.boolean(b, op).map_err(|e| failed(what, e))?.ok_or_else(|| failed(what, "nothing is left"))
    }

    /// `piece` less the mitre `cut` at the path's corner `at`. Where the profile reaches so far to
    /// a side that the mitre takes all of the piece, the refusal says so, and at which corner.
    fn cut_at_corner(piece: &Brep, cut: &Brep, at: Vec3) -> Result<Brep> {
        piece.boolean(cut, solidcraft_smlib::BooleanOp::Subtract).map_err(|e| failed("sweep mitre", e))?.ok_or_else(|| {
            let [x, y, z] = [at.x, at.y, at.z].map(crate::blend::trimmed_mm);
            KernelError::Failed(format!(
                "the profile is too wide for the path at its corner at ({x}, {y}, {z}) mm: \
                 the cut between the two stretches that meet there leaves nothing of one of them. Try a narrower profile"
            ))
        })
    }

    /// The union of the runs' pieces, in a balanced tree ([`union_tree`]) of the plain union.
    fn joined_runs(parts: Vec<Brep>) -> Result<Brep> {
        let held: Vec<(Brep, usize)> = parts.into_iter().map(|b| (b, 1)).collect();
        let joined = union_tree(held, |(a, m), (b, n)| {
            #[cfg(test)]
            UNION_LOAD.with(|l| l.set(l.get() + m + n));
            Ok((combined(&a, &b, solidcraft_smlib::BooleanOp::Union, "sweep corner")?, m + n))
        })?;
        joined.map(|(b, _)| b).ok_or_else(|| KernelError::Invalid("empty path".into()))
    }

    /// How far the profile `pieces` in the affine frame `(origin, x, y)` reaches from `from`
    /// along the unit `d`: exactly for lines and arcs, and at most as far as its control points
    /// for a free-form piece (a Bézier or conic lies within them), so never less than it does.
    fn reach_along(origin: Vec3, x: Vec3, y: Vec3, pieces: &[Piece], from: Vec3, d: Vec3) -> f64 {
        let base = (origin - from).dot(d);
        let d2 = Vec2::new(d.dot(x), d.dot(y));
        let along = |q: Vec2| base + q.x * d2.x + q.y * d2.y;
        pieces
            .iter()
            .map(|p| match p.seg {
                Seg2::Line { a, b } => along(a).max(along(b)),
                Seg2::Arc { center, radius, start, sweep } => {
                    let ends = along(p.seg.start()).max(along(p.seg.end()));
                    let at = d2.y.det_atan2(d2.x);
                    let delta =
                        if sweep >= 0.0 { (at - start).rem_euclid(std::f64::consts::TAU) } else { (start - at).rem_euclid(std::f64::consts::TAU) };
                    match d2.normalized() {
                        Some(u) if delta <= sweep.abs() => ends.max(along(center + u * radius)),
                        _ => ends,
                    }
                }
                Seg2::Cubic { p0, p1, p2, p3 } => [p0, p1, p2, p3].into_iter().map(along).fold(f64::MIN, f64::max),
                Seg2::Conic { a, apex, b, .. } => [a, apex, b].into_iter().map(along).fold(f64::MIN, f64::max),
                Seg2::Bezier { n, ref p } => p.iter().take(usize::from(n) + 1).copied().map(along).fold(f64::MIN, f64::max),
            })
            .fold(f64::MIN, f64::max)
    }

    #[derive(Clone, Copy)]
    enum AxisReach {
        Touch,
        Cross,
    }

    /// Which segments of `route` are bends the profile on `plane`, carried along the route turning
    /// with it, reaches past the centre of: arcs whose axis the section crosses. SMLib sweeps an
    /// arc as a turn about its axis, and a section across that axis makes a body that passes
    /// through itself; a section that only touches the axis (a tube as wide as its bend) it sweeps
    /// whole. The section's place at each arc is exact past lines and arcs ([`carried_along`]);
    /// past another curve it is unknown, and an arc there counts as reached when the profile
    /// reaches further than its radius from the route's start in any direction. Axis contact
    /// alone must be proved in the carried frame before switching a spline route to arcs.
    fn bends_reached(plane: &Plane, pieces: &[Piece], route: &[crate::PathSeg], comparison: AxisReach) -> Vec<bool> {
        let start = route.first().map(crate::PathSeg::start).unwrap_or(plane.origin);
        let reach = pieces
            .iter()
            .flat_map(|x| (0..=8).map(move |i| x.seg.point_at(f64::from(i) / 8.0)))
            .map(|q| plane.to_world(q).dist(start))
            .fold(0.0f64, f64::max);
        let mut along = 0.0;
        route
            .iter()
            .map(|s| {
                let reached = match *s {
                    crate::PathSeg::Arc { a, center, .. } => {
                        let radius = a.dist(center);
                        let tol = 1e-9 * (1.0 + radius);
                        let reached = |reach| match comparison {
                            AxisReach::Touch => reach >= radius - tol,
                            AxisReach::Cross => reach > radius + tol,
                        };
                        match ((center - a).normalized(), carried_along(route, along)) {
                            (Some(u), Some(m)) => {
                                let pl = placed(plane, &m);
                                reached(reach_along(pl.origin, pl.x, pl.y, pieces, a, u))
                            }
                            // An unknown frame cannot prove axis contact. Keep the original
                            // route; main's crossing test remains conservative.
                            _ => matches!(comparison, AxisReach::Cross) && reached(reach),
                        }
                    }
                    _ => false,
                };
                along += seg_len(s);
                reached
            })
            .collect()
    }

    /// The pieces of the profile on `plane` on each side of the line through `center` square to
    /// the unit `toward` in the plane: first the side away from `toward`, then the side it points
    /// to; either may be empty. Each piece keeps the profile segments it is a part of; a piece
    /// along the line is no profile segment's.
    fn halves_across(plane: &Plane, pieces: &[Piece], center: Vec3, toward: Vec3) -> Result<[Vec<Piece>; 2]> {
        let bad = || KernelError::Invalid("the profile does not close".into());
        // The profile's loops, outer first, as it was split into pieces loop after loop.
        let mut loops: Vec<Loop2> = Vec::new();
        let mut open: Vec<Seg2> = Vec::new();
        for x in pieces {
            open.push(x.seg);
            if let Some(first) = open.first()
                && x.seg.end().dist(first.start()) <= 1e-9 * (1.0 + first.start().len())
            {
                loops.push(Loop2 { segs: std::mem::take(&mut open) });
            }
        }
        if !open.is_empty() || loops.is_empty() {
            return Err(bad());
        }
        let mut loops = loops.into_iter();
        let outer = loops.next().ok_or_else(bad)?;
        let region = Region2 { outer, holes: loops.collect() };
        // How far the profile reaches from the plane's origin, whole segments not only their
        // starts: an arc's circle, a curve's control points (it lies in their hull).
        let size = pieces
            .iter()
            .map(|x| match x.seg {
                Seg2::Line { a, b } => a.len().max(b.len()),
                Seg2::Arc { center, radius, .. } => center.len() + radius.abs(),
                Seg2::Cubic { p0, p1, p2, p3 } => [p0, p1, p2, p3].into_iter().map(Vec2::len).fold(0.0, f64::max),
                Seg2::Conic { a, apex, b, .. } => [a, apex, b].into_iter().map(Vec2::len).fold(0.0, f64::max),
                Seg2::Bezier { n, ref p } => p.iter().take(usize::from(n) + 1).map(|q| q.len()).fold(0.0, f64::max),
            })
            .filter(|s| s.is_finite())
            .fold(1.0, f64::max);
        let c = plane.to_local(center);
        let u = Vec2::new(toward.dot(plane.x), toward.dot(plane.y)).normalized().ok_or_else(|| KernelError::Invalid("bend axis".into()))?;
        let v = Vec2::new(-u.y, u.x);
        let far = 4.0 * (size + c.len()) + 1.0;
        let mut out: [Vec<Piece>; 2] = [Vec::new(), Vec::new()];
        for (side, sign) in out.iter_mut().zip([-1.0, 1.0]) {
            let w = u * (sign * far);
            let mut corners = [c + v * far, c - v * far, c - v * far + w, c + v * far + w];
            let mut half = Loop2::polygon(&corners);
            if half.signed_area() < 0.0 {
                corners.reverse();
                half = Loop2::polygon(&corners);
            }
            let cut = crate::prism::planar_regions_boolean(
                std::slice::from_ref(&region),
                &[Region2 { outer: half, holes: Vec::new() }],
                crate::BoolOp::Intersect,
                1e-7,
            )?;
            for seg in cut.iter().flat_map(|r| r.loops()).flat_map(|l| l.segs.iter().copied()) {
                let mid = seg.point_at(0.5);
                let from = pieces
                    .iter()
                    .map(|x| (x, x.seg.point_at(x.seg.closest_param(mid)).dist(mid)))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .filter(|(_, d)| *d <= 1e-6 * size);
                side.push(match from {
                    Some((x, _)) => Piece { seg, numbers: x.numbers.clone(), drawn: x.drawn, joins_previous: false },
                    None => Piece { seg, numbers: Vec::new(), drawn: seg, joins_previous: false },
                });
            }
        }
        Ok(out)
    }

    /// One end mitre applied to a smooth run's corner stretch before the run's parts join.
    #[derive(Clone, Copy)]
    struct RunMitre<'a> {
        mitre: CornerMitre,
        /// Unit tangent pointing into the cut lead (`-t0` at entry, `+t1` at exit).
        dir: Vec3,
        /// Outward normal of the half-space to remove (`-m.normal` at entry, `+m.normal` at exit).
        cut_normal: Vec3,
        /// Straight lead length added along `dir`.
        lead: f64,
        /// Adjacent arc specification when the corner segment is an arc.
        adjacent_arc: Option<(Vec3, Vec3, f64)>,
        /// The runs into and out of the corner, this one among them, and which of the two it is.
        runs: Option<(&'a [crate::PathSeg], &'a [crate::PathSeg])>,
        side: CornerSide,
        /// The run past the corner, where the profile outruns it and its neighbours meet.
        lost: Option<CollapsedMitre>,
        /// How far the two runs are carried on past their other ends ([`run_leads`]).
        past: [f64; 2],
        /// Route index separating the corner stretch from the rest of the run: exclusive end for
        /// entry (`0..split`), inclusive start for exit (`split..route.len()`).
        split: usize,
        /// Route index of the run's first (entry) or last (exit) path segment, excluding leads.
        corner_seg: usize,
    }

    /// Entry and exit mitres for one smooth run in [`swept_run`].
    #[derive(Clone, Copy, Default)]
    struct RunMitres<'a> {
        entry: Option<RunMitre<'a>>,
        exit: Option<RunMitre<'a>>,
    }

    /// `piece` cut back at the corner of `m`, where the profile stands on `corner_pose`: on the
    /// curved mitre beside an arc ([`curved_mitre_cutter`]), else on the plane halving the corner.
    fn apply_run_mitre(piece: &Brep, corner_pose: &Plane, pieces: &[Piece], m: RunMitre, near: &mut NearMitres) -> Result<Brep> {
        let cut = match curved_mitre_cutter(m.runs, m.side, corner_pose, pieces, m.lead, m.past, near)? {
            Some(cut) => cut,
            None => mitre_cutter_solid(&run_mitre_box(corner_pose, pieces, m))?,
        };
        let cut = adjusted_mitre_cutter(cut, m.lost, m.side, corner_pose, pieces)?;
        cut_at_corner(piece, &cut, m.mitre.at)
    }

    /// The box of [`mitre_cutter`] at the corner of `m`, where the profile stands on `corner_pose`.
    fn run_mitre_box(corner_pose: &Plane, pieces: &[Piece], m: RunMitre) -> MitreBox {
        mitre_cutter(corner_pose.origin, corner_pose.x, corner_pose.y, pieces, m.mitre.at, m.dir, m.cut_normal, m.mitre.axis, m.lead, m.adjacent_arc)
    }

    /// [`swept_run`] with the bends the profile's side only touches the centre of taken as arcs too,
    /// where the route gives them as circular splines; the route as given when that does not build.
    fn swept_reached(
        plane: &Plane,
        pieces: &[Piece],
        route: &[crate::PathSeg],
        translate: bool,
        mitres: RunMitres,
        near: &mut NearMitres,
    ) -> Result<(Brep, [Affine; 3])> {
        // Keep the original spline pieces unless the profile reaches a circular
        // bend's axis. Recognising every path changes seams and saved face names.
        let circular: Vec<_> = route.iter().map(|s| crate::point_path::circular_bend(s).unwrap_or(*s)).collect();
        let touches = if translate { Vec::new() } else { bends_reached(plane, pieces, &circular, AxisReach::Touch) };
        if touches.iter().any(|r| *r) {
            match swept_run(plane, pieces, &circular, translate, mitres, near) {
                Err(KernelError::Stopped(reason)) => return Err(KernelError::Stopped(reason)),
                Err(_) => {} // Every route main could build still gets its original attempt.
                result => return result,
            }
        }
        swept_run(plane, pieces, route, translate, mitres, near)
    }

    /// A long offset away from the axis must not select the recognised circle, even
    /// after a straight spline, where the carried frame is unknown.
    #[test]
    fn sweep_profile_far_from_axis_after_line_keeps_main_route() {
        use solidcore_record::brep::Curve as RecordCurve;
        let w = cad_geom::det::sqrt(0.5);
        let bend = crate::point_path::curve_path(
            &RecordCurve::RationalSpline {
                knots: vec![0., 0., 0., 1., 1., 1.],
                homogeneous: vec![[1., 0., 0., 1.], [w, w, 0., w], [0., 1., 0., 1.]],
            },
            [0., 1.],
        )
        .unwrap();
        let a = Vec3::new(1., -5., 0.);
        let b = Vec3::new(1., 0., 0.);
        let spline_line = crate::point_path::curve_path(
            &RecordCurve::Spline { knots: vec![0., 0., 0., 1., 1., 1.], points: vec![[1., -5., 0.], [1., -2.5, 0.], [1., 0., 0.]] },
            [0., 1.],
        )
        .unwrap();
        let plane = Plane::new(a, Vec3::new(1., 0., 0.), Vec3::new(0., 0., 1.)).unwrap();
        let profile = Loop2::polygon(&[Vec2::new(2., 0.), Vec2::new(3., 0.), Vec2::new(3., 1.), Vec2::new(2., 1.)]);
        let pieces: Vec<_> = profile.segs.iter().map(|s| Piece { seg: *s, numbers: Vec::new(), drawn: *s, joins_previous: false }).collect();
        for lead in [vec![crate::PathSeg::Line { a, b }], spline_line] {
            let mut route = lead;
            route.extend_from_slice(&bend);
            let circular: Vec<_> = route.iter().map(|s| crate::point_path::circular_bend(s).unwrap_or(*s)).collect();
            assert!(!bends_reached(&plane, &pieces, &circular, AxisReach::Touch).iter().any(|r| *r));
            let (main, _) = swept_run(&plane, &pieces, &route, false, RunMitres::default(), &mut NearMitres::default()).unwrap();
            let (now, _) = swept_reached(&plane, &pieces, &route, false, RunMitres::default(), &mut NearMitres::default()).unwrap();
            assert_eq!(main.counts().unwrap(), now.counts().unwrap());
            let volume = main.volume(1e-9).unwrap();
            assert!((now.volume(1e-9).unwrap() - volume).abs() < 1e-7);
            // Equal volumes alone would miss material moving to the other side of the axis.
            let shared = combined(&main, &now, solidcraft_smlib::BooleanOp::Intersect, "same sweep").unwrap();
            assert!((shared.volume(1e-9).unwrap() - volume).abs() < 1e-7);
        }
    }

    /// [`swept`] turning with `route`, made whole where the profile reaches past the centre of a
    /// bend ([`bends_reached`]): there the route is swept in parts and the parts joined. Each
    /// stretch between such bends is swept as one; at each such bend the profile is cut along the
    /// bend's axis and each side turned about the axis on its own, which SMLib takes, the
    /// sides wrapping round the axis from opposite ends. A side touches the axis only along a
    /// line, so the sides join the stretch before them first (whose end is the whole profile),
    /// then the stretches join one another. The sweep along a closed path whose sides meet comes
    /// out filled. Moved only (`translate`), the profile never turns about a bend.
    ///
    /// Optional entry and exit mitres (`mitres`) are cut from their own corner stretches before
    /// the run's stretches join, splitting an unreached smooth run only when the mitre box
    /// overlaps non-corner segments (#40044).
    fn swept_run(
        plane: &Plane,
        pieces: &[Piece],
        route: &[crate::PathSeg],
        translate: bool,
        mitres: RunMitres,
        near: &mut NearMitres,
    ) -> Result<(Brep, [Affine; 3])> {
        let reached = if translate { Vec::new() } else { bends_reached(plane, pieces, route, AxisReach::Cross) };
        let route_len: f64 = route.iter().map(seg_len).sum();
        let entry_split = mitres.entry.and_then(|m| {
            let s = m.split;
            if !(s > 0 && s < route.len()) {
                return None;
            }
            let entry_pose = moved_plane(plane, m.dir * -m.lead);
            let cutter = run_mitre_box(&entry_pose, pieces, m);
            segments_overlap_mitre_box(plane, pieces, route, s..route.len(), &cutter).then_some(s)
        });
        let exit_split = mitres.exit.and_then(|m| {
            let s = m.split;
            if !(s > 0 && s < route.len()) {
                return None;
            }
            let end_affine = carried_along(route, route_len)?;
            let exit_pose = moved_plane(&placed(plane, &end_affine), m.dir * -m.lead);
            let cutter = run_mitre_box(&exit_pose, pieces, m);
            segments_overlap_mitre_box(plane, pieces, route, 0..s, &cutter).then_some(s)
        });
        if !reached.iter().any(|r| *r) && entry_split.is_none() && exit_split.is_none() {
            let (mut brep, motions) = swept(plane, pieces, route, translate)?;
            if let Some(m) = mitres.entry {
                let entry_pose = moved_plane(plane, m.dir * -m.lead);
                brep = apply_run_mitre(&brep, &entry_pose, pieces, m, near)?;
            }
            if let Some(m) = mitres.exit {
                let exit_pose = moved_plane(&placed(plane, &motions[2]), m.dir * -m.lead);
                brep = apply_run_mitre(&brep, &exit_pose, pieces, m, near)?;
            }
            return Ok((brep, motions));
        }
        let entry_on_bend = mitres.entry.is_some_and(|m| reached.get(m.corner_seg).copied().unwrap_or(false));
        let exit_on_bend = mitres.exit.is_some_and(|m| reached.get(m.corner_seg).copied().unwrap_or(false));
        // A run of one such bend between two corners has no parts to tell apart: both mitres cut it
        // whole. (Cut on its own, the lead before the bend would be gone, and the bend uncut there.)
        let one_bend = match (mitres.entry, mitres.exit) {
            (Some(entry), Some(exit)) => entry_on_bend && exit_on_bend && entry.corner_seg == exit.corner_seg,
            _ => false,
        };
        let mut pose = *plane;
        let mut total = IDENTITY;
        // The motion half way along the first stretch, else half way round the first bend.
        let (mut middle, mut bend_middle) = (None, None);
        // Each stretch, then the sides of the bends after it; the sides of bends before the first.
        // Each part ranked: 0 a stretch, 1 a bend's side nearer the path, 2 its other side.
        let mut groups: Vec<Vec<(u8, Brep)>> = Vec::new();
        let mut lead: Vec<(u8, Brep)> = Vec::new();
        let mut exit_bend_sides: Vec<(u8, Brep)> = Vec::new();
        let mut i = 0;
        while let Some(seg) = route.get(i) {
            if reached.get(i).copied().unwrap_or(false) {
                let crate::PathSeg::Arc { a, center, axis, angle } = *seg else { return Err(KernelError::Internal("a bend is not an arc".into())) };
                let k = axis.normalized().ok_or_else(|| KernelError::Invalid("path arc axis".into()))?;
                let toward = (center - a).normalized().ok_or_else(|| KernelError::Invalid("path arc radius".into()))?;
                let (k_turn, turn) = if angle < 0.0 { (-k, -angle) } else { (k, angle) };
                let mut sides = Vec::with_capacity(2);
                for (rank, side) in (1u8..).zip(halves_across(&pose, pieces, center, toward)?) {
                    if !side.is_empty() {
                        let c = curves(&pose, &side)?;
                        let turned =
                            Brep::revolve(&c, p(center), p(k_turn), turn.min(std::f64::consts::TAU), true).map_err(|e| failed("sweep", e))?;
                        sides.push((rank, turned));
                    }
                }
                if exit_on_bend && !one_bend && mitres.exit.is_some_and(|m| m.corner_seg == i && i + 1 < route.len()) {
                    exit_bend_sides.extend(sides);
                } else {
                    match groups.last_mut() {
                        Some(g) => g.extend(sides),
                        None => lead.extend(sides),
                    }
                }
                bend_middle.get_or_insert_with(|| affine_after(&affine_turned(center, k, angle * 0.5), &total));
                pose = turned_plane(&pose, center, k, angle);
                total = affine_after(&affine_turned(center, k, angle), &total);
                i += 1;
            } else {
                let mut j = i + reached.iter().skip(i).take_while(|r| !**r).count();
                if let Some(s) = entry_split
                    && i < s
                    && s < j
                {
                    j = s;
                }
                if let Some(s) = exit_split
                    && i < s
                    && s < j
                {
                    j = s;
                }
                let stretch = route.get(i..j).ok_or_else(|| KernelError::Internal("path stretch".into()))?;
                let (mut brep, [_, mid, last]) = swept(&pose, pieces, stretch, false)?;
                let next_pose = placed(&pose, &last);
                if i == 0
                    && !entry_on_bend
                    && let Some(m) = mitres.entry
                {
                    let entry_pose = moved_plane(&pose, m.dir * -m.lead);
                    brep = apply_run_mitre(&brep, &entry_pose, pieces, m, near)?;
                }
                if j == route.len()
                    && !exit_on_bend
                    && let Some(m) = mitres.exit
                {
                    let exit_pose = moved_plane(&next_pose, m.dir * -m.lead);
                    brep = apply_run_mitre(&brep, &exit_pose, pieces, m, near)?;
                }
                middle.get_or_insert_with(|| affine_after(&mid, &total));
                let mut group = vec![(0, brep)];
                if j == route.len() && !exit_bend_sides.is_empty() {
                    group.append(&mut exit_bend_sides);
                }
                groups.push(group);
                pose = next_pose;
                total = affine_after(&last, &total);
                i = j;
            }
        }
        // Sides of bends the route starts with join the stretch they meet: the last, round a
        // closed route, else the first.
        let closed = mitres.entry.is_none()
            && mitres.exit.is_none()
            && match (route.first(), route.last()) {
                (Some(f), Some(l)) => l.end().dist(f.start()) <= 1e-6,
                _ => false,
            };
        match (closed, groups.last_mut()) {
            (true, Some(g)) => g.append(&mut lead),
            _ => match groups.first_mut() {
                Some(g) => g.append(&mut lead),
                None => groups.push(lead),
            },
        }
        // In each group the stretch first, then the sides nearer the path, then the others: each
        // part joins what it meets face to face (the sides of one bend meet only along its axis).
        let mut joined = Vec::with_capacity(groups.len());
        for mut group in groups {
            group.sort_by_key(|(rank, _)| *rank);
            let mut it = group.into_iter().map(|(_, b)| b);
            let Some(mut acc) = it.next() else { continue };
            for b in it {
                acc = combined(&acc, &b, solidcraft_smlib::BooleanOp::Union, "sweep bend")?;
            }
            joined.push(acc);
        }
        if entry_on_bend
            && !one_bend
            && let Some(m) = mitres.entry
            && let Some(first) = joined.first_mut()
        {
            let entry_pose = moved_plane(plane, m.dir * -m.lead);
            *first = apply_run_mitre(first, &entry_pose, pieces, m, near)?;
        }
        if exit_on_bend
            && !one_bend
            && let Some(m) = mitres.exit
            && let Some(last) = joined.last_mut()
        {
            let exit_pose = moved_plane(&pose, m.dir * -m.lead);
            *last = apply_run_mitre(last, &exit_pose, pieces, m, near)?;
        }
        let mut brep = joined_runs(joined)?;
        if one_bend && let (Some(entry), Some(exit)) = (mitres.entry, mitres.exit) {
            let entry_pose = moved_plane(plane, entry.dir * -entry.lead);
            brep = apply_run_mitre(&brep, &entry_pose, pieces, entry, near)?;
            let exit_pose = moved_plane(&pose, exit.dir * -exit.lead);
            brep = apply_run_mitre(&brep, &exit_pose, pieces, exit, near)?;
        }
        let middle = middle.or(bend_middle).unwrap_or(IDENTITY);
        Ok((brep, [IDENTITY, middle, total]))
    }

    /// [`swept_reached`] of a route that may end back to back on its own start: a route that comes
    /// back onto the plane it left, heading the way it set out, less than the profile's width
    /// from where it started. Swept in one piece its two caps lie in one plane, facing opposite
    /// ways, and over the area they share the solid goes on through both: two faces that bound
    /// nothing, on which the next boolean finds two edges of the body at one place (and which a
    /// path of more segments does not even stitch). Whether the ends stand so is the kernel's
    /// answer ([`solidcore_ops::sweep::ends_back_to_back`]) from the profile and the motion to
    /// the route's end: the route's own where it gives one ([`carried_along`], along lines and
    /// arcs), else the one the sweep in one piece reports. Where they do, or the kernel leaves
    /// it undecided, the route is swept in two stretches, cut at the joint in its middle, and
    /// the stretches are joined: the union drops what the caps share, with the section the
    /// stretches meet in. A closed route has no caps, and a route of one segment no joint: both
    /// are swept as they are, and so is a profile only moved along the route (`translate`), which
    /// never comes back onto its plane (a smooth route that did would run along the plane
    /// somewhere between, which [`crate::sweep_path::crossing_check`] refuses).
    fn swept_open(plane: &Plane, pieces: &[Piece], route: &[crate::PathSeg], translate: bool) -> Result<(Brep, [Affine; 3])> {
        let closed = match (route.first(), route.last()) {
            (Some(f), Some(l)) => l.end().dist(f.start()) <= 1e-6,
            _ => false,
        };
        let (head, tail) = route.split_at_checked(route.len() / 2).unwrap_or((route, &[]));
        if translate || closed || head.is_empty() || tail.is_empty() {
            return swept_reached(plane, pieces, route, translate, RunMitres::default(), &mut NearMitres::default());
        }
        let section: Vec<Seg2> = pieces.iter().map(|x| x.seg).collect();
        let apart = |to_end: &Affine| {
            solidcore_ops::sweep::ends_back_to_back(&section, plane, &placed(plane, to_end))
                .map(|shared| shared == Some(false))
                .map_err(|e| KernelError::Failed(format!("sweep: {e}")))
        };
        match carried_along(route, route.iter().map(seg_len).sum()) {
            Some(to_end) if apart(&to_end)? => {
                return swept_reached(plane, pieces, route, translate, RunMitres::default(), &mut NearMitres::default());
            }
            Some(_) => {}
            None => {
                let whole = swept_reached(plane, pieces, route, translate, RunMitres::default(), &mut NearMitres::default())?;
                let [_, _, to_end] = whole.1;
                if apart(&to_end)? {
                    return Ok(whole);
                }
            }
        }
        let (first, [_, middle, to_joint]) = swept_open(plane, pieces, head, translate)?;
        let (second, [_, _, onward]) = swept_open(&placed(plane, &to_joint), pieces, tail, translate)?;
        let joined = combined(&first, &second, solidcraft_smlib::BooleanOp::Union, "sweep ends")?;
        Ok((joined, [IDENTITY, middle, affine_after(&onward, &to_joint)]))
    }

    /// [`cornered`], made twice where it has to be.
    ///
    /// Two arcs can have a mitre so near the plane that a boolean fails on it. A sweep that failed,
    /// or that SMLib's check refuses, is made once more with those of its mitres cut on the plane,
    /// which gives the same volume ([`NearMitres`]); any other failure stays. A sweep with such a
    /// mitre is checked here where the check is otherwise left to the feature's end, which then
    /// takes this verdict.
    fn mitred(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], runs: &[std::ops::Range<usize>], translate: bool) -> Result<Body> {
        let mut near = NearMitres::default();
        let made = cornered(plane, pieces, path, runs, translate, &mut near);
        let retry = near.seen
            && match &made {
                Ok(body) => {
                    crate::validation::step() == crate::validation::Step::Defer
                        && matches!(crate::validation::check_imported("SMLib sweep", body)?, crate::validation::DecodedCheck::Refused(_))
                }
                Err(e) => matches!(e, KernelError::Wrapper { .. } | KernelError::Failed(_)),
            };
        if !retry {
            return made;
        }
        near.flat = true;
        match cornered(plane, pieces, path, runs, translate, &mut near) {
            Err(e) if !matches!(e, KernelError::Stopped(_)) => made,
            flat => flat,
        }
    }

    /// How far each of `runs` is carried straight on past its two ends to reach the mitres there,
    /// 0 where the path ends (`closing`: the path's start direction where it closes at a corner).
    /// Past a free curve, where the section's place is not known here, it is rather more than that.
    fn run_leads(
        plane: &Plane,
        pieces: &[Piece],
        path: &[crate::PathSeg],
        runs: &[std::ops::Range<usize>],
        closing: Option<Vec3>,
        bound: impl Fn(f64, bool) -> f64,
    ) -> Result<Vec<[f64; 2]>> {
        let lead = |pose: Option<Plane>, m: CornerMitre, ahead: bool| match pose {
            Some(at) => corner_mitre_lead(at.origin, at.x, at.y, pieces, m, ahead),
            None => bound(m.turn, ahead),
        };
        let ways = |s: Option<&crate::PathSeg>| {
            s.and_then(crate::PathSeg::tangents).ok_or_else(|| KernelError::Invalid("a path segment has no direction".into()))
        };
        let mut pose = Some(*plane);
        let mut entry = match (closing, path.last()) {
            (Some(t), Some(last)) => Some(mitre_of(seg_ends(last)?.1, ways(Some(last))?.1, t)?),
            _ => None,
        };
        let mut leads = Vec::with_capacity(runs.len());
        for (i, run) in runs.iter().enumerate() {
            let segs = path.get(run.clone()).unwrap_or_default();
            let last = segs.last().ok_or_else(|| KernelError::Invalid("path run".into()))?;
            let next = match runs.get(i + 1) {
                Some(r) => Some(ways(path.get(r.start))?.0),
                None => closing,
            };
            let exit = next.map(|t| mitre_of(seg_ends(last)?.1, ways(Some(last))?.1, t)).transpose()?;
            let at_end = pose.and_then(|at| Some(placed(&at, &carried_along(segs, segs.iter().map(seg_len).sum())?)));
            leads.push([entry.map_or(0.0, |m| lead(pose, m, false)), exit.map_or(0.0, |m| lead(at_end, m, true))]);
            pose = at_end.zip(exit).map(|(at, m)| turned_plane(&at, m.at, m.axis, m.turn));
            entry = exit;
        }
        Ok(leads)
    }

    /// A sweep along a path with corners: each smooth run of it swept on its own, and the runs
    /// joined at each corner. Turning with the path, the profile turns at a corner about the
    /// line square to both directions, and the runs meet in a mitre: each run is swept on
    /// straight past the corner (along its direction there) and cut back to the plane that halves
    /// the corner, where the next run, cut back the same way, meets it face to face. Inside a
    /// corner beside an arc that plane is no mitre: there both runs are cut back to where they are
    /// equally far from the path's two sides ([`curved_mitre_cutter`]). Only moving
    /// along the path, the profile is the same at the corner in both runs, which meet there.
    ///
    /// History: the start cap is the face in the profile's plane, the end cap the face in its
    /// plane at the path's end; each wall comes from the profile segment it is swept from, found
    /// on the first run's start or half-way along each run.
    ///
    /// A round tube's corner beside an arc ([`round_on_path`]) is the exception: both runs carry
    /// on along themselves, an arc as an arc, and each loses what of it stands past the corner
    /// outside the other, so they meet where their walls do and no straight stub is left on the
    /// arc. Where that will not do ([`curved_round`]), the corner is mitred by the plane as above.
    ///
    /// The mitres near the plane are cut as `near` says.
    fn cornered(
        plane: &Plane,
        pieces: &[Piece],
        path: &[crate::PathSeg],
        runs: &[std::ops::Range<usize>],
        translate: bool,
        near: &mut NearMitres,
    ) -> Result<Body> {
        if !translate
            && !near.flat
            && path.iter().any(|s| arc_spec(s).is_some())
            && round_on_path(plane, pieces, path)
            && let Some(body) = curved_round(plane, &seam_inside(plane, pieces, path, runs), path, runs)?
        {
            return Ok(body);
        }
        cornered_near(plane, pieces, path, runs, translate, false, near)
    }

    /// A round tube's sweep with its corners beside arcs cut by the runs themselves, or `None`
    /// where the plane mitre is to be used instead: the kernel cannot cut them so, the body fails
    /// its check, it has other faces than one wall for each path segment and piece of the circle
    /// (and two caps on an open path), as a very thin tube or a slight corner leaves slivers. A stop
    /// is passed on.
    fn curved_round(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], runs: &[std::ops::Range<usize>]) -> Result<Option<Body>> {
        let unless_stopped = |e: KernelError| match e {
            KernelError::Stopped(_) => Err(e),
            _ => Ok(None),
        };
        let body = match cornered_by(plane, pieces, path, runs, false, true) {
            Ok(body) => body,
            Err(e) => return unless_stopped(e),
        };
        let (Some(start), Some(end)) = (path.first().map(crate::PathSeg::start), path.last()) else { return Ok(None) };
        let closed = end.end().dist(start) <= 1e-6;
        if body.record().faces.len() != path.len() * pieces.len() + if closed { 0 } else { 2 } {
            return Ok(None);
        }
        // (a copy of its own, so that the check can be stopped)
        let checked = body
            .smlib()
            .and_then(|b| b.try_clone().and_then(|own| own.check_owned(solidcraft_smlib::CheckLevel::All)).map_err(|e| failed("sweep corner", e)));
        match checked {
            Ok(report) => Ok(report.is_valid().then_some(body)),
            Err(e) => unless_stopped(e),
        }
    }

    /// A circle's profile with its seam turned to the inside of the path's first corner, where the
    /// walls meet in a curve the kernel can offset: a seam on the outside crosses it where they
    /// part, and the tube could not be shelled. A circle drawn in several pieces, and a first
    /// corner between two lines, keep their seams.
    fn seam_inside(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], runs: &[std::ops::Range<usize>]) -> Vec<Piece> {
        let mut turned = pieces.to_vec();
        let turn = || {
            let [piece] = pieces else { return None };
            let Seg2::Arc { center, radius, sweep, .. } = piece.seg else { return None };
            let (first, next) = (runs.first()?, runs.get(1)?);
            let (into, out) = (path.get(first.end.checked_sub(1)?)?, path.get(next.start)?);
            if arc_spec(into).is_none() && arc_spec(out).is_none() {
                return None;
            }
            let inward = out.tangents()?.0 - into.tangents()?.1;
            let before = path.get(first.clone())?;
            // That direction carried back along the run to the profile, the way the sweep turns it.
            let back: Vec<crate::PathSeg> = before.iter().rev().map(crate::PathSeg::reversed).collect();
            let carried = carried_along(&back, back.iter().map(seg_len).sum())?;
            let corner = seg_ends(into).ok()?.1;
            let across = apply(&carried, corner + inward) - apply(&carried, corner);
            Some(Seg2::Arc { center, radius, start: plane.dir_to_local(across).angle(), sweep })
        };
        if let (Some(seg), Some(piece)) = (turn(), turned.first_mut()) {
            piece.seg = seg;
        }
        turned
    }

    /// Whether the profile is one circle square to the path where it starts, centred on it.
    fn round_on_path(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg]) -> bool {
        let (Some(start), Some((t0, _))) = (path.first().map(crate::PathSeg::start), path.first().and_then(crate::PathSeg::tangents)) else {
            return false;
        };
        let Some(Seg2::Arc { center, radius, .. }) = pieces.first().map(|x| x.seg) else { return false };
        let tol = 1e-6 * (1.0 + radius);
        let turn: f64 = pieces
            .iter()
            .map(|x| match x.seg {
                Seg2::Arc { center: c, radius: r, sweep, .. } if c.dist(center) <= tol && (r - radius).abs() <= tol => sweep,
                _ => f64::NAN,
            })
            .sum();
        (turn.abs() - std::f64::consts::TAU).abs() <= 1e-6
            && plane.to_world(center).dist(start) <= tol
            && plane.normal().dist(t0).min(plane.normal().dist(-t0)) <= 1e-6
    }

    /// What of `a` stands past the corner `at` (towards `past`) outside `b`: the lumps of `a`
    /// less `b` that lie there, whole within `near` of the corner.
    fn past_corner(a: &Brep, b: &Brep, at: Vec3, past: Vec3, near: f64) -> Result<Vec<Brep>> {
        let rest = combined(a, b, solidcraft_smlib::BooleanOp::Subtract, "sweep corner")?;
        let lumps = crate::native::body_from_smlib(&rest)?.lumps()?;
        let mut tips = Vec::new();
        for lump in &lumps {
            let bounds = lump.exact_bounds()?;
            let centre = (bounds.min + bounds.max) * 0.5;
            if crate::PathSeg::beyond_corner(centre, at, past, near) && bounds.min.dist(at).max(bounds.max.dist(at)) <= near {
                tips.push(crate::native::smlib_body(lump)?);
            }
        }
        if tips.is_empty() || tips.len() == lumps.len() {
            return Err(failed("sweep corner", "the runs do not part at the corner"));
        }
        Ok(tips)
    }

    /// `length` more of `s` from its end `b`, carrying on as it does there (`t`).
    fn carried_on(s: &crate::PathSeg, b: Vec3, t: Vec3, length: f64) -> crate::PathSeg {
        match *s {
            crate::PathSeg::Arc { a, center, axis, angle } => {
                let turn = angle.signum() * length / a.dist(center);
                crate::PathSeg::Arc { a: b, center, axis, angle: turn }
            }
            _ => crate::PathSeg::Line { a: b, b: b + t * length },
        }
    }

    /// `length` of `s` before its start `a0`, running into it (`t`): the reversed segment
    /// carried on, and turned round again.
    fn led_in(s: &crate::PathSeg, a0: Vec3, t: Vec3, length: f64) -> crate::PathSeg {
        carried_on(&s.reversed(), a0, -t, length).reversed()
    }

    /// The line, or the turn about one axis, that `a` and then `b` run as one.
    fn joined_segs(a: &crate::PathSeg, b: &crate::PathSeg) -> crate::PathSeg {
        match (*a, *b) {
            (crate::PathSeg::Arc { a, center, axis, angle }, crate::PathSeg::Arc { angle: more, .. }) => {
                crate::PathSeg::Arc { a, center, axis, angle: angle + more }
            }
            (crate::PathSeg::Line { a, .. }, crate::PathSeg::Line { b, .. }) => crate::PathSeg::Line { a, b },
            _ => *b,
        }
    }

    /// [`cornered`]; `curved` cuts each corner beside an arc by the runs themselves.
    fn cornered_by(
        plane: &Plane,
        pieces: &[Piece],
        path: &[crate::PathSeg],
        runs: &[std::ops::Range<usize>],
        translate: bool,
        curved: bool,
    ) -> Result<Body> {
        cornered_near(plane, pieces, path, runs, translate, curved, &mut NearMitres::default())
    }

    /// [`cornered_by`], the mitres near the plane cut as `near` says.
    fn cornered_near(
        plane: &Plane,
        pieces: &[Piece],
        path: &[crate::PathSeg],
        runs: &[std::ops::Range<usize>],
        translate: bool,
        curved: bool,
        near: &mut NearMitres,
    ) -> Result<Body> {
        let start = path.first().map(seg_ends).transpose()?.map(|(a, _)| a).ok_or_else(|| KernelError::Invalid("empty path".into()))?;
        // How far the profile reaches from the path.
        let reach = pieces
            .iter()
            .flat_map(|x| (0..=8).map(move |i| x.seg.point_at(f64::from(i) / 8.0)))
            .map(|q| plane.to_world(q).dist(start))
            .fold(0.0f64, f64::max);
        let tangent = |s: Option<&crate::PathSeg>| {
            s.and_then(crate::PathSeg::tangents).ok_or_else(|| KernelError::Invalid("a path segment has no direction".into()))
        };
        let (first_t, _) = tangent(path.first())?;
        let offsets = section_offsets(plane, pieces, start, first_t, 1.0);
        let (_, last_t) = tangent(path.last())?;
        let end = path.last().map(seg_ends).transpose()?.map(|(_, b)| b).ok_or_else(|| KernelError::Invalid("empty path".into()))?;
        // A closed path ends where it starts, with no caps; at a corner there the last run and the
        // first meet in a mitre too.
        let closed = end.dist(start) <= 1e-6;
        let closing = (closed && lean(last_t, first_t) < (1e-3f64).det_cos()).then_some(first_t);
        let mut pose = *plane;
        let mut parts: Vec<Brep> = Vec::with_capacity(runs.len());
        let mut inside = Vec::new();
        // The corners the runs themselves are to cut, where the cut is not known ([`round_cuts`]):
        // the run into each, the run out, and its mitre.
        let mut met: Vec<(usize, usize, CornerMitre)> = Vec::new();
        let by_runs = |into: Option<&crate::PathSeg>, out: Option<&crate::PathSeg>| {
            curved && (into.and_then(arc_spec).is_some() || out.and_then(arc_spec).is_some())
        };
        // The mitre the next run starts from: its point, its normal (along the run), its corner
        // axis and the turn.
        let mut entry: Option<CornerMitre> = match closing {
            Some(_) if !translate => Some(mitre_of(start, last_t, first_t)?),
            _ => None,
        };
        let leads = if translate {
            Vec::new()
        } else {
            run_leads(plane, pieces, path, runs, closing, |turn, ahead| mitre_lead(&offsets, reach, turn, ahead))?
        };
        // The runs as the path's shape has them: round a closed path that starts partway along a
        // run, the last run and the first are one.
        let mut whole: Vec<Vec<crate::PathSeg>> = runs.iter().map(|r| path.get(r.clone()).unwrap_or_default().to_vec()).collect();
        let joined = closed && closing.is_none() && whole.len() > 1;
        if joined
            && let Some(end) = whole.pop()
            && let Some(first) = whole.first_mut()
        {
            *first = match (&*end, &**first) {
                (&[crate::PathSeg::Line { a, .. }], &[crate::PathSeg::Line { b, .. }]) => vec![crate::PathSeg::Line { a, b }],
                (end, first) => [end, first].concat(),
            };
        }
        // Run `i - n` of the `n` whole ones, going on round a closed path.
        let whole_at = |i: usize| {
            let i = if closed { i.checked_rem(whole.len()) } else { i.checked_sub(whole.len()) };
            i.and_then(|i| whole.get(i)).map(Vec::as_slice)
        };
        // The mitre past that run, where the profile outruns it and its neighbours meet.
        let lost = |i: usize| {
            let ([a], [b], [c]) = (whole_at(i.checked_sub(1)?)?, whole_at(i)?, whole_at(i + 1)?) else { return None };
            let outside = [i.checked_sub(2).and_then(whole_at).and_then(<[_]>::last), whole_at(i + 2).and_then(<[_]>::first)];
            CollapsedMitre::new([a, b, c], outside)
        };
        // How far the runs `before` and `after` a corner are carried on past their other ends.
        let past = |before: usize, after: usize| [leads.get(before).map_or(0.0, |l| l[0]), leads.get(after).map_or(0.0, |l| l[1])];
        // The cuts at a round tube's corner between those runs, each carried on by a radius more.
        let cuts_between = |before: usize, after: usize| {
            let Seg2::Arc { radius, .. } = pieces.first()?.seg else { return None };
            let run = |i: usize| path.get(runs.get(i)?.clone());
            let ahead = [leads.get(before)?[1] + reach, leads.get(after)?[0] + reach];
            round_cuts(run(before)?, run(after)?, radius, ahead, past(before, after))
        };
        for (ri, run) in runs.iter().enumerate() {
            let segs = path.get(run.clone()).ok_or_else(|| KernelError::Invalid("path run".into()))?;
            let (Some(first), Some(last)) = (segs.first(), segs.last()) else { return Err(KernelError::Invalid("path run".into())) };
            let (t0, _) = first.tangents().ok_or_else(|| KernelError::Invalid("a path segment has no direction".into()))?;
            let (_, t1) = last.tangents().ok_or_else(|| KernelError::Invalid("a path segment has no direction".into()))?;
            let (a0, _) = seg_ends(first)?;
            let (_, b1) = seg_ends(last)?;
            let next = match runs.get(ri + 1).and_then(|r| path.get(r.start)) {
                Some(s) => Some(tangent(Some(s))?.0),
                None => closing,
            };
            let out_of = runs.get(ri + 1).and_then(|r| path.get(r.start)).or_else(|| closing.and(path.first()));
            let into = ri.checked_sub(1).and_then(|k| runs.get(k)).and_then(|r| path.get(r.end - 1)).or_else(|| closing.and(path.last()));
            let (round_entry, round_exit) = (by_runs(into, Some(first)), by_runs(Some(last), out_of));
            // The runs beside this one, round a closed path the last beside the first.
            let before = ri.checked_sub(1).unwrap_or(runs.len().saturating_sub(1));
            let after = if ri + 1 < runs.len() { ri + 1 } else { 0 };
            let run_at = |i: usize| runs.get(i).and_then(|r| path.get(r.clone()));
            let carried = [past(before, ri), past(ri, after)];
            let entry_cuts = round_entry.then(|| cuts_between(before, ri)).flatten();
            let exit_cuts = round_exit.then(|| cuts_between(ri, after)).flatten();
            // This run's place for `whole_at`.
            let place = whole.len() + if joined && ri + 1 == runs.len() { 0 } else { ri };
            // The plane halving the corner at the run's end, its corner axis, and the turn there.
            let exit = next.map(|t2| mitre_of(b1, t1, t2)).transpose()?;
            // Each piece's sweep says where it left the profile: half-way along it each wall lies
            // over its piece, and at its end (less any straight lead-out past the corner) the
            // profile is where the next run takes it on.
            let (piece, at_end) = if translate {
                let (piece, [_, middle, last]) = swept(&pose, pieces, segs, true)?;
                inside.extend(seeds(&pose, pieces, |q| apply(&middle, q)));
                inside.extend(segment_seeds(&pose, pieces, segs, 0..segs.len(), true));
                (piece, placed(&pose, &last))
            } else {
                // On past each mitre, far enough to take every point of the section to the
                // mitre's plane. Use the corner's own frame whenever the pose there is known
                // analytically (lines and arcs), so an out-of-plane profile offset along the
                // corner axis does not inflate the lead (#23185).
                let run_length: f64 = segs.iter().map(seg_len).sum();
                // A corner cut by the runs takes them a radius further, clear of where they meet.
                let past = |round: bool| if round { reach } else { 0.0 };
                let pre = entry.map_or(0.0, |m| corner_mitre_lead(pose.origin, pose.x, pose.y, pieces, m, false) + past(round_entry));
                let predicted_exit = carried_along(segs, run_length).map(|m| placed(&pose, &m));
                let post = exit.map_or(0.0, |m| match predicted_exit {
                    Some(end_pose) => corner_mitre_lead(end_pose.origin, end_pose.x, end_pose.y, pieces, m, true),
                    None => mitre_lead(&offsets, reach, m.turn, true),
                } + past(round_exit));
                let mut route = Vec::with_capacity(segs.len() + 2);
                // (straight past a mitre's plane; along the run itself where the runs cut each other)
                let straight_in = crate::PathSeg::Line { a: a0 - t0 * pre, b: a0 };
                let lead_in = if round_entry && pre > 0.0 { led_in(first, a0, t0, pre) } else { straight_in };
                let straight_on = crate::PathSeg::Line { a: b1, b: b1 + t1 * post };
                let carry_on = if round_exit { carried_on(last, b1, t1, post) } else { straight_on };
                // (a run cut by the runs themselves takes its lead as part of its end segment, so
                // the wall past the corner is one face with the wall before it)
                if pre > 0.0 && !round_entry {
                    route.push(lead_in);
                }
                route.extend_from_slice(segs);
                if post > 0.0 {
                    if round_exit && let Some(end) = route.last_mut() {
                        *end = joined_segs(end, &carry_on);
                    } else {
                        route.push(carry_on);
                    }
                }
                if pre > 0.0 && round_entry {
                    // (no lead-in segment was pushed: the run's own first segment leads the route)
                    if let Some(start) = route.first_mut() {
                        *start = joined_segs(&lead_in, start);
                    }
                }
                // The profile carried back over a lead-in, or a lead-out, of either kind.
                let back = |pl: &Plane, s: &crate::PathSeg| carried_along(&[s.reversed()], seg_len(s)).map(|m| placed(pl, &m));
                let bad = || KernelError::Invalid("path arc axis".into());
                let from = if pre > 0.0 { back(&pose, &lead_in).ok_or_else(bad)? } else { pose };
                let lead = usize::from(pre > 0.0 && !round_entry);
                let entry_segs = segs.iter().take_while(|s| matches!(s, crate::PathSeg::Line { .. })).count().max(1);
                let exit_segs = segs.iter().rev().take_while(|s| matches!(s, crate::PathSeg::Line { .. })).count().max(1);
                let run_mitres = RunMitres {
                    entry: entry.filter(|_| !round_entry).map(|m| RunMitre {
                        mitre: m,
                        dir: -t0,
                        cut_normal: -m.normal,
                        lead: pre,
                        adjacent_arc: arc_spec(first),
                        runs: run_at(before).map(|b| (b, segs)),
                        side: CornerSide::After,
                        lost: place.checked_sub(1).and_then(lost),
                        past: carried[0],
                        split: if entry_segs == segs.len() { route.len() } else { lead + entry_segs },
                        corner_seg: lead,
                    }),
                    exit: exit.filter(|_| !round_exit).map(|m| RunMitre {
                        mitre: m,
                        dir: t1,
                        cut_normal: m.normal,
                        lead: post,
                        adjacent_arc: arc_spec(last),
                        runs: run_at(after).map(|a| (segs, a)),
                        side: CornerSide::Before,
                        lost: lost(place + 1),
                        past: carried[1],
                        split: if exit_segs == segs.len() { 0 } else { lead + segs.len() - exit_segs },
                        corner_seg: lead + segs.len() - 1,
                    }),
                };
                let (mut piece, [_, middle, last_affine]) = swept_reached(&from, pieces, &route, false, run_mitres, near)?;
                if let Some([_, cut]) = &entry_cuts {
                    piece = cut_at_corner(&piece, &mitre_prism(cut)?, a0)?;
                }
                if let Some([cut, _]) = &exit_cuts {
                    piece = cut_at_corner(&piece, &mitre_prism(cut)?, b1)?;
                }
                let end_pose = placed(&from, &last_affine);
                let exit_pose = if post > 0.0 { back(&end_pose, &carry_on).ok_or_else(bad)? } else { end_pose };
                // Each wall is known by its piece's middle half way along the stretch of the run
                // that point keeps between the mitres: a point standing `s` ahead of the path
                // keeps the stretch `s` back from the run's (a profile at a slant to a run shorter
                // than its slant reaches past the mitres from the run's middle section).
                let origin = a0 - t0 * pre;
                inside.extend(pieces.iter().enumerate().map(|(piece, x)| {
                    let q = from.to_world(x.seg.point_at(0.5));
                    let ahead = lean(q - origin, t0);
                    let at = carried_along(&route, pre + 0.5 * run_length - ahead).map_or_else(|| apply(&middle, q), |m| apply(&m, q));
                    Seed { at, piece, exact: false }
                }));
                inside.extend(segment_seeds(&from, pieces, &route, lead..lead + segs.len(), false));
                (piece, exit_pose)
            };
            parts.push(piece);
            if let Some(m) = exit.filter(|_| round_exit && exit_cuts.is_none()) {
                met.push((ri, after, m));
            }
            // The profile at the run's end, then turned through the corner onto the next run.
            pose = at_end;
            entry = None;
            if let (Some(_), Some(m), false) = (next, exit, translate) {
                pose = turned_plane(&pose, m.at, m.axis, m.turn);
                entry = Some(m);
            }
        }
        let mut tips = Vec::new();
        for (i, j, m) in met {
            let (Some(a), Some(b)) = (parts.get(i), parts.get(j)) else { return Err(KernelError::Internal("sweep corner".into())) };
            let near = 4.0 * reach + 4.0 * reach * (0.5 * m.turn).det_tan().abs();
            tips.extend(past_corner(a, b, m.at, m.normal, near)?);
            tips.extend(past_corner(b, a, m.at, -m.normal, near)?);
        }
        let mut brep = joined_runs(parts)?;
        for tip in &tips {
            brep = combined(&brep, tip, solidcraft_smlib::BooleanOp::Subtract, "sweep corner")?;
        }
        let body = body_of(brep, "sweep")?;
        let roles = roles(&body, plane, (!closed).then_some(&pose), &seeds(plane, pieces, |q| q), &inside, false)?;
        with_history(body, &roles, pieces)
    }

    /// Each piece's middle carried half way along each segment of `route` in `segments` (the
    /// profile on `plane` where the route starts): on the wall the piece sweeps along that
    /// segment, wherever it is carried to, since the motion is the sweep's own (moved only, when
    /// `translate`; else as [`carried_along`] carries it, so none past a segment that is not a
    /// line or an arc). A route of one segment has its walls known by its middle already.
    fn segment_seeds(plane: &Plane, pieces: &[Piece], route: &[crate::PathSeg], segments: std::ops::Range<usize>, translate: bool) -> Vec<Seed> {
        let Some((origin, t0)) = route.first().and_then(|s| seg_at(s, 0.0)) else { return Vec::new() };
        if route.len() < 2 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut before = 0.0;
        for (j, s) in route.iter().enumerate() {
            let length = seg_len(s);
            let middle = before + 0.5 * length;
            before += length;
            if !segments.contains(&j) || !middle.is_finite() {
                continue;
            }
            for (piece, x) in pieces.iter().enumerate() {
                let q = plane.to_world(x.seg.point_at(0.5));
                // A point standing ahead of the path's start keeps that lead along it.
                let motion = if translate {
                    seg_at(s, 0.5).map(|(at, _)| affine_moved(&IDENTITY, at - origin))
                } else {
                    carried_along(route, middle - solidcore_ops::affine::distance_along(origin.into(), t0.into(), q.into()))
                };
                out.extend(motion.map(|m| Seed { at: apply(&m, q), piece, exact: false }));
            }
        }
        out
    }

    /// The rigid motion carrying a section from the start of `route` to `along` (clamped to the
    /// route) along it, as SMLib's sweep turning with a path of lines and arcs carries it: moved
    /// along each line, turned about each arc's axis. None for a route with another curve before
    /// that point, whose frame only the sweep knows.
    fn carried_along(route: &[crate::PathSeg], along: f64) -> Option<Affine> {
        let mut m = IDENTITY;
        let mut left = along.max(0.0);
        for s in route {
            if left <= 0.0 {
                break;
            }
            let length = seg_len(s);
            let d = left.min(length);
            m = match *s {
                crate::PathSeg::Line { a, b } => affine_moved(&m, (b - a).normalized()? * d),
                crate::PathSeg::Arc { center, axis, angle, .. } if length > 0.0 => {
                    affine_after(&affine_turned(center, axis.normalized()?, angle * d / length), &m)
                }
                _ => return None,
            };
            left -= d;
        }
        Some(m)
    }

    /// The profile's `plane` where the sweep along `path` starts. A profile drawn part way along
    /// the path (even when the path's start also lies in the profile's plane) is carried back from
    /// the crossing nearest it to the start, the way the sweep would carry it forward (moved
    /// only, when `translate`), so the swept body follows the whole path and passes through the
    /// profile where it lies. SMLib sweeps from the path's start only. A profile whose plane misses
    /// the path altogether is carried back the same way from the point of the path nearest it: it
    /// travels beside the whole path, square to it, keeping its distance and side. `segs` are the
    /// profile's segments on `plane`: the solid sweep's outlines, or the surface sweep's chains.
    pub(crate) fn at_path_start<'a>(plane: &Plane, segs: impl Iterator<Item = &'a Seg2>, path: &[crate::PathSeg], translate: bool) -> Result<Plane> {
        let (Some(start), Some((at, along))) = (path.first().map(crate::PathSeg::start), drawn_along(plane, segs, path)) else {
            return Ok(*plane);
        };
        let forward = if translate {
            affine_moved(&IDENTITY, at - start)
        } else {
            carried_through(path, along).ok_or_else(|| KernelError::Invalid("a path segment has no direction".into()))?
        };
        Ok(placed(plane, &affine_inverse(&forward)))
    }

    /// [`at_path_start`] for a sweep by `ctl`: over faces the profile goes back by the sweep's own
    /// stations, so the body passes through it where it lies, and then it takes the lean.
    pub(crate) fn placed_at_path_start<'a>(
        plane: &Plane,
        segs: impl Iterator<Item = &'a Seg2>,
        path: &[crate::PathSeg],
        ctl: &crate::SweepOptions,
    ) -> Result<Plane> {
        let bad = || KernelError::Invalid("a path segment has no direction".into());
        let at_start = match &ctl.orientation {
            crate::SweepOrientation::Stations(runs) => match drawn_along(plane, segs, path) {
                Some((_, along)) => cad_geom::normal_frames::plane_at_start(plane, along, runs).ok_or_else(bad)?,
                None => *plane,
            },
            o => at_path_start(plane, segs, path, *o == crate::SweepOrientation::Parallel)?,
        };
        leaned(&at_start, path, ctl.lean)
    }

    /// `plane`, where `path` starts, turned by `lean` about the direction of travel there.
    fn leaned(plane: &Plane, path: &[crate::PathSeg], lean: f64) -> Result<Plane> {
        if lean == 0.0 {
            return Ok(*plane);
        }
        let bad = || KernelError::Invalid("a path segment has no direction".into());
        let first = path.first().ok_or_else(bad)?;
        Ok(turned_plane(plane, first.start(), first.tangents().ok_or_else(bad)?.0, lean))
    }

    /// Where along `path` (the point, and the length to it) a profile drawn away from its start
    /// belongs, by [`at_path_start`]'s rules; `None` for one drawn at the start.
    fn drawn_along<'a>(plane: &Plane, segs: impl Iterator<Item = &'a Seg2>, path: &[crate::PathSeg]) -> Option<(Vec3, f64)> {
        let start = path.first().map(crate::PathSeg::start)?;
        let lens: Vec<f64> = path.iter().map(seg_len).collect();
        let total: f64 = lens.iter().sum();
        if !(total > 0.0 && total.is_finite()) {
            return None;
        }
        let tol = (total * 1e-9).max(1e-9);
        let start_on_plane = plane.height(start).abs() <= tol;
        if start_on_plane {
            let start_tangent = path.iter().find_map(|s| s.tangents().map(|(t0, _)| t0));
            if start_tangent.is_some_and(|t0| cad_geom::plane_geom::direction_in_plane(plane, t0, 1e-6)) {
                return None;
            }
            let profile_segs: Vec<Seg2> = segs.copied().collect();
            if profile_segs.is_empty() {
                return None;
            }
            let centre = middle_of(plane, profile_segs.iter());
            let start_dist = cad_geom::profile::distance_to_segments(&profile_segs, plane.to_local(start));
            // Round a closed path only a crossing within the profile, or within a hole of it, says where
            // it belongs: one clear of them all stays at the path's start (#38472).
            let closed = is_closed(path);
            let within = |q: Vec3| {
                let mut rings = profile_segs.chunk_by(|a, b| a.end().dist(b.start()) <= 1e-5);
                rings.any(|ring| cad_geom::profile::distance_to_segments(ring, plane.to_local(q)) <= tol)
            };
            if closed && within(start) {
                return None;
            }
            let (at, along, at_pdist) = crossings(plane, path, &lens)
                .into_iter()
                .filter(|(q, _)| !closed || within(*q))
                .map(|(q, along)| (q, along, cad_geom::profile::distance_to_segments(&profile_segs, plane.to_local(q))))
                .min_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.dist(centre).total_cmp(&b.0.dist(centre))))?;
            if along == 0.0 || (!closed && at_pdist + tol >= start_dist) {
                return None;
            }
            // Which side of a closed path's corner it belongs to is [`profile_at_path_start`]'s to say,
            // and a side along the profile's plane crosses nothing.
            if on_a_closed_paths_corner(path, &lens, along) || on_a_closed_paths_side_in(plane, path, &lens, along) {
                return None;
            }
            return Some((at, along));
        }
        let centre = middle_of(plane, segs);
        let nearest = crossings(plane, path, &lens).into_iter().min_by(|a, b| a.0.dist(centre).total_cmp(&b.0.dist(centre)));
        nearest.or_else(|| nearest_on_path(path, &lens, centre))
    }

    fn is_closed(path: &[crate::PathSeg]) -> bool {
        path.first().zip(path.last()).is_some_and(|(first, last)| last.end().dist(first.start()) <= 1e-6)
    }

    /// Whether `path` (its segments `lens` long) is closed and runs along `plane` at the length `along`
    /// of it: it does not cross the plane there, so no section can be carried back from there.
    fn on_a_closed_paths_side_in(plane: &Plane, path: &[crate::PathSeg], lens: &[f64], along: f64) -> bool {
        let mut before = 0.0;
        is_closed(path)
            && path.iter().zip(lens).any(|(s, len)| {
                let into = along - before;
                before += len;
                (0.0..=*len).contains(&into) && seg_at(s, into / len).is_some_and(|(_, t)| cad_geom::plane_geom::direction_in_plane(plane, t, 1e-6))
            })
    }

    /// Whether `path` (its segments `lens` long) is closed and has a sharp corner `along` its length.
    fn on_a_closed_paths_corner(path: &[crate::PathSeg], lens: &[f64], along: f64) -> bool {
        let at = |run: &std::ops::Range<usize>| (lens.iter().take(run.start).sum::<f64>() - along).abs() <= 1e-6;
        is_closed(path) && smooth_runs(path).is_ok_and(|(runs, _)| runs.iter().skip(1).any(at))
    }

    /// The segments of a profile's `pieces`.
    fn segs_of(pieces: &[Piece]) -> impl Iterator<Item = &Seg2> {
        pieces.iter().map(|x| &x.seg)
    }

    /// The mean of the middles of the profile's segments `segs` on `plane`.
    fn middle_of<'a>(plane: &Plane, segs: impl Iterator<Item = &'a Seg2>) -> Vec3 {
        let mids: Vec<Vec3> = segs.map(|s| plane.to_world(s.point_at(0.5))).collect();
        mids.iter().fold(Vec3::ZERO, |s, q| s + *q) * (1.0 / mids.len().max(1) as f64)
    }

    /// Where `path` (its segments `lens` long) crosses or touches `plane`: each crossing as (its
    /// point, the length along the path to it). Endpoints within tolerance are recorded explicitly
    /// because floating-point rounding can leave an endpoint slightly on one side of the plane
    /// without a sign change.
    fn crossings(plane: &Plane, path: &[crate::PathSeg], lens: &[f64]) -> Vec<(Vec3, f64)> {
        let total: f64 = lens.iter().sum();
        let tol = if total > 0.0 && total.is_finite() { (total * 1e-9).max(1e-9) } else { 1e-9 };
        let mut crossings: Vec<(Vec3, f64)> = Vec::new();
        let mut before = 0.0;
        for (s, len) in path.iter().zip(lens) {
            let seg_start = s.start();
            if plane.height(seg_start).abs() <= tol {
                crossings.push((seg_start, before));
            }
            let height = |f: f64| seg_at(s, f).map(|(q, _)| plane.height(q));
            for i in 0..CROSSING_SAMPLES {
                let (mut lo, mut hi) = (i as f64 / CROSSING_SAMPLES as f64, (i + 1) as f64 / CROSSING_SAMPLES as f64);
                let (Some(h_lo), Some(h_hi)) = (height(lo), height(hi)) else { continue };
                if h_lo * h_hi > 0.0 || (h_lo == 0.0 && i > 0) {
                    continue;
                }
                let rising = h_lo < h_hi;
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    match height(mid) {
                        Some(h) if (h < 0.0) == rising => lo = mid,
                        Some(_) => hi = mid,
                        None => break,
                    }
                }
                let f = 0.5 * (lo + hi);
                if let Some((q, _)) = seg_at(s, f) {
                    crossings.push((q, before + f * len));
                }
            }
            let seg_end = s.end();
            if plane.height(seg_end).abs() <= tol {
                crossings.push((seg_end, before + len));
            }
            before += len;
        }
        crossings
    }

    /// [`at_path_start`] for a solid sweep's profile. One on a corner of a closed path is carried
    /// back from that corner, across the side it is drawn across
    /// ([`cad_geom::path::profile_corner`]), whichever segment the path starts with: the crossings
    /// cannot tell the two sides of a corner apart, and a start on the profile's plane may be another
    /// corner than the profile's (#38472). Only for a profile that reaches that corner and no other:
    /// one standing clear of the corners, or over two of them, or reaching
    /// further inside than a bend of the path allows, is carried as it always was.
    fn profile_at_path_start(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], translate: bool) -> Result<Plane> {
        let total: f64 = path.iter().map(seg_len).sum();
        if !translate && total > 0.0 && total.is_finite() {
            let mids: Vec<Vec3> = pieces.iter().map(|x| plane.to_world(x.seg.point_at(0.5))).collect();
            let centre = mids.iter().fold(Vec3::ZERO, |s, q| s + *q) * (1.0 / mids.len().max(1) as f64);
            let near = (total * 1e-9).max(1e-6);
            if let Some(corner) = cad_geom::path::profile_corner(path, plane, centre, CROSSING_SAMPLES, near)
                && reaches_only(plane, pieces, centre, path, corner, near)
                && let Some(forward) = carried_to_corner(path, corner)
            {
                let at_start = placed(plane, &affine_inverse(&forward));
                // One that folds in a bend of the path can come out as a closed body of the wrong size.
                let segs: Vec<Seg2> = segs_of(pieces).copied().collect();
                if !cad_geom::path::reaches_past_an_arc(path, &at_start, &segs) && cad_geom::path::folding_bend(path, &at_start, &segs).is_none() {
                    return Ok(at_start);
                }
            }
        }
        at_path_start(plane, pieces.iter().map(|x| &x.seg), path, translate)
    }

    /// Whether the profile `pieces` on `plane`, its middle at `centre`, reaches `corner` of the closed
    /// `path` and no other of its joints. Each joint within `near` of the plane is looked at a
    /// millionth of the way to the profile's middle, so one on the profile's outline counts.
    fn reaches_only(
        plane: &Plane,
        pieces: &[Piece],
        centre: Vec3,
        path: &[crate::PathSeg],
        corner: cad_geom::path::ProfileCorner,
        near: f64,
    ) -> bool {
        use cad_geom::path::ProfileCorner;
        let (ProfileCorner::Arriving(k) | ProfileCorner::Leaving(k)) = corner;
        let reached = |q: Vec3| plane.height(q).abs() <= near && path_starts_in(plane, pieces, q.lerp(centre, 1e-6));
        // The joint after the last segment is the first one's start.
        path.iter().enumerate().all(|(i, s)| reached(s.start()) == (i == k % path.len()))
    }

    /// The rigid motion carrying a section from the start of `path` to `corner`: to the end of the
    /// segment that arrives there, or turned through the corner onto the one that leaves.
    fn carried_to_corner(path: &[crate::PathSeg], corner: cad_geom::path::ProfileCorner) -> Option<Affine> {
        use cad_geom::path::ProfileCorner;
        let (ProfileCorner::Arriving(k) | ProfileCorner::Leaving(k)) = corner;
        let before = path.get(..k)?;
        let there = carried_through(before, f64::INFINITY)?;
        if let ProfileCorner::Arriving(_) = corner {
            return Some(there);
        }
        let ((_, arriving), next) = (before.last()?.tangents()?, path.get(k)?);
        Some(affine_after(&turn_between(next.start(), arriving, next.tangents()?.0), &there))
    }

    /// The point of `path` (its segments `lens` long) nearest `q`, and the length along the path
    /// to it.
    fn nearest_on_path(path: &[crate::PathSeg], lens: &[f64], q: Vec3) -> Option<(Vec3, f64)> {
        nearest_piece(path, lens, q).map(|(p, _, _, along)| (p, along))
    }

    /// Which segment of `path` holds the point nearest `q`, and how far (0…1) along it.
    pub(crate) fn nearest_on_chain(path: &[crate::PathSeg], q: Vec3) -> Option<(usize, f64)> {
        let lens: Vec<f64> = path.iter().map(seg_len).collect();
        nearest_piece(path, &lens, q).map(|(_, i, f, _)| (i, f))
    }

    /// The point of `path` (its segments `lens` long) nearest `q`, the segment and share of it
    /// that holds it, and the length along the path to it: the nearest of points read along each
    /// segment, then narrowed between its neighbours.
    fn nearest_piece(path: &[crate::PathSeg], lens: &[f64], q: Vec3) -> Option<(Vec3, usize, f64, f64)> {
        let mut best: Option<(Vec3, usize, f64, f64, f64)> = None;
        let mut before = 0.0;
        for (k, (s, len)) in path.iter().zip(lens).enumerate() {
            let dist = |f: f64| seg_at(s, f).map_or(f64::INFINITY, |(p, _)| p.dist(q));
            let n = CROSSING_SAMPLES as f64;
            let Some(i) = (0..=CROSSING_SAMPLES).min_by(|a, b| dist(*a as f64 / n).total_cmp(&dist(*b as f64 / n))) else { continue };
            let (mut lo, mut hi) = (((i as f64) - 1.0).max(0.0) / n, ((i as f64) + 1.0).min(n) / n);
            for _ in 0..60 {
                let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
                if dist(a) < dist(b) {
                    hi = b;
                } else {
                    lo = a;
                }
            }
            let f = 0.5 * (lo + hi);
            if let Some((p, _)) = seg_at(s, f)
                && best.is_none_or(|(_, _, _, _, d)| p.dist(q) < d)
            {
                best = Some((p, k, f, before + f * len, p.dist(q)));
            }
            before += len;
        }
        best.map(|(p, k, f, along, _)| (p, k, f, along))
    }

    /// The rigid motion carrying a section from the start of `path` to `along` (clamped to the
    /// path) along it, turning with it: [`carried_along`] on lines and arcs, turned through each
    /// joint by the angle between the directions there (as [`cornered`] turns it round a corner),
    /// and along another curve turned through its directions of travel step by step.
    fn carried_through(path: &[crate::PathSeg], along: f64) -> Option<Affine> {
        const STEPS: usize = 256;
        let mut m = IDENTITY;
        let mut left = along.max(0.0);
        let mut last: Option<Vec3> = None;
        for s in path {
            if left <= 0.0 {
                break;
            }
            let (t0, _) = s.tangents()?;
            if let Some(t) = last {
                m = affine_after(&turn_between(s.start(), t, t0), &m);
            }
            let length = seg_len(s);
            let d = left.min(length);
            m = match *s {
                crate::PathSeg::Line { .. } | crate::PathSeg::Arc { .. } => affine_after(&carried_along(std::slice::from_ref(s), d)?, &m),
                _ if length > 0.0 => {
                    let end = d / length;
                    let (mut q, mut t) = seg_at(s, 0.0)?;
                    for i in 1..=STEPS {
                        let (q1, t1) = seg_at(s, end * i as f64 / STEPS as f64)?;
                        m = affine_after(&turn_between(q1, t, t1), &affine_moved(&m, q1 - q));
                        (q, t) = (q1, t1);
                    }
                    m
                }
                _ => m,
            };
            last = seg_at(s, if length > 0.0 { d / length } else { 1.0 }).map(|(_, t)| t);
            left -= d;
        }
        Some(m)
    }

    /// The least turn about a line through `at` taking the unit direction `from` to `to`.
    fn turn_between(at: Vec3, from: Vec3, to: Vec3) -> Affine {
        let k = from.cross(to);
        match k.normalized() {
            Some(axis) if k.len() > 1e-12 => affine_turned(at, axis, k.len().det_atan2(from.dot(to))),
            _ => IDENTITY,
        }
    }

    /// The inverse of the rigid motion `a`.
    fn affine_inverse(a: &Affine) -> Affine {
        let t = Vec3::new(a.t[0], a.t[1], a.t[2]);
        let col = |i: usize| Vec3::new(a.m[i][0], a.m[i][1], a.m[i][2]);
        // The inverse turn is the transpose: its columns are the turn's rows.
        let m = [0, 1, 2].map(|j| [a.m[0][j], a.m[1][j], a.m[2][j]]);
        Affine { m, t: [-col(0).dot(t), -col(1).dot(t), -col(2).dot(t)] }
    }

    /// The length of a path segment.
    fn seg_len(s: &crate::PathSeg) -> f64 {
        match *s {
            crate::PathSeg::Line { a, b } => a.dist(b),
            crate::PathSeg::Arc { a, center, angle, .. } => angle.abs() * a.dist(center),
            crate::PathSeg::Curve { seg, .. } => seg.length(),
            crate::PathSeg::Bezier(b) => b.length().unwrap_or(f64::NAN),
        }
    }

    /// The point `f` (0…1) of the way along a path segment, and the unit direction of travel there.
    fn seg_at(s: &crate::PathSeg, f: f64) -> Option<(Vec3, Vec3)> {
        match *s {
            crate::PathSeg::Line { a, b } => Some((a.lerp(b, f), (b - a).normalized()?)),
            crate::PathSeg::Arc { a, center, axis, angle } => {
                let k = axis.normalized()?;
                let q = crate::build::rotate_about(a, center, k, angle * f);
                Some((q, (k.cross(q - center) * angle.signum()).normalized()?))
            }
            // The parameter whose length from the start is that share of the curve's.
            crate::PathSeg::Curve { plane, seg } => {
                let want = seg.length() * f;
                let (mut lo, mut hi) = (0.0f64, 1.0f64);
                for _ in 0..48 {
                    let t = 0.5 * (lo + hi);
                    if seg.split_at(t).0.length() < want {
                        lo = t;
                    } else {
                        hi = t;
                    }
                }
                let t = 0.5 * (lo + hi);
                Some((plane.to_world(seg.point_at(t)), plane.dir_to_world(seg.derivative(t)).normalized()?))
            }
            crate::PathSeg::Bezier(b) => b.along(f),
        }
    }

    /// `n + 1` points evenly spaced by length along `path` (exact on its lines and arcs), with the
    /// unit directions of travel there.
    fn path_samples(path: &[crate::PathSeg], n: usize) -> Result<(Vec<Vec3>, Vec<Vec3>)> {
        let lens: Vec<f64> = path.iter().map(seg_len).collect();
        let total: f64 = lens.iter().sum();
        if !(total > 1e-9 && total.is_finite()) || n == 0 {
            return Err(KernelError::Invalid("the sweep path has no length".into()));
        }
        let bad = || KernelError::Invalid("a path segment has no direction".into());
        let (mut pts, mut tangents) = (Vec::with_capacity(n + 1), Vec::with_capacity(n + 1));
        let (mut k, mut before) = (0usize, 0.0f64);
        for i in 0..=n {
            let at = total * i as f64 / n as f64;
            while k + 1 < path.len() && lens.get(k).is_some_and(|l| before + l < at) {
                before += lens.get(k).copied().unwrap_or(0.0);
                k += 1;
            }
            let (seg, len) = path.get(k).zip(lens.get(k)).ok_or_else(bad)?;
            let f = if *len > 0.0 { ((at - before) / len).clamp(0.0, 1.0) } else { 0.0 };
            let (q, t) = seg_at(seg, f).ok_or_else(bad)?;
            pts.push(q);
            tangents.push(t);
        }
        Ok((pts, tangents))
    }

    /// The points and directions of travel a run is skinned through: the stations `ctl` brings, or
    /// else [`path_samples`].
    fn run_samples(path: &[crate::PathSeg], n: usize, ctl: &crate::SweepOptions) -> Result<(Vec<Vec3>, Vec<Vec3>)> {
        match &ctl.orientation {
            crate::SweepOrientation::Stations(runs) => Ok(runs.iter().flatten().map(|s| (s.at, s.tangent)).unzip()),
            _ => path_samples(path, n),
        }
    }

    /// The stretches of `path` between its corners, as the sweeps place their stations.
    pub(crate) fn path_runs(path: &[crate::PathSeg]) -> Result<Vec<std::ops::Range<usize>>> {
        Ok(smooth_runs(path)?.0)
    }

    /// How far the direction of travel turns along a path segment (radians, all told).
    fn path_turn(s: &crate::PathSeg) -> f64 {
        match *s {
            crate::PathSeg::Line { .. } => 0.0,
            crate::PathSeg::Arc { angle, .. } => angle.abs(),
            crate::PathSeg::Curve { seg, .. } => {
                let pts = seg.polyline(1e-3);
                pts.windows(3)
                    .filter_map(|w| Some(((w[1] - w[0]).normalized()?, (w[2] - w[1]).normalized()?)))
                    .map(|(u, v)| u.cross(v).det_atan2(u.dot(v)).abs())
                    .sum()
            }
            crate::PathSeg::Bezier(b) => {
                let pts: Vec<Vec3> = std::iter::once(b.start()).chain(b.polyline(1e-3)).collect();
                pts.windows(3)
                    .filter_map(|w| Some(((w[1] - w[0]).normalized()?, (w[2] - w[1]).normalized()?)))
                    .map(|(u, v)| u.cross(v).len().det_atan2(u.dot(v)))
                    .sum()
            }
        }
    }

    /// Fewest and most stations of a sweep that twists, scales or follows rails.
    const MIN_STATIONS: usize = 16;
    /// Directions of travel read along each path segment for the parallel sweep's crossing check.
    const CROSSING_SAMPLES: usize = 32;
    const MAX_STATIONS: usize = 2048;

    /// The profile `region` on `plane` swept along the smooth `path` the way `ctl` asks: twisted,
    /// scaled, kept at an orientation or guided by rails. The profile is placed at stations along
    /// the path by [`crate::sweep_path`]'s laws (the same the polyline sweep uses), each section
    /// exactly the profile's image, and SMLib skins the walls through them. Round a closed path the
    /// last section has to land on the first, and the ends are joined.
    ///
    /// Along a straight path square to the profile, with no end scale or rails, a loop that is a
    /// circle centred on the path's line maps onto itself at every station, and its wall is built
    /// as the exact cylinder: a profile of such circles alone is swept untwisted, and such holes
    /// in another outer loop are cut from the sweep of the rest. Other loops are skinned, and an
    /// arc centred on the line within a loop of other curves still is.
    pub(crate) fn sweep_controlled(plane: &Plane, region: &NumberedRegion, path: &[crate::PathSeg], ctl: &crate::SweepOptions) -> Result<Body> {
        let pieces = pieces(region.loops());
        // A profile drawn away from the path's start is carried there as it is: it is the start
        // section, and the twist and the scale run from there.
        let parallel = ctl.orientation == crate::SweepOrientation::Parallel;
        // Over faces the sweep's own stations place it. A profile on a corner of a closed path is
        // read from the path's start there, not from the side it was drawn across.
        let plane = &match ctl.orientation {
            crate::SweepOrientation::Stations(_) => placed_at_path_start(plane, pieces.iter().map(|x| &x.seg), path, ctl)?,
            _ => leaned(&profile_at_path_start(plane, &pieces, path, parallel)?, path, ctl.lean)?,
        };
        if !parallel {
            turning_check(plane, &pieces, path)?;
        }
        let (runs, _) = smooth_runs(path)?;
        if runs.len() > 1 {
            return cornered_controlled(plane, region, path, &runs, ctl);
        }
        let start = path.first().map(crate::PathSeg::start).ok_or_else(|| KernelError::Invalid("the path needs 1…1000 segments".into()))?;
        // A circle centred on the twist axis, swept straight along that axis, turns onto itself:
        // its wall is exactly the cylinder, built as one rather than skinned (solidcore#2184: a
        // skin lying within 4e-9 of a cylinder another body shares fails the boolean).
        let axial = straight_axis(plane, path, ctl, start).map(|(k, length)| {
            let round: Vec<Option<(Vec3, f64)>> = region.loops().map(|l| circle_on_axis(plane, &l.lp, start, k)).collect();
            (k, length, round)
        });
        let mut bores: Vec<(Vec3, f64)> = Vec::new();
        let mut kept = region.clone();
        if let Some((_, _, round)) = &axial {
            if round.iter().all(Option::is_some) {
                // Every loop a circle about the axis: the twist changes nothing.
                match sweep_from_start(plane, &pieces, path, false) {
                    Ok(body) => return Ok(body),
                    Err(e) => log::debug!(target: "smlib", "twisted sweep of circles about its path, swept untwisted: {e}; skinned instead"),
                }
            } else if round.first().is_some_and(Option::is_none) {
                // The holes that are circles about the axis are cut as exact cylinders from the
                // sweep of the rest, through and a little past both ends.
                let (mut holes, mut cut) = (Vec::new(), Vec::new());
                for (h, r) in region.holes.iter().zip(round.iter().skip(1)) {
                    match r {
                        Some(circle) => cut.push(*circle),
                        None => holes.push(h.clone()),
                    }
                }
                if !cut.is_empty() {
                    bores = cut;
                    kept = NumberedRegion { outer: region.outer.clone(), holes };
                }
            }
        }
        let skinned = skinned_controlled(plane, &kept, path, ctl, start, &bores, axial.as_ref().map(|(k, l, _)| (*k, *l)));
        let (body, st, size, closed) = match skinned {
            Ok(r) => r,
            Err(e) if !bores.is_empty() => {
                log::debug!(target: "smlib", "twisted sweep with its bores cut as cylinders: {e}; all skinned instead");
                skinned_controlled(plane, region, path, ctl, start, &[], None)?
            }
            Err(e) => return Err(e),
        };
        let (Some(first), Some(last)) = (st.first(), st.last()) else { return Err(KernelError::Invalid("sweep path".into())) };
        let s0 = first.at;
        let mid = st.get(st.len() / 2).copied().unwrap_or(*last);
        let inside = seeds(plane, &pieces, |q| mid.at + mid.apply(q - s0));
        let roles = if closed {
            // Round a closed path there are no caps, and the start holds seams only.
            roles(&body, &plane.offset(size * 10.0), None, &[], &inside, false)?
        } else {
            let end = Plane::new(last.at + last.apply(plane.origin - s0), last.apply(plane.x), last.apply(plane.y))
                .ok_or_else(|| KernelError::Invalid("the sweep's end section is degenerate".into()))?;
            roles(&body, plane, Some(&end), &seeds(plane, &pieces, |q| q), &inside, false)?
        };
        with_history(body, &roles, &pieces)
    }

    /// The unit direction of a path of lines running straight along the profile plane's normal,
    /// and its length, when the sweep's laws only turn the profile about that line through the
    /// path's start (no end scale, no rails): each station is then the profile turned about the
    /// axis and moved along it.
    fn straight_axis(plane: &Plane, path: &[crate::PathSeg], ctl: &crate::SweepOptions, start: Vec3) -> Option<(Vec3, f64)> {
        if ctl.scale != 1.0 || !ctl.rails.is_empty() {
            return None;
        }
        let n = plane.normal().normalized()?;
        let mut at = start;
        let mut length = 0.0;
        let mut k: Option<Vec3> = None;
        for s in path {
            let crate::PathSeg::Line { a, b } = *s else { return None };
            let d = b - a;
            let t = d.normalized()?;
            let scale = 1.0 + a.dist(start) + b.dist(start);
            if a.dist(at) > 1e-9 * scale || t.dot(n).abs() < 1.0 - 1e-12 || k.is_some_and(|k| t.dot(k) < 1.0 - 1e-12) {
                return None;
            }
            k.get_or_insert(t);
            length += d.len();
            at = b;
        }
        k.filter(|_| length.is_finite() && length > 0.0).map(|k| (k, length))
    }

    /// The centre and radius of `lp` when it is one circle (in one or several arcs) centred on the
    /// line through `start` along the unit `k`.
    fn circle_on_axis(plane: &Plane, lp: &solidcore_record::Loop2, start: Vec3, k: Vec3) -> Option<(Vec3, f64)> {
        let mut circle: Option<(Vec3, f64)> = None;
        let mut turn = 0.0;
        for s in &lp.segs {
            let Seg2::Arc { center, radius, sweep, .. } = *s else { return None };
            let c = plane.to_world(center);
            let tol = 1e-9 * (1.0 + radius.abs());
            let w = c - start;
            if !(radius.is_finite() && radius > 0.0) || (w - k * w.dot(k)).len() > tol {
                return None;
            }
            if let Some((c0, r0)) = circle
                && (c0.dist(c) > tol || (r0 - radius).abs() > tol)
            {
                return None;
            }
            circle.get_or_insert((c, radius));
            turn += sweep.abs();
        }
        circle.filter(|_| (turn - std::f64::consts::TAU).abs() <= 1e-9 * std::f64::consts::TAU)
    }

    /// The controlled sweep of `region` skinned through its stations, with each of `bores` (a
    /// centre and radius on the straight path's axis `straight`: its direction and length) cut
    /// from it as an exact cylinder; the stations, the sweep's size and whether the path closes.
    fn skinned_controlled(
        plane: &Plane,
        region: &NumberedRegion,
        path: &[crate::PathSeg],
        ctl: &crate::SweepOptions,
        start: Vec3,
        bores: &[(Vec3, f64)],
        straight: Option<(Vec3, f64)>,
    ) -> Result<(Body, Vec<crate::sweep_path::Station>, f64, bool)> {
        let c = curves(plane, &pieces(region.loops()))?;
        // Each point of the profile turns with the path and the twist, and SMLib's skin is a cubic
        // interpolation through the stations with free ends, whose error near the ends falls only
        // as the square of the step: a square of reach 7.1 twisted a quarter turn over 40 mm is
        // 2e-7 off in volume at 1.4 degree steps and 2e-6 at 2.8 (measured against V = A L). A
        // station per degree of turn.
        let turn: f64 = path.iter().map(path_turn).sum::<f64>() + ctl.twist.abs();
        let step = std::f64::consts::PI / 180.0;
        let rail_points = ctl.rails.iter().map(Vec::len).max().unwrap_or(0);
        let n = ((turn / step).ceil() as usize).max(rail_points.saturating_sub(1)).clamp(MIN_STATIONS, MAX_STATIONS);
        let (pts, tangents) = run_samples(path, n, ctl)?;
        let st = crate::sweep_path::controlled_stations(plane, &pts, &tangents, &[], ctl)?;
        let s0 = st.first().ok_or_else(|| KernelError::Invalid("sweep path".into()))?.at;
        let size = pts.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>() + region.outer.lp.signed_area().abs().sqrt();
        let closed = pts.last().is_some_and(|e| e.dist(start) <= 1e-7 * (1.0 + size));
        if closed {
            for l in region.loops() {
                crate::sweep_path::closing_offset(plane, l, &st)?;
            }
        }
        let maps: Vec<Affine> = st
            .iter()
            .map(|s| {
                let [a, b, c] = s.m;
                Affine { m: [p(a), p(b), p(c)], t: p(s.at - s.apply(s0)) }
            })
            .collect();
        let mut brep = Brep::sweep_stations(&c, &maps, if closed { Ends::Joined } else { Ends::Capped }).map_err(|e| failed("sweep", e))?;
        if let (false, Some((k, length))) = (bores.is_empty(), straight) {
            // Past each end by a share of the sweep's size, so no face of the cut lies on a cap.
            let past = 0.25 * size + 1e-3;
            for (center, radius) in bores {
                let from = *center - k * past;
                let circle =
                    Curve::Arc { center: p(from), axis: p(k), reference: p(plane.x), radius: *radius, start: 0.0, end: std::f64::consts::TAU };
                let bore =
                    Brep::extrude(&[circle], p(k), length + 2.0 * past, 0.0, DraftCorner::default(), true).map_err(|e| failed("sweep bore", e))?;
                brep = combined(&brep, &bore, solidcraft_smlib::BooleanOp::Subtract, "sweep bore")?;
            }
        }
        Ok((body_of(brep, "sweep")?, st, size, closed))
    }

    /// `x` moved by `a`.
    fn affine_apply(a: &Affine, x: Vec3) -> Vec3 {
        let [c0, c1, c2] = a.m;
        let v = |q: [f64; 3]| Vec3::new(q[0], q[1], q[2]);
        v(c0) * x.x + v(c1) * x.y + v(c2) * x.z + v(a.t)
    }

    /// `v` turned by `a`'s linear part.
    fn affine_turn(a: &Affine, v: Vec3) -> Vec3 {
        affine_apply(a, v) - affine_apply(a, Vec3::ZERO)
    }

    /// `a` after `b`: x goes to a(b(x)).
    fn affine_after(a: &Affine, b: &Affine) -> Affine {
        let col = |c: [f64; 3]| p(affine_turn(a, Vec3::new(c[0], c[1], c[2])));
        Affine { m: [col(b.m[0]), col(b.m[1]), col(b.m[2])], t: p(affine_apply(a, Vec3::new(b.t[0], b.t[1], b.t[2]))) }
    }

    /// The rigid turn by `angle` about the unit `k` through `center`, as an affine map.
    fn affine_turned(center: Vec3, k: Vec3, angle: f64) -> Affine {
        let col = |e: Vec3| p(turned(e, k, angle));
        Affine { m: [col(Vec3::X), col(Vec3::Y), col(Vec3::Z)], t: p(center - turned(center, k, angle)) }
    }

    fn affine_moved(a: &Affine, by: Vec3) -> Affine {
        Affine { m: a.m, t: p(Vec3::new(a.t[0], a.t[1], a.t[2]) + by) }
    }

    const IDENTITY: Affine = Affine { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3] };

    /// A sweep that twists, scales, keeps an orientation direction or follows guide rails along
    /// a path with corners, by the corner model of the plain sweep ([`cornered`]): each smooth run
    /// of the path is swept through stations by the laws a smooth path has (the twist and the
    /// scale running with the length along the whole path, each run going on from the section the
    /// last one ended with), and the runs meet at each corner in a mitre. Turning with the path,
    /// each run is carried on straight past its corners as a prism of its section there (the laws
    /// hold still across a mitre: the two runs' sections meet on the plane halving the corner only
    /// when both are the corner's section), cut back to that plane, and the section turned through
    /// the corner about its binormal; only moving along the path, the runs meet at the corner's
    /// section.
    ///
    /// At a corner an orientation direction turns the section as the corner does, and along the
    /// next run it turns back about the path to the direction's frame, evenly along the run's
    /// length, as a twist. Guide rails must turn with the path: each rail has a corner of its own
    /// at every corner of the path, in the plane halving it and by the same turn, where it is cut
    /// into the runs' rails. Round a closed path the last section has to land on the first: a
    /// twist where the profile maps onto itself; an end scale never does.
    fn cornered_controlled(
        plane: &Plane,
        region: &NumberedRegion,
        path: &[crate::PathSeg],
        runs: &[std::ops::Range<usize>],
        ctl: &crate::SweepOptions,
    ) -> Result<Body> {
        let translate = ctl.orientation == crate::SweepOrientation::Parallel;
        let pieces = pieces(region.loops());
        let c = curves(plane, &pieces)?;
        let bad = || KernelError::Invalid("a path segment has no direction".into());
        let start = path.first().map(crate::PathSeg::start).ok_or_else(|| KernelError::Invalid("empty path".into()))?;
        let end = path.last().map(crate::PathSeg::end).ok_or_else(|| KernelError::Invalid("empty path".into()))?;
        let lens: Vec<f64> = path.iter().map(seg_len).collect();
        let total: f64 = lens.iter().sum();
        if !(total > 1e-9 && total.is_finite()) {
            return Err(KernelError::Invalid("the sweep path has no length".into()));
        }
        let tangent = |s: Option<&crate::PathSeg>| s.and_then(crate::PathSeg::tangents).ok_or_else(bad);
        let (first_t, _) = tangent(path.first())?;
        let (_, last_t) = tangent(path.last())?;
        let closed = end.dist(start) <= 1e-6;
        if closed && ctl.scale != 1.0 {
            return Err(KernelError::Invalid(
                "a sweep with an end scale can't go round a closed path: its last section would have to land on its first".into(),
            ));
        }
        let closing = (closed && last_t.dot(first_t) < (1e-3f64).det_cos()).then_some(first_t);
        let reach = pieces
            .iter()
            .flat_map(|x| (0..=8).map(move |i| x.seg.point_at(f64::from(i) / 8.0)))
            .map(|q| plane.to_world(q).dist(start) * ctl.scale.max(1.0))
            .fold(0.0f64, f64::max);
        let size = 4.0 * (total + reach) + 1.0;
        let law = |u: f64| 1.0 + (ctl.scale - 1.0) * u;
        let n0 = plane.normal().normalized().ok_or_else(|| KernelError::Invalid("profile plane".into()))?;
        // Each run's rails, cut at the corners.
        let rails = run_rails(path, runs, &ctl.rails, closing)?;
        // The map carrying the profile as drawn onto the section where the next run starts, the
        // mitre that run starts from and how far along the path it starts.
        let mut at_start = IDENTITY;
        let mut entry: Option<CornerMitre> = match closing {
            Some(_) if !translate => Some(mitre_of(start, last_t, first_t)?),
            _ => None,
        };
        let mut before = 0.0f64;
        let mut parts: Vec<Brep> = Vec::with_capacity(runs.len());
        let mut inside = Vec::new();
        for (ri, run) in runs.iter().enumerate() {
            let segs = path.get(run.clone()).ok_or_else(|| KernelError::Invalid("path run".into()))?;
            let length: f64 = lens.get(run.clone()).ok_or_else(|| KernelError::Invalid("path run".into()))?.iter().sum();
            let (u0, u1) = (before / total, (before + length) / total);
            let (Some(first), Some(last)) = (segs.first(), segs.last()) else { return Err(KernelError::Invalid("path run".into())) };
            let ((t0, _), (_, t1)) = (first.tangents().ok_or_else(bad)?, last.tangents().ok_or_else(bad)?);
            let (a0, b1) = (first.start(), last.end());
            let normal = affine_turn(&at_start, n0).normalized().ok_or_else(|| KernelError::Invalid("the sweep's section is degenerate".into()))?;
            let pose = Plane::from_normal(a0, normal).ok_or_else(|| KernelError::Invalid("the sweep's section is degenerate".into()))?;
            // The run's own laws on its section at the start: the twist over its length (less the
            // turn back to the orientation direction after a corner), the scale from where the
            // last run left it to where this one ends, the rails from corner to corner.
            let back = match &ctl.orientation {
                crate::SweepOrientation::Stations(stations) if ri > 0 => {
                    let corner = stations.get(ri - 1).and_then(|r| r.last()).zip(stations.get(ri).and_then(|r| r.first()));
                    corner.and_then(|(a, b)| cad_geom::normal_frames::corner_offset(a, b)).ok_or_else(bad)?
                }
                crate::SweepOrientation::Direction(_) if ri > 0 => direction_offset(plane, start, first_t, a0, t0, u0, ctl, &at_start)?,
                _ => 0.0,
            };
            let run_ctl = crate::SweepOptions {
                orientation: match &ctl.orientation {
                    crate::SweepOrientation::Stations(stations) => {
                        crate::SweepOrientation::Stations(vec![stations.get(ri).cloned().ok_or_else(bad)?])
                    }
                    o => o.clone(),
                },
                lean: 0.0,
                twist: ctl.twist * (u1 - u0) - back,
                scale: law(u1) / law(u0),
                rails: rails.get(ri).cloned().unwrap_or_default(),
                rail_fit: ctl.rail_fit,
            };
            // A station per degree the section turns, with the path and the twist.
            let turn: f64 = segs.iter().map(path_turn).sum::<f64>() + run_ctl.twist.abs();
            let n = ((turn / (std::f64::consts::PI / 180.0)).ceil() as usize).clamp(MIN_STATIONS, MAX_STATIONS);
            let (pts, tangents) = run_samples(segs, n, &run_ctl)?;
            let st = crate::sweep_path::controlled_stations(&pose, &pts, &tangents, &[], &run_ctl)?;
            let maps: Vec<Affine> = st
                .iter()
                .map(|s| {
                    let [a, b, cc] = s.m;
                    affine_after(&Affine { m: [p(a), p(b), p(cc)], t: p(s.at - s.apply(a0)) }, &at_start)
                })
                .collect();
            let (Some(&first_map), Some(&end_map)) = (maps.first(), maps.last()) else { return Err(KernelError::Invalid("sweep path".into())) };
            // Each wall is known by its piece's middle at the station half way along the stretch
            // of the run that point keeps between the mitres (the stations are evenly spaced by
            // length): a point standing `s` ahead of the path keeps the stretch `s` back from the
            // run's, as in the plain sweep ([`cornered`]).
            let last_station = maps.len().saturating_sub(1);
            inside.extend(pieces.iter().enumerate().map(|(piece, x)| {
                let q = plane.to_world(x.seg.point_at(0.5));
                let ahead = (affine_apply(&first_map, q) - a0).dot(t0);
                let share = if translate || !(length > 0.0) { 0.5 } else { (0.5 - ahead / length).clamp(0.0, 1.0) };
                let station = match &run_ctl.orientation {
                    crate::SweepOrientation::Stations(runs) => runs.first().and_then(|r| cad_geom::normal_frames::station_at_share(r, share)),
                    _ => Some(((share * last_station as f64).round() as usize).min(last_station)),
                }
                .unwrap_or(last_station);
                Seed { at: affine_apply(maps.get(station).unwrap_or(&end_map), q), piece, exact: false }
            }));
            let mut piece = Brep::sweep_stations(&c, &maps, Ends::Capped).map_err(|e| failed("sweep", e))?;
            let next = match runs.get(ri + 1).and_then(|r| path.get(r.start)) {
                Some(s) => Some(tangent(Some(s))?.0),
                None => closing,
            };
            let exit = next.map(|t2| mitre_of(b1, t1, t2)).transpose()?;
            if !translate {
                // On past each mitre, the run's section there held still, far enough to take
                // every point of it to the mitre's plane.
                let prism = |map: Affine, toward: Vec3, by: f64| -> Result<Brep> {
                    Brep::sweep_stations(&c, &[map, affine_moved(&map, toward * by)], Ends::Capped).map_err(|e| failed("sweep corner", e))
                };
                if let Some(m) = entry {
                    let (fo, fx, fy) = mapped_frame(plane, &first_map);
                    let pre = corner_mitre_lead(fo, fx, fy, &pieces, m, false);
                    let lead = prism(affine_moved(&first_map, t0 * -pre), t0, pre)?;
                    piece = combined(&piece, &lead, solidcraft_smlib::BooleanOp::Union, "sweep corner")?;
                    let cut = mitre_cutter_solid(&mitre_cutter(fo, fx, fy, &pieces, m.at, -t0, -m.normal, m.axis, pre, arc_spec(first)))?;
                    piece = cut_at_corner(&piece, &cut, m.at)?;
                }
                if let Some(m) = exit {
                    let (eo, ex, ey) = mapped_frame(plane, &end_map);
                    let post = corner_mitre_lead(eo, ex, ey, &pieces, m, true);
                    let tail = prism(end_map, t1, post)?;
                    piece = combined(&piece, &tail, solidcraft_smlib::BooleanOp::Union, "sweep corner")?;
                    let cut = mitre_cutter_solid(&mitre_cutter(eo, ex, ey, &pieces, m.at, t1, m.normal, m.axis, post, arc_spec(last)))?;
                    piece = cut_at_corner(&piece, &cut, m.at)?;
                }
            }
            parts.push(piece);
            // The section at the run's end, turned through the corner onto the next run.
            at_start = end_map;
            entry = None;
            if let (Some(_), Some(m), false) = (next, exit, translate) {
                at_start = affine_after(&affine_turned(m.at, m.axis, m.turn), &end_map);
                entry = Some(m);
            }
            before += length;
        }
        let brep = joined_runs(parts)?;
        if closed {
            // Back at the start, the section has to be the profile again (a whole number of its
            // symmetries of twist).
            let to_station = |a: &Affine| {
                let v = |q: [f64; 3]| Vec3::new(q[0], q[1], q[2]);
                crate::sweep_path::Station { at: affine_apply(a, start), m: [v(a.m[0]), v(a.m[1]), v(a.m[2])] }
            };
            for l in region.loops() {
                crate::sweep_path::closing_offset(plane, l, &[to_station(&IDENTITY), to_station(&at_start)])?;
            }
        }
        let body = body_of(brep, "sweep")?;
        let roles = if closed {
            roles(&body, &plane.offset(size * 10.0), None, &[], &inside, false)?
        } else {
            let end_plane = Plane::new(affine_apply(&at_start, plane.origin), affine_turn(&at_start, plane.x), affine_turn(&at_start, plane.y))
                .ok_or_else(|| KernelError::Invalid("the sweep's end section is degenerate".into()))?;
            roles(&body, plane, Some(&end_plane), &seeds(plane, &pieces, |q| q), &inside, false)?
        };
        with_history(body, &roles, &pieces)
    }

    /// After a corner, how far the section at `a0` (the profile carried there by `at_start`) is
    /// turned about its normal (toward the run's direction `t0`) from where the orientation direction's law puts it
    /// (the law of a smooth path from `start`, leaving along `first_t`, `u0` of the way along):
    /// the turn the next run takes back, as a twist. Radians, right-handed about `t0`.
    #[allow(clippy::too_many_arguments)]
    fn direction_offset(
        plane: &Plane,
        start: Vec3,
        first_t: Vec3,
        a0: Vec3,
        t0: Vec3,
        u0: f64,
        ctl: &crate::SweepOptions,
        at_start: &Affine,
    ) -> Result<f64> {
        let law = crate::SweepOptions { twist: ctl.twist * u0, scale: 1.0 + (ctl.scale - 1.0) * u0, rails: Vec::new(), ..ctl.clone() };
        // A two-station path from the start to here with the two directions: the law's section here.
        let st = crate::sweep_path::controlled_stations(plane, &[start, a0], &[first_t, t0], &[], &law)?;
        let want = st.last().map(|s| s.apply(plane.x)).ok_or_else(|| KernelError::Invalid("sweep path".into()))?;
        let have = affine_turn(at_start, plane.x);
        // About the run's direction (the twist's axis, as `controlled_stations` turns about the
        // path where it leaves the profile).
        let axis = t0.normalized().ok_or_else(|| KernelError::Invalid("the sweep's section is degenerate".into()))?;
        let flat = |v: Vec3| (v - axis * v.dot(axis)).normalized();
        let (Some(w), Some(h)) = (flat(want), flat(have)) else {
            return Err(KernelError::Invalid("the profile lies along the sweep path at a corner".into()));
        };
        Ok(w.cross(h).dot(axis).det_atan2(w.dot(h)))
    }

    /// The guide rails cut at the path's corners, one set per run: each rail must turn with the
    /// path there, with a corner of its own in the plane halving the path's corner and by the
    /// same turn about the same axis.
    fn run_rails(
        path: &[crate::PathSeg],
        runs: &[std::ops::Range<usize>],
        rails: &[Vec<Vec3>],
        closing: Option<Vec3>,
    ) -> Result<Vec<Vec<Vec<Vec3>>>> {
        if rails.is_empty() {
            return Ok(vec![Vec::new(); runs.len()]);
        }
        if closing.is_some() {
            return Err(KernelError::Invalid("guide rails can't follow a closed path with corners: a rail runs from the start to the end".into()));
        }
        let refused = |i: usize| {
            KernelError::Invalid(format!(
                "at corner {} of the path the guide rails have to turn with it: each rail needs a corner of its own there, in the plane halving the path's corner and by the same turn",
                i + 1
            ))
        };
        let mut rest: Vec<Vec<Vec3>> = rails.iter().map(|r| crate::sweep_path::clean(r)).collect::<Result<_>>()?;
        let mut out = Vec::with_capacity(runs.len());
        for (ci, w) in runs.windows(2).enumerate() {
            let (Some(a), Some(b)) = (w[0].end.checked_sub(1).and_then(|i| path.get(i)), path.get(w[1].start)) else { return Err(refused(ci)) };
            let ((_, t1), (t2, _)) = (a.tangents().ok_or_else(|| refused(ci))?, b.tangents().ok_or_else(|| refused(ci))?);
            let at = a.end();
            let CornerMitre { normal: m, axis: k, turn, .. } = mitre_of(at, t1, t2)?;
            let mut here = Vec::with_capacity(rest.len());
            for rail in &mut rest {
                let size = rail.windows(2).map(|q| q[0].dist(q[1])).sum::<f64>().max(1e-9);
                let tol = (size * 1e-6).max(1e-6);
                let corner = (1..rail.len().saturating_sub(1)).find(|&j| {
                    let (Some(p), Some(q), Some(r)) = (rail.get(j - 1), rail.get(j), rail.get(j + 1)) else { return false };
                    let (Some(d1), Some(d2)) = ((*q - *p).normalized(), (*r - *q).normalized()) else { return false };
                    (*q - at).dot(m).abs() <= tol
                        && (d1.dot(d2).clamp(-1.0, 1.0).det_acos() - turn).abs() <= 1e-3
                        && d1.cross(d2).normalized().is_some_and(|kr| kr.dot(k) > 1.0 - 1e-6)
                });
                let j = corner.ok_or_else(|| refused(ci))?;
                let tail = rail.split_off(j);
                let mut head = std::mem::replace(rail, tail);
                head.extend(rail.first().copied());
                here.push(head);
            }
            out.push(here);
        }
        out.push(rest);
        Ok(out)
    }

    /// Where the profile's points sit from the path, as a section carries them along it: for
    /// each sampled point of `pieces` on `plane`, its distance ahead of the path's `start` along
    /// the unit direction of travel `t` there, and its distance square to that direction, both
    /// times `scale`. A section that turns with the path (along a smooth run, and through a
    /// corner about the line square to both directions) keeps both, a twist keeps both, and an
    /// end scale grows them by at most its largest scale.
    fn section_offsets(plane: &Plane, pieces: &[Piece], start: Vec3, t: Vec3, scale: f64) -> Vec<(f64, f64)> {
        pieces
            .iter()
            .flat_map(|x| (0..=8).map(move |i| x.seg.point_at(f64::from(i) / 8.0)))
            .map(|q| {
                let d = plane.to_world(q) - start;
                let s = d.dot(t);
                (s * scale, (d - t * s).len() * scale)
            })
            .collect()
    }

    /// How far a run's section is carried straight on past a corner turning by `turn` (`ahead`),
    /// or back before one (else), so that each of its points reaches the plane halving the
    /// corner. A point `s` ahead of the path and `w` from it, the plane's unit normal `m` at half
    /// the turn from the direction of travel `t`: `m · (s t + w) >= s cos(turn / 2) - w sin(turn /
    /// 2)`, so carried on `e` along `t` it reaches the plane once `e >= w tan(turn / 2) - s` (and
    /// back before the corner once `e >= w tan(turn / 2) + s`). A profile square to the path has
    /// `s = 0`: its reach times the tangent of half the turn; one standing at a slant to the path
    /// reaches across the mitre by its slant as well. A little further than the farthest point,
    /// so the cut back runs through the walls, never along the run's own end.
    fn mitre_lead(offsets: &[(f64, f64)], reach: f64, turn: f64, ahead: bool) -> f64 {
        let k = (turn * 0.5).det_tan();
        let need = offsets.iter().map(|(s, w)| w * k + if ahead { -s } else { *s }).fold(0.0f64, f64::max);
        need * 1.1 + reach * 1e-3 + 1e-6
    }

    /// The plane halving the corner at `at` from direction `t1` to `t2` (its unit normal, corner
    /// axis, binormal, half-turn cosine, and turn); a path that turns back on itself has none.
    fn mitre_of(at: Vec3, t1: Vec3, t2: Vec3) -> Result<CornerMitre> {
        let turn = t1.dot(t2).clamp(-1.0, 1.0).det_acos();
        if turn > std::f64::consts::PI - 1e-3 {
            return Err(KernelError::Invalid("the path turns back on itself at a corner".into()));
        }
        let normal = (t1 + t2).normalized().ok_or_else(|| KernelError::Invalid("path corner".into()))?;
        let axis = t1.cross(t2).normalized().ok_or_else(|| KernelError::Invalid("path corner".into()))?;
        let binormal = normal.cross(axis);
        let cos_half = t1.dot(normal).max(1e-6);
        Ok(CornerMitre { at, normal, axis, binormal, cos_half, turn })
    }

    /// Whether the piece goes to SMLib as its halves ([`unfolded`]): one Bézier whose control
    /// polygon turns back on itself.
    fn goes_in_halves(plane: &Plane, x: &Piece) -> Result<bool> {
        let Curve::Nurbs { degree, points, knots } = curve(plane, &x.seg)? else { return Ok(false) };
        Ok(points.len() == degree + 1 && knots.len() == 2 * (degree + 1) && turns_back(&points))
    }

    /// Which pieces of a loft's `sections` go to the skin joined to the piece before them, as
    /// one B-spline: the pieces' own [`Piece::joins_previous`] (the sections' matched runs of one
    /// drawn curve, #17014), the same in every section.
    ///
    /// What is SMLib's stays here: a piece that goes in as its halves ([`unfolded`]) joins
    /// nothing, and a closed run that in any section turns back on itself where it meets its own
    /// start is broken half-way round, as an extrusion's is ([`broken_at_seams`]).
    fn loft_joins(sections: &[(Plane, Vec<Piece>)]) -> Result<Vec<bool>> {
        let mut joins: Vec<bool> = sections.first().map(|(_, ps)| ps.iter().map(|x| x.joins_previous).collect()).unwrap_or_default();
        if !joins.contains(&true) {
            return Ok(joins);
        }
        for (plane, pieces) in sections {
            for (i, x) in pieces.iter().enumerate() {
                if goes_in_halves(plane, x)? {
                    joins.iter_mut().skip(i).take(2).for_each(|joined| *joined = false);
                }
            }
        }
        for (plane, pieces) in sections {
            let flagged: Vec<Piece> = pieces.iter().zip(&joins).map(|(x, joined)| Piece { joins_previous: *joined, ..x.clone() }).collect();
            for (joined, x) in joins.iter_mut().zip(broken_at_seams(plane, &flagged)?) {
                *joined = x.joins_previous;
            }
        }
        Ok(joins)
    }

    /// The curves of a loft's `sections` for the skin. Given as raw pieces (`runs` false), one
    /// curve for each piece. Given as matched runs (`runs`), one B-spline for each run of joined
    /// pieces ([`loft_joins`]) by solidcore's runs (`solidcore_ops::sweep::loft_runs`): every
    /// section's run joined at the speed its pieces meet with, the tangent joints between runs
    /// made tangent across the sections, and the runs of a column on one knot vector, knots that
    /// nearly agree shared. A run of one piece left as given is as [`curves`] makes it.
    ///
    /// What is SMLib's stays here too: a column of single pieces made tangent at a joint (its
    /// pieces at twice their degree) whose control polygon in any section still turns back by
    /// more than [`UNFOLD_TURN`] goes in as given, each piece as [`curves`] makes it (in halves,
    /// [`unfolded`]), and its joint stays as the pieces meet. A piece that goes in as its halves
    /// is a column of its own ([`loft_joins`]), and recomposed with one end free it is one Bézier
    /// at twice its degree, whose control polygon can turn back past SMLib's 170°.
    fn loft_section_curves(sections: &[(Plane, Vec<Piece>)], runs: bool) -> Result<Vec<Vec<Curve>>> {
        let alone = |ps: &[Piece]| -> Vec<Piece> { ps.iter().map(|x| Piece { joins_previous: false, ..x.clone() }).collect() };
        if !runs {
            return sections.iter().map(|(pl, ps)| curves(pl, &alone(ps))).collect();
        }
        let runs = section_runs(sections)?;
        let folds = |r: &solidcore_ops::sweep::LoftRun| {
            r.given.is_none() && matches!(ops_nurbs(r.curve.clone()), Curve::Nurbs { points, .. } if turns_back(&points))
        };
        let columns = runs.first().map_or(0, Vec::len);
        let as_given: Vec<bool> = (0..columns)
            .map(|k| {
                let column: Vec<&solidcore_ops::sweep::LoftRun> = runs.iter().filter_map(|s| s.get(k)).collect();
                column.iter().all(|r| r.pieces.len() == 1) && column.iter().any(|r| folds(r))
            })
            .collect();
        sections
            .iter()
            .zip(runs)
            .map(|((pl, ps), runs)| {
                let mut out = Vec::with_capacity(runs.len());
                for (k, r) in runs.into_iter().enumerate() {
                    let given = r.given.or_else(|| r.pieces.first().copied().filter(|_| as_given.get(k).copied().unwrap_or(false)));
                    match given.and_then(|i| ps.get(i)) {
                        Some(x) => out.extend(curves(pl, &alone(std::slice::from_ref(x)))?),
                        None => out.push(ops_nurbs(r.curve)),
                    }
                }
                Ok(out)
            })
            .collect()
    }

    /// The runs of a loft's `sections` (matched, their pieces' [`Piece::joins_previous`] saying
    /// which come from one drawn curve), by solidcore (`solidcore_ops::sweep::loft_runs`).
    fn section_runs(sections: &[(Plane, Vec<Piece>)]) -> Result<Vec<Vec<solidcore_ops::sweep::LoftRun>>> {
        let joins = loft_joins(sections)?;
        let given = sections
            .iter()
            .map(|(pl, ps)| {
                let pieces = ps
                    .iter()
                    .map(|x| Ok(crate::loft_rails::loft_curve(&crate::loft_rails::nurbs(&crate::freeform::segment(pl, &x.seg)?.0)?)))
                    .collect::<Result<Vec<_>>>()?;
                Ok(solidcore_ops::sweep::LoftRunSection { pieces, joins: joins.clone() })
            })
            .collect::<Result<Vec<_>>>()?;
        solidcore_ops::sweep::loft_runs(&given, true, true, true).map_err(|e| KernelError::Failed(format!("loft: the sections' curves: {e}")))
    }

    /// The sections as the rails' loft takes them: with `runs`, each run of one drawn curve one
    /// curve ([`section_runs`]); otherwise each piece a curve of its own ([`matched`]).
    fn rail_sections(sections: &[(Plane, Vec<Piece>)], runs: bool) -> Result<Vec<crate::loft_rails::Section>> {
        if !runs {
            return matched(sections);
        }
        sections
            .iter()
            .zip(section_runs(sections)?)
            .map(|((pl, ps), runs)| {
                let numbers = runs
                    .iter()
                    .map(|r| {
                        r.pieces
                            .iter()
                            .filter_map(|i| ps.get(*i))
                            .flat_map(|x| x.numbers.iter().copied())
                            .collect::<BTreeSet<usize>>()
                            .into_iter()
                            .collect()
                    })
                    .collect();
                let pieces = runs.iter().map(|r| r.pieces.len()).collect();
                let curves = runs.into_iter().map(|r| crate::loft_rails::curve_n(r.curve)).collect();
                Ok(crate::loft_rails::Section { plane: Some(*pl), curves, numbers, segs: ps.iter().map(|x| x.seg).collect(), pieces })
            })
            .collect()
    }

    /// Ruled between two sections, else smooth through them (cubic from four).
    fn loft_degree(sections: usize) -> u32 {
        match sections {
            0..=2 => 1,
            3 => 2,
            _ => 3,
        }
    }

    /// A loft through `sections` (each a closed loop of pieces, all re-split to the same count
    /// and lined up), `first` the index of the section given first (its cap is the start cap),
    /// every piece a curve of its own: the loft of pieces given without their drawn curves.
    pub(crate) fn loft(sections: &[(Plane, Vec<Piece>)], first: usize) -> Result<Body> {
        loft_through(
            sections,
            first,
            &loft_section_curves(sections, false)?,
            loft_degree(sections.len()),
            PLAIN_ENDS,
            false,
            matched_turns(Default::default()),
        )
    }

    /// [`loft`] where the pieces' [`Piece::joins_previous`] are the sections' matched runs of one
    /// drawn curve (#17014): each run goes to the skin as one curve, joined at the speed its
    /// pieces meet with, so the walls are as smooth as the sections. `leaves` say how it leaves
    /// its first section and arrives at its last, in the order the sections are given here
    /// (#16528); both at their default, it is the loft without them. `connected` says the
    /// sections' starts are a connector's points: the skin keeps them ([`loft_through`]).
    /// `options` as [`loft_through`] takes them.
    pub(crate) fn loft_joined(
        sections: &[(Plane, Vec<Piece>)],
        first: usize,
        leaves: [solidcore_ops::sweep::LoftLeave; 2],
        ends: [solidcore_ops::sweep::LoftEnd; 2],
        connected: bool,
        options: solidcore_ops::sweep::LoftOptions,
    ) -> Result<Body> {
        let (curves, degree) = joined_skin(sections)?;
        loft_through(sections, first, &curves, degree, (leaves, ends), connected, matched_turns(options))
    }

    /// `options` for sections matched here: one whose plane turns from the one before keeps the
    /// start it was matched with.
    fn matched_turns(options: solidcore_ops::sweep::LoftOptions) -> solidcore_ops::sweep::LoftOptions {
        solidcore_ops::sweep::LoftOptions { turns_matched: true, ..options }
    }

    /// The curves [`loft_joined`] skins `sections` through, and the degree across them.
    fn joined_skin(sections: &[(Plane, Vec<Piece>)]) -> Result<(Vec<Vec<Curve>>, u32)> {
        Ok((loft_section_curves(sections, true)?, loft_degree(sections.len())))
    }

    /// What the loft [`loft_joined`] builds through `sections` does where it leaves its first
    /// section and arrives at its last, with no end condition (#16528): solidcore's frames
    /// (`solidcore_ops::sweep::loft_end_frames`) at the middle of each end section's first curve
    /// as the skin takes it, in the order of `sections`.
    pub(crate) fn loft_joined_end_frames(sections: &[(Plane, Vec<Piece>)], homogeneous_spacing: bool) -> Result<[crate::LoftEndFrame; 2]> {
        let (curves, degree) = joined_skin(sections)?;
        let middle = solidcore_ops::sweep::LoftEndAt { curve: 0, fraction: 0.5 };
        let frames = solidcore_ops::sweep::loft_end_frames(&curves, degree, true, [middle; 2], homogeneous_spacing)
            .map_err(|e| KernelError::Failed(format!("loft end frames: {e}")))?;
        Ok(frames.map(crate::loft_shape::end_frame))
    }

    /// Both ends of a loft as the skin without conditions leaves them, only passing through
    /// their sections.
    const PLAIN_ENDS: ([solidcore_ops::sweep::LoftLeave; 2], [solidcore_ops::sweep::LoftEnd; 2]) = (
        [solidcore_ops::sweep::LoftLeave { angle: 0.0, strength: 1.0 }, solidcore_ops::sweep::LoftLeave { angle: 0.0, strength: 1.0 }],
        [solidcore_ops::sweep::LoftEnd::Free; 2],
    );

    /// [`loft`] with every piece a curve of its own, whatever its [`Piece::joins_previous`] says:
    /// what a loft through joined pieces is measured against.
    #[cfg(test)]
    pub(crate) fn loft_piece_by_piece(sections: &[(Plane, Vec<Piece>)], first: usize) -> Result<Body> {
        loft_through(
            sections,
            first,
            &loft_section_curves(sections, false)?,
            loft_degree(sections.len()),
            PLAIN_ENDS,
            false,
            matched_turns(Default::default()),
        )
    }

    /// Whether a curve [`loft_joined`] gives the skin for `sections` has a control polygon that
    /// turns back by more than [`UNFOLD_TURN`].
    #[cfg(test)]
    pub(crate) fn loft_joined_turns_back(sections: &[(Plane, Vec<Piece>)]) -> Result<bool> {
        Ok(loft_section_curves(sections, true)?.iter().flatten().any(|c| matches!(c, Curve::Nurbs { points, .. } if turns_back(points))))
    }

    /// The loft skinned through `curves` (the sections', or with stations between them), `degree`
    /// across them; `sections` and `first` as [`loft`] takes them name the faces. With `leaves`
    /// not both at their default (in the order of `curves`), solidcore conditions both ends
    /// against the skin without them (`solidcore_ops::sweep::loft_leaving`, #16528); its refusal
    /// of an end names the end as the app gave it (`first` says whether the loft runs last
    /// section first). With `connected` (the sections' pairing pinned by connectors) the skin
    /// keeps every section's start, as with `leaves`; without, `options` say what becomes of the
    /// start of a section whose plane turns from the one before. With `ends` not both free
    /// (#20545; `leaves` then at their default and no connectors), solidcore's skin square to the
    /// end sections' planes, cubic across them, or quartic for an end fixing three derivatives
    /// (`solidcore_ops::sweep::loft_with_ends`).
    /// `options` say how the sections are spaced and, in the plain skin, whether each full circle
    /// is lined up with the circle before; the other skins keep every start as it is.
    ///
    /// A loft spaced by points on its sections that is not sound gives way to the older spacing's
    /// where that one is ([`first_sound`]). A wall that runs through itself is made again (#38194)
    /// only where the loft was given with that wall before, or neither spacing's is sound: a sound
    /// loft of either spacing is never replaced by one made again.
    fn loft_through(
        sections: &[(Plane, Vec<Piece>)],
        first: usize,
        curves: &[Vec<Curve>],
        degree: u32,
        (leaves, ends): ([solidcore_ops::sweep::LoftLeave; 2], [solidcore_ops::sweep::LoftEnd; 2]),
        connected: bool,
        options: solidcore_ops::sweep::LoftOptions,
    ) -> Result<Body> {
        let build = |homogeneous_spacing, walls| {
            let options = solidcore_ops::sweep::LoftOptions { homogeneous_spacing, walls, ..options };
            loft_through_spaced(sections, first, curves, degree, (leaves, ends), connected, options)
        };
        if options.homogeneous_spacing || !curves_spacing_matters(curves) {
            return Ok(build(options.homogeneous_spacing, LoftWalls::MadeAgain)?);
        }
        // The check does not see a solid that is inside out. Of every loft that is asked by a
        // ray first, which costs little; one taken instead always has its volume measured. Nor
        // does it see walls that pass through each other, so that one must also have its sections
        // and not cross itself.
        let surely =
            |b: &Body| Ok(passes_its_check(b)? && b.has_positive_volume() && has_its_sections(b, sections)? && !passes_through_itself(b, sections));
        let sound = |b: &Body| Ok(passes_its_check(b)? && !b.is_inside_out());
        let unless_wall_folds = |homogeneous| match build(homogeneous, LoftWalls::Refused) {
            Err(LoftFailed::Other(e @ KernelError::Stopped(_))) => Err(e),
            Err(LoftFailed::WallsCross(_)) => Ok(None),
            made => Ok(Some(made.map_err(KernelError::from))),
        };
        let natural = match unless_wall_folds(false)? {
            Some(Ok(b)) if unless_stopped(sound(&b))? => return Ok(b),
            natural => natural,
        };
        // The older spacing's, unless the first was given with its wall through itself: that one is
        // made again before the spacing is changed.
        let given = || match build(false, LoftWalls::AsTheyAre) {
            Err(LoftFailed::Other(e @ KernelError::Stopped(_))) => Err(e),
            Ok(folded) => unless_stopped(sound(&folded)),
            Err(_) => Ok(false),
        };
        let other = match unless_wall_folds(true)? {
            Some(Ok(b)) if !(natural.is_none() && given()?) && unless_stopped(surely(&b))? => return Ok(b),
            other => other,
        };
        // Neither will do as it is: a wall that runs through itself is made again.
        let (natural_made, other_made) = (std::cell::Cell::new(natural), std::cell::Cell::new(other));
        let again = |homogeneous| {
            let made = if homogeneous { &other_made } else { &natural_made };
            made.take().unwrap_or_else(|| build(homogeneous, LoftWalls::MadeAgain).map_err(KernelError::from))
        };
        first_sound(again, sound, surely)
    }

    /// `answer`, with an error as no; a stop is no answer.
    fn unless_stopped(answer: Result<bool>) -> Result<bool> {
        match answer {
            Err(e @ KernelError::Stopped(_)) => Err(e),
            answer => Ok(answer.unwrap_or(false)),
        }
    }

    /// Whether `body`, a loft through `sections`, has its material where they are: a point inside
    /// each of them, moved off its plane by [`BESIDE_SECTION`], is in the body on both sides of an
    /// inner section and on one side of the first and the last.
    fn has_its_sections(body: &Body, sections: &[(Plane, Vec<Piece>)]) -> Result<bool> {
        let mut beside = Vec::new();
        for (plane, pieces) in sections {
            let outer = Loop2 { segs: pieces.iter().map(|x| x.seg).collect() };
            let inside = crate::surfaces::patch_region(plane, &Region2 { outer, holes: Vec::new() })?.point_inside_face(0)?;
            let off = plane.normal() * BESIDE_SECTION;
            beside.extend([inside - off, inside + off]);
        }
        let classes = body.classify_points(&beside)?;
        let last = sections.len().saturating_sub(1);
        Ok(classes.chunks(2).enumerate().all(|(i, sides)| {
            let within = sides.iter().filter(|c| matches!(c, crate::PointClass::Inside)).count();
            within == if i == 0 || i == last { 1 } else { 2 }
        }))
    }

    /// Whether `body`, a loft through `sections`, passes through itself: an edge runs through a
    /// face it is not on, or a cut at one of [`CUTS`] planes between two sections shows its walls
    /// cross or run the wrong way round. A body that cannot be told of counts as one that does.
    fn passes_through_itself(body: &Body, sections: &[(Plane, Vec<Piece>)]) -> bool {
        let planes: Vec<Plane> = sections.iter().map(|(plane, _)| *plane).collect();
        !matches!(crate::validity::crossing(body), Ok(None)) || !matches!(crate::validity::crosses_between(body, &planes, CUTS), Ok(false))
    }

    /// How many planes between two sections [`passes_through_itself`] cuts at. Of 40 lofts whose
    /// walls cross, the shortest crossing went through a twentieth of the way between two; a wall
    /// that turns back is cut as often between its turns.
    const CUTS: u32 = 24;

    /// How far beside a section's plane (mm) [`has_its_sections`] looks: well over the tolerance a
    /// point on a face is taken at, and little beside the distance between two sections.
    const BESIDE_SECTION: f64 = 1e-3;

    /// Whether how a loft's sections are spaced ([`crate::LoftShape::homogeneous_spacing`]) can
    /// change it: at least three of them, and a curve with weights.
    fn curves_spacing_matters(sections: &[Vec<Curve>]) -> bool {
        sections.len() > 2
            && sections.iter().flatten().any(|c| match c {
                Curve::Line { .. } => false,
                Curve::Nurbs { points, .. } => points.iter().any(|q| (q[3] - 1.0).abs() > 1e-12),
                _ => true,
            })
    }

    /// The loft `build` makes with its sections spaced by points on them, or, where that fails or
    /// is not `sound`, by their homogeneous control points as before #33625, if that one is
    /// `surely` sound. Neither spacing is right for every loft: between sections of very different
    /// curves or distances one can fold a wall, or give the skin a weight that is not positive,
    /// where the other does not. With neither sound, what the first gave, or its error. A stop is
    /// no answer, and ends both.
    pub(crate) fn first_sound<T>(
        build: impl Fn(bool) -> Result<T>,
        sound: impl Fn(&T) -> Result<bool>,
        surely: impl Fn(&T) -> Result<bool>,
    ) -> Result<T> {
        let made = match build(false) {
            Err(e @ KernelError::Stopped(_)) => return Err(e),
            Ok(made) if unless_stopped(sound(&made))? => return Ok(made),
            made => made,
        };
        match build(true) {
            Err(e @ KernelError::Stopped(_)) => Err(e),
            Ok(other) if unless_stopped(surely(&other))? => Ok(other),
            _ => made,
        }
    }

    /// Whether the kernel's check passes `body`. It is kept with the body
    /// ([`crate::validation::failing_check`]), so the feature's end doesn't run it again.
    fn passes_its_check(body: &Body) -> Result<bool> {
        Ok(!matches!(crate::validation::failing_check(body)?, solidcraft_kernel_api::Checked::Failed(_)))
    }

    /// Why [`loft_through_spaced`] made no loft.
    enum LoftFailed {
        /// Its walls run through each other or themselves.
        WallsCross(KernelError),
        Other(KernelError),
    }

    impl LoftFailed {
        fn of(walls_cross: bool, said: KernelError) -> Self {
            if walls_cross { Self::WallsCross(said) } else { Self::Other(said) }
        }
    }

    impl From<KernelError> for LoftFailed {
        fn from(e: KernelError) -> Self {
            Self::Other(e)
        }
    }

    impl From<LoftFailed> for KernelError {
        fn from(e: LoftFailed) -> Self {
            match e {
                LoftFailed::WallsCross(e) | LoftFailed::Other(e) => e,
            }
        }
    }

    /// [`loft_through`] with its sections spaced as `options` says, and what becomes of a wall
    /// that runs through itself as its `walls` says.
    #[allow(clippy::too_many_arguments)]
    fn loft_through_spaced(
        sections: &[(Plane, Vec<Piece>)],
        first: usize,
        curves: &[Vec<Curve>],
        degree: u32,
        (leaves, ends): ([solidcore_ops::sweep::LoftLeave; 2], [solidcore_ops::sweep::LoftEnd; 2]),
        connected: bool,
        options: solidcore_ops::sweep::LoftOptions,
    ) -> std::result::Result<Body, LoftFailed> {
        if ends != [solidcore_ops::sweep::LoftEnd::Free; 2] {
            let made =
                crate::watch::under_stop(|| solidcore_ops::sweep::loft_with_ends(curves, true, ends, options.homogeneous_spacing)).map_err(|e| {
                    let cross = solidcore_ops::sweep::is_walls_cross(&e);
                    let said = match e {
                        solidcore_ops::Error::Argument => KernelError::Invalid("loft: a section or an end refused".into()),
                        e => crate::loft_shape::ends_refused(e, ends, first != 0),
                    };
                    LoftFailed::of(cross, said)
                })?;
            let (record, _) = made.to_record().map_err(|e| KernelError::Failed(format!("loft: {e}")))?;
            return Ok(loft_roles(body_from_record(&record, "loft")?, sections, first)?);
        }
        if !connected && leaves.iter().all(solidcore_ops::sweep::LoftLeave::is_default) {
            let brep = Brep::loft_with(curves, degree, true, options).map_err(|e| {
                let cross = matches!(&e, solidcraft_smlib::Error::Rejected { reason, .. } if *reason == solidcore_ops::sweep::WALLS_CROSS);
                LoftFailed::of(cross, failed("loft", e))
            })?;
            return Ok(loft_roles(body_of(brep, "loft")?, sections, first)?);
        }
        // (under the job's stop: a dialog's preview left behind stops in the check that the walls
        // do not fold, which can take seconds to refuse them, #28187)
        let made = crate::watch::under_stop(|| {
            solidcore_ops::sweep::loft_leaving_with(curves, degree, true, leaves, options.homogeneous_spacing, options.walls)
        })
        .map_err(|e| {
            let said = crate::loft_shape::leave_refused(&e, first != 0).unwrap_or_else(|| KernelError::Failed(format!("loft: {e}")));
            LoftFailed::of(solidcore_ops::sweep::is_walls_cross(&e), said)
        })?;
        let (record, _) = made.to_record().map_err(|e| KernelError::Failed(format!("loft: {e}")))?;
        Ok(loft_roles(body_from_record(&record, "loft")?, sections, first)?)
    }

    /// The section curves [`loft`] skins (each piece a curve of its own), section by section:
    /// what another kernel lofts.
    #[cfg(feature = "backend-occt")]
    pub(crate) fn loft_curves_of(sections: &[(Plane, Vec<Piece>)]) -> Result<Vec<Vec<Curve>>> {
        loft_section_curves(sections, false)
    }

    /// `body`, another kernel's loft of [`loft_curves_of`], with the roles and history [`loft`]
    /// gives its own.
    #[cfg(feature = "backend-occt")]
    pub(crate) fn name_loft(body: Body, sections: &[(Plane, Vec<Piece>)], first: usize) -> Result<Body> {
        loft_roles(body, sections, first)
    }

    /// `body`, a loft through `sections` (`first` as [`loft`] takes it), with the roles and the
    /// history its faces and walls have.
    fn loft_roles(body: Body, sections: &[(Plane, Vec<Piece>)], first: usize) -> Result<Body> {
        let (Some((start, lead)), Some(last)) = (sections.get(first), sections.get(if first == 0 { sections.len().saturating_sub(1) } else { 0 }))
        else {
            return Err(KernelError::Invalid("loft sections".into()));
        };
        // Each wall comes from its column's segments in every section.
        let columns: Vec<Piece> = lead
            .iter()
            .enumerate()
            .map(|(i, x)| {
                let mut all: BTreeSet<usize> = BTreeSet::new();
                for (_, ps) in sections {
                    if let Some(q) = ps.get(i) {
                        all.extend(q.numbers.iter().copied());
                    }
                }
                Piece { seg: x.seg, numbers: all.into_iter().collect(), drawn: x.drawn, joins_previous: false }
            })
            .collect();
        let roles = roles(&body, start, Some(&last.0), &seeds(start, &columns, |q| q), &[], false)?;
        with_history(body, &roles, &columns)
    }

    /// [`loft_roles`] of a loft whose skin says which columns of its rows each face runs along
    /// (`faces`, in the body's order; none for a cap). A wall comes from its columns' segments in
    /// every section (`numbers`, by column), also a part of one that reaches no section. The caps
    /// are told as [`loft_roles`] tells them.
    fn loft_roles_by_column(
        body: Body,
        sections: &[(Plane, Vec<Piece>)],
        first: usize,
        faces: &[&Vec<usize>],
        numbers: &[Vec<usize>],
    ) -> Result<Body> {
        let (Some((start, lead)), Some(last)) = (sections.get(first), sections.get(if first == 0 { sections.len().saturating_sub(1) } else { 0 }))
        else {
            return Err(KernelError::Invalid("loft sections".into()));
        };
        let roles = roles(&body, start, Some(&last.0), &seeds(start, lead, |q| q), &[], false)?;
        if roles.len() != faces.len() {
            return Err(KernelError::Failed(format!("loft history: {} faces, {} of the skin", roles.len(), faces.len())));
        }
        let named = roles
            .iter()
            .zip(faces)
            .map(|(role, columns)| match role {
                _ if !columns.is_empty() => record::profile(columns.iter().filter_map(|k| numbers.get(*k)).flatten()),
                Role::Start => record::cap(false),
                Role::End => record::cap(true),
                Role::Wall(_) | Role::Unknown => record::generated(Vec::new()),
            })
            .collect();
        Ok(record::attach(body, &[], Some(named), &[]))
    }

    /// The curves of a loft through `sections` (as [`loft`] takes them) guided by one or two
    /// `rails` (polylines from the first section to the last, through every section's curve), each
    /// section's and each station's in loft order, for [`loft_curves`] to skin. Stations follow the
    /// law [`crate::loft_rails::railed`] gives a loft's rails: between each two sections they are
    /// the plain loft there moved so that the points the rails guide land on the rails. The
    /// sections' curves are brought to one form there, so a line pairs with an arc (#12512).
    /// `reversed` as [`crate::loft_rails::railed`] takes it, and `homogeneous_spacing` as [`crate::LoftShape::homogeneous_spacing`].
    pub(crate) fn rail_curves(
        sections: &[(Plane, Vec<Piece>)],
        reversed: bool,
        rails: &[Vec<Vec3>],
        fit: crate::RailFit,
        runs: bool,
        homogeneous_spacing: bool,
    ) -> Result<crate::loft_rails::RailedRows> {
        if rails.is_empty() || rails.len() > 2 {
            return Err(KernelError::Invalid("a loft takes one or two guide rails".into()));
        }
        let secs = rail_sections(sections, runs)?;
        crate::loft_rails::railed_with_contacts(&secs, true, reversed, rails, fit, homogeneous_spacing)
    }

    /// A railed loft's row curve (homogeneous control points `[x w, y w, z w, w]`) as SMLib takes
    /// it: each point's coordinates with its weight, the degree and knots as they are.
    fn rows_curve(c: &solidcraft_geom::bspline::CurveN<4>) -> Curve {
        let points = c.ctrl.iter().map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3], h[3]]).collect();
        Curve::Nurbs { degree: c.degree, points, knots: c.knots.clone() }
    }

    /// The railed loft through `sections` (as [`loft`] takes them) skinned through `all`
    /// ([`rail_curves`]), cubic across them: the railed loft. `connected` as [`loft_joined`]
    /// takes it; `ends` (in the order of `all`) as [`loft_through`] takes them: both free, the
    /// railed loft as it always was.
    pub(crate) fn loft_curves(
        sections: &[(Plane, Vec<Piece>)],
        first: usize,
        all: &crate::loft_rails::RailedRows,
        connected: bool,
        ends: [solidcore_ops::sweep::LoftEnd; 2],
        homogeneous_spacing: bool,
    ) -> Result<Body> {
        all.refuse_crossed(loft_through_rows(sections, first, all, connected, ends, homogeneous_spacing), false)
    }

    /// [`loft_curves`], not asked whether its walls run through each other.
    fn loft_through_rows(
        sections: &[(Plane, Vec<Piece>)],
        first: usize,
        all: &crate::loft_rails::RailedRows,
        connected: bool,
        ends: [solidcore_ops::sweep::LoftEnd; 2],
        homogeneous_spacing: bool,
    ) -> Result<Body> {
        if !all.contacts.is_empty() {
            let rows: Vec<Vec<_>> = all.curves.iter().map(|row| row.iter().map(crate::loft_rails::loft_curve).collect()).collect();
            let how = RailLoft { cap: true, ends, homogeneous_spacing, ..RailLoft::relative(1e-4) };
            let (skin, columns) =
                crate::watch::under_stop(|| solidcore_ops::sweep::railed::skin_rail_stations(&rows, &all.contacts, &how, PLAIN_ENDS.0))
                    .map_err(|e| crate::body::ops_failure("loft", e))?;
            let (record, _) = skin.to_record().map_err(|e| crate::body::ops_failure("loft", e))?;
            let (body, from) = body_from_record_ordered(&record, "loft")?;
            // Each face's columns, in the body's order.
            let faces: Option<Vec<&Vec<usize>>> =
                columns.as_ref().zip(from).and_then(|(columns, from)| from.into_iter().map(|face| columns.get(face)).collect());
            return match faces {
                Some(faces) => loft_roles_by_column(body, sections, first, &faces, &all.numbers),
                // A skin the kernel did not trace: only the walls on the first section are told.
                None => {
                    log::warn!(target: "smlib", "loft history: the skin does not say its walls' columns, so those past a contact have no name");
                    loft_roles(body, sections, first)
                }
            };
        }
        let curves: Vec<Vec<_>> = all.curves.iter().map(|row| row.iter().map(rows_curve).collect()).collect();
        let options = solidcore_ops::sweep::LoftOptions { homogeneous_spacing, ..Default::default() };
        loft_through(sections, first, &curves, 3, (PLAIN_ENDS.0, ends), connected, options)
    }

    /// The loft through `sections` (as [`loft`] takes them) guided by 3…16 `rails`: solidcore's
    /// ([`railed_skin_with_ends`]), capped into a solid, leaving its ends as `ends` say (in the
    /// order of `sections`; both free, as it always did). With `runs`, each run of one drawn
    /// curve is one curve of the skin ([`rail_sections`]), as along one or two rails.
    pub(crate) fn loft_many_rails(
        sections: &[(Plane, Vec<Piece>)],
        first: usize,
        rails: &[Vec<Vec3>],
        fit: crate::RailFit,
        runs: bool,
        ends: [solidcore_ops::sweep::LoftEnd; 2],
        homogeneous_spacing: bool,
    ) -> Result<Body> {
        let skin = railed_skin_with_ends(&skin_sections(&rail_sections(sections, runs)?)?, rails, fit, true, ends, homogeneous_spacing)?;
        loft_roles(body_from_record(&skin, "loft")?, sections, first)
    }

    /// The loft through `sections` (as [`loft`] takes them, each on the plane it was drawn on)
    /// that follows `centerline`: solidcore's
    /// ([`solidcore_ops::sweep::centerline::loft_centerline`]), capped into a solid. The
    /// sections' curves are brought to one form first, as a loft along rails brings them.
    pub(crate) fn loft_centerline(
        sections: &[(Plane, Vec<Piece>)],
        first: usize,
        centerline: &[solidcore_ops::sweep::controlled::Piece],
        homogeneous_spacing: bool,
    ) -> Result<Body> {
        let planar = skin_sections(&matched(sections)?)?
            .into_iter()
            .map(|s| {
                let (origin, normal) = s.plane.ok_or_else(|| KernelError::Invalid("a loft section without a plane".into()))?;
                Ok(solidcore_ops::sweep::railed::RailSection { origin, normal, curves: s.curves })
            })
            .collect::<Result<Vec<_>>>()?;
        let skin = solidcore_ops::sweep::centerline::loft_centerline(&planar, centerline, true, homogeneous_spacing)
            .map_err(|e| KernelError::Invalid(e.to_string()))?;
        let (record, _) = skin.to_record().map_err(|e| KernelError::Invalid(e.to_string()))?;
        loft_roles(body_from_record(&record, "loft")?, sections, first)
    }

    /// Refused unless a loft has 1…[`crate::MAX_LOFT_RAILS`] guide rails.
    pub(crate) fn check_rail_count(n: usize) -> Result<()> {
        let most = crate::MAX_LOFT_RAILS;
        if (1..=most).contains(&n) { Ok(()) } else { Err(KernelError::Invalid(format!("a loft takes 1…{most} guide rails"))) }
    }

    /// The solidcore loft through `sections` (each a plane's origin and normal with its curves,
    /// paired as solidcore takes them) guided by 3…16 `rails` (each a polyline through every
    /// section), as its record: capped into a solid, or an open skin. Its guided edges are
    /// certified within 10⁻⁴ of the loft's size (at least 10⁻⁶, solidcore's relative tolerance),
    /// the rule the one or two rails' loft uses too; the rails pass through every section, so
    /// their points stand for the loft's.
    pub(crate) fn railed_skin(
        sections: &[SkinSection],
        rails: &[Vec<Vec3>],
        fit: crate::RailFit,
        cap: bool,
        homogeneous_spacing: bool,
    ) -> Result<solidcore_record::brep::Brep> {
        railed_skin_with_ends(sections, rails, fit, cap, [solidcore_ops::sweep::LoftEnd::Free; 2], homogeneous_spacing)
    }

    /// [`railed_skin`] leaving its first section and arriving at its last as `ends` say
    /// (`solidcore_ops::sweep::railed::RailLoft::ends`): square or drafted ends need planar end
    /// sections, and the guided edges are certified as without them.
    pub(crate) fn railed_skin_with_ends(
        sections: &[SkinSection],
        rails: &[Vec<Vec3>],
        fit: crate::RailFit,
        cap: bool,
        ends: [solidcore_ops::sweep::LoftEnd; 2],
        homogeneous_spacing: bool,
    ) -> Result<solidcore_record::brep::Brep> {
        check_rail_count(rails.len())?;
        let rail_curves: Vec<SkinCurve> = rails
            .iter()
            .map(|r| {
                let points: Vec<[f64; 3]> = r.iter().map(|p| [p.x, p.y, p.z]).collect();
                solidcore_ops::sweep::railed::polyline_rail(&points).map_err(|e| KernelError::Invalid(e.to_string()))
            })
            .collect::<Result<_>>()?;
        let how = RailLoft {
            fit: match fit {
                crate::RailFit::Scale | crate::RailFit::LeaningWarp => SkinFit::Scale,
                crate::RailFit::Stretch => SkinFit::Stretch,
            },
            cap,
            ends,
            leaning_warp: fit == crate::RailFit::LeaningWarp,
            homogeneous_spacing,
            ..RailLoft::relative(1e-4)
        };
        let skin = solidcore_ops::sweep::railed::loft_rails_space(sections, &rail_curves, &how).map_err(|e| KernelError::Invalid(e.to_string()))?;
        let (record, _) = skin.to_record().map_err(|e| KernelError::Invalid(e.to_string()))?;
        Ok(record)
    }

    /// The sections as the one or two rails' loft makes them (their curves as NURBS, in order).
    fn matched(sections: &[(Plane, Vec<Piece>)]) -> Result<Vec<crate::loft_rails::Section>> {
        sections
            .iter()
            .map(|(pl, ps)| {
                let segs: Vec<Seg2> = ps.iter().map(|x| x.seg).collect();
                crate::loft_rails::Section::of(pl, &segs, ps.iter().map(|x| x.numbers.clone()).collect())
            })
            .collect()
    }

    /// The sections of a loft along three or more rails as solidcore's skin takes them: their curves
    /// brought to one form, as the one or two rails' loft does (`unified`). Solidcore pairs the
    /// curves by their weights, so a straight curve's weights are solidcore's to give.
    pub(crate) fn skin_sections(matched: &[crate::loft_rails::Section]) -> Result<Vec<SkinSection>> {
        let unified = crate::loft_rails::resolve_planes(&crate::loft_rails::unified(matched)?);
        Ok(unified
            .iter()
            .map(|s| SkinSection {
                plane: s.plane.map(|pl| {
                    let n = pl.normal();
                    ([pl.origin.x, pl.origin.y, pl.origin.z], [n.x, n.y, n.z])
                }),
                curves: s.curves.iter().map(skin_nurbs).collect(),
            })
            .collect())
    }

    /// A NURBS curve with homogeneous control points as solidcore's skin takes it (x, y, z, weight).
    fn skin_nurbs(c: &solidcraft_geom::bspline::CurveN<4>) -> SkinCurve {
        let points = c.ctrl.iter().map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3], h[3]]).collect();
        SkinCurve::Nurbs { degree: c.degree, points, knots: c.knots.clone() }
    }

    /// A loft from the section `pieces` (lines) on `plane` to `apex`: the base is the start cap,
    /// each triangle comes from the segment it stands on.
    pub(crate) fn loft_to_point(plane: &Plane, pieces: &[Piece], apex: Vec3) -> Result<Body> {
        let c = curves(plane, pieces)?;
        let brep = Brep::loft_to_point(&c, p(apex)).map_err(|e| failed("loft to a point", e))?;
        name_loft_to_point(body_of(brep, "loft to a point")?, plane, pieces)
    }

    /// (#15860) A loft through the planar `sections` (matched to one piece count, the first its
    /// base) closing at `apex` past the last: each wall skinned through its piece of every section,
    /// or its run of pieces of one drawn curve ([`Piece::joins_previous`], as [`loft_joined`] skins
    /// it), and shrunk onto the apex ([`Brep::loft_to_point_through`]), the rows placed along the loft
    /// in proportion to the distance from each section's centre to the next and from the last to
    /// the apex. Named as [`loft_to_point`], after the base's pieces.
    pub(crate) fn loft_sections_to_point(sections: &[(Plane, Vec<Piece>)], apex: Vec3) -> Result<Body> {
        let Some((plane, base)) = sections.first() else {
            return Err(KernelError::Invalid("a loft to a point needs a section".into()));
        };
        // each run of one drawn curve one curve of its row, as a joined loft skins it (#17014)
        let joined = base.iter().any(|x| x.joins_previous);
        let rows = if joined {
            loft_section_curves(sections, true)?
        } else {
            sections.iter().map(|(pl, pieces)| curves(pl, pieces)).collect::<Result<Vec<_>>>()?
        };
        // each row given by its curves' starts, a drawn curve's own and not those of the pieces
        // it is split into (its row skins it as one curve), so a split does not move the rows;
        // solidcore places the rows along the loft
        let starts: Vec<Vec<[f64; 3]>> = sections
            .iter()
            .map(|(pl, pieces)| pieces.iter().filter(|x| !(joined && x.joins_previous)).map(|x| p(pl.to_world(x.seg.start()))).collect())
            .collect();
        let along = solidcore_ops::sweep::loft_row_params(&starts, p(apex))
            .map_err(|_| KernelError::Invalid("a loft to a point needs its sections and the point apart from one another".into()))?;
        let brep = Brep::loft_to_point_through(&rows, p(apex), &along).map_err(|e| failed("loft to a point", e))?;
        name_loft_to_point(body_of(brep, "loft to a point")?, plane, base)
    }

    /// [`loft_to_point`] with a tangent tip: a dome, the base the start cap, each curved wall
    /// from the segment it stands on.
    pub(crate) fn loft_to_point_tangent(plane: &Plane, pieces: &[Piece], apex: Vec3) -> Result<Body> {
        let c = curves(plane, pieces)?;
        let brep = Brep::loft_to_point_tangent(&c, p(apex)).map_err(|e| failed("loft to a point", e))?;
        name_loft_to_point(body_of(brep, "loft to a point")?, plane, pieces)
    }

    /// `body`, a loft of `pieces` on `plane` to a point, with the roles and history
    /// [`loft_to_point`] gives its own: the base is the start cap, each wall comes from the
    /// segment it stands on.
    pub(crate) fn name_loft_to_point(body: Body, plane: &Plane, pieces: &[Piece]) -> Result<Body> {
        let roles = roles(&body, plane, None, &seeds(plane, pieces, |q| q), &[], false)?;
        with_history(body, &roles, pieces)
    }

    /// The section curves [`loft_to_point`] lofts: what another kernel lofts.
    #[cfg(feature = "backend-occt")]
    pub(crate) fn section_curves(plane: &Plane, pieces: &[Piece]) -> Result<Vec<Curve>> {
        curves(plane, pieces)
    }

    /// [`loft_to_point`] following 1…[`crate::MAX_LOFT_RAILS`] guide `rails` (polylines from the
    /// section to the apex), `fit` saying how one or two reshape the section on the way (three or
    /// more warp it onto them): the base is the start cap, each wall comes from the segment it
    /// stands on.
    pub(crate) fn loft_to_point_with_rails(plane: &Plane, pieces: &[Piece], apex: Vec3, rails: &[Vec<Vec3>], fit: crate::RailFit) -> Result<Body> {
        check_rail_count(rails.len())?;
        let segs: Vec<Seg2> = pieces.iter().map(|x| x.seg).collect();
        let base = crate::loft_rails::Section::of(plane, &segs, pieces.iter().map(|x| x.numbers.clone()).collect())?;
        let (rows, along) = crate::loft_rails::railed_to_point(&base, apex, rails, fit)?;
        let sections: Vec<Vec<Curve>> = rows.iter().map(|section| section.iter().map(rows_curve).collect()).collect();
        let brep = Brep::loft_to_point_through(&sections, p(apex), &along).map_err(|e| failed("loft to a point", e))?;
        let body = body_of(brep, "loft to a point")?;
        let roles = roles(&body, plane, None, &seeds(plane, pieces, |q| q), &[], false)?;
        with_history(body, &roles, pieces)
    }

    /// [`loft_sections_to_point`] following 1…[`crate::MAX_LOFT_RAILS`] guide `rails` (#15860):
    /// polylines through every section on to the apex, `fit` as [`loft_to_point_with_rails`]
    /// takes it. The sections are matched already (one piece each per wall); the first is the
    /// base, the start cap, and each wall comes from the base segment it stands on. `point_first`
    /// as [`crate::loft_sections_to_point`] takes it.
    pub(crate) fn loft_sections_to_point_with_rails(
        sections: &[(Plane, Vec<Piece>)],
        apex: Vec3,
        rails: &[Vec<Vec3>],
        fit: crate::RailFit,
        runs: bool,
        point_first: bool,
    ) -> Result<Body> {
        check_rail_count(rails.len())?;
        let Some((plane, pieces)) = sections.first() else { return Err(KernelError::Invalid("loft to a point: no section".into())) };
        // with `runs`, each run of one drawn curve is one curve, so one wall, as in the railed
        // loft between two sections (#34991 review)
        let secs = rail_sections(sections, runs)?;
        let (rows, along) = crate::loft_rails::railed_sections_to_point(&secs, apex, rails, fit, point_first)?;
        let rows: Vec<Vec<Curve>> = rows.iter().map(|row| row.iter().map(rows_curve).collect()).collect();
        let brep = Brep::loft_to_point_through(&rows, p(apex), &along).map_err(|e| failed("loft to a point", e))?;
        let body = body_of(brep, "loft to a point")?;
        let roles = roles(&body, plane, None, &seeds(plane, pieces, |q| q), &[], false)?;
        with_history(body, &roles, pieces)
    }

    /// Whether the section's pieces lie in one half-plane through the axis: [`screw`]'s own test.
    pub(crate) fn screw_holds_axis(plane: &Plane, pieces: &[Piece], origin: Vec3, axis: Vec3) -> Result<bool> {
        let c = curves(plane, pieces)?;
        Brep::screw_section_holds_axis(&c, p(origin), p(axis)).map_err(|e| failed("screw sweep", e))
    }

    /// The profile `pieces` on `plane` carried by a screw motion about the axis through `origin`
    /// along `axis`: `turns` right-handed turns, rising `pitch` per turn.
    pub(crate) fn screw(plane: &Plane, pieces: &[Piece], origin: Vec3, axis: Vec3, pitch: f64, turns: f64) -> Result<Body> {
        let c = curves(plane, pieces)?;
        // Walls within a ten-thousandth of the pitch of the true screw surfaces.
        let tolerance = (pitch.abs() * 1e-4).clamp(1e-6, 1e-2);
        let (brep, faces) = Brep::screw_sweep_faces(&c, p(origin), p(axis), pitch, turns, tolerance).map_err(|e| failed("screw sweep", e))?;
        let body = body_of(brep, "screw sweep")?;
        let roles = roles(&body, plane, None, &seeds(plane, pieces, |q| q), &[], true)?;
        with_history(body, &named_by_curve(roles, &faces, pieces)?, pieces)
    }

    /// [`screw`] with the profile moved `offset(t)` mm off the axis at turn t (negative: towards
    /// it), piecewise linear through `law`'s (turn, offset) pairs: a groove fading over a runout.
    pub(crate) fn screw_radial(
        plane: &Plane,
        pieces: &[Piece],
        origin: Vec3,
        axis: Vec3,
        pitch: f64,
        turns: f64,
        law: &[(f64, f64)],
        continuous_flanks: bool,
    ) -> Result<Body> {
        let c = curves(plane, pieces)?;
        let tolerance = (pitch.abs() * 1e-4).clamp(1e-6, 1e-2);
        let options =
            solidcraft_smlib::sweeps::ScrewSweepOptions { law: (!law.is_empty()).then_some(law), join_spline_walls: continuous_flanks, tolerance };
        let brep =
            Brep::screw_sweep_with_options(&c, p(origin), p(axis), pitch, turns, options).map_err(|e| failed("screw sweep with a radial law", e))?;
        let body = body_of(brep, "screw sweep")?;
        let roles = roles(&body, plane, None, &seeds(plane, pieces, |q| q), &[], true)?;
        with_history(body, &roles, pieces)
    }

    #[cfg(test)]
    mod corner_tests {
        use super::*;
        use cad_geom::det::DetMath;
        use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

        /// A tube of radius `r` along a line 80 long into an arc of radius `radius` that leaves it
        /// `corner` degrees down and turns `turn` degrees on, its circle's seam on the outside.
        fn kinked_tube(r: f64, radius: f64, corner: f64, turn: f64) -> (Plane, Vec<Piece>, [crate::PathSeg; 2]) {
            let (t, angle) = (corner.to_radians(), turn.to_radians());
            let center = Vec3::new(-radius * t.det_sin(), -radius * t.det_cos(), 0.0);
            let from = Vec3::new(-80.0, 0.0, 0.0);
            let plane = Plane { origin: from, x: Vec3::Y, y: Vec3::Z };
            let path = [crate::PathSeg::Line { a: from, b: Vec3::ZERO }, crate::PathSeg::Arc { a: Vec3::ZERO, center, axis: -Vec3::Z, angle }];
            let circle = Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), r), holes: Vec::new() };
            let numbered = crate::numbered::number_regions(std::slice::from_ref(&circle)).pop().unwrap().oriented();
            (plane, pieces(numbered.loops()), path)
        }

        /// A round tube's corner is new only where it leaves one wall a segment; else it
        /// is the plane mitre, whatever SMLib makes of that.
        #[test]
        fn a_round_tube_corner_leaves_no_more_faces_than_its_mitre_and_shells() {
            for (r, radius, corner, turn) in
                [(6.0, 24.0, 2.4, 87.43), (6.0, 24.0, 2.4, 45.0), (6.0, 15.0, 6.0, 45.0), (2.0, 3.2, 2.4, 45.0), (6.0, 15.0, 45.0, 87.43)]
            {
                let what = format!("r {r}, arc {radius}, {corner} deg, turn {turn}");
                let (plane, pieces, path) = kinked_tube(r, radius, corner, turn);
                let body = sweep(&plane, &pieces, &path, false).unwrap();
                let (runs, _) = smooth_runs(&path).unwrap();
                let mitred = cornered_by(&plane, &pieces, &path, &runs, false, false).unwrap();
                let faces = body.face_count();
                assert!(faces == 4 || faces == mitred.face_count(), "{what}: {faces} faces, mitred {}", mitred.face_count());
                crate::shell(&body, &[plane.origin], 0.15 * r).unwrap_or_else(|e| panic!("{what}: {e}"));
            }
        }

        /// The volume of a [`kinked_tube`]. Its walls meet where they are equally far from both sides
        /// of the path, so it is known from the plane alone: at each level across the section, toward
        /// the arc's centre, the wall is as long as the line and the arc beside the path up to where
        /// those two cross.
        fn tube_volume(r: f64, radius: f64, corner: f64, turn: f64) -> f64 {
            let (t, turned) = (corner.to_radians(), turn.to_radians());
            let length = |level: f64| {
                let (out, up) = (radius - level, radius * t.det_cos() - level);
                let across = (out * out - up * up).sqrt();
                let ahead = up.det_atan2(across) - (0.5 * std::f64::consts::PI - t);
                80.0 + across - radius * t.det_sin() + out * (turned + ahead)
            };
            // Simpson's rule over the section, level = r sin(a): its chord there is 2 r cos(a).
            let n = 200_u32;
            let step = std::f64::consts::PI / f64::from(n);
            let sum: f64 = (0..=n)
                .map(|i| {
                    let a = f64::from(i) * step - 0.5 * std::f64::consts::PI;
                    let weight = if i == 0 || i == n {
                        1.0
                    } else if i % 2 == 1 {
                        4.0
                    } else {
                        2.0
                    };
                    let chord = r * a.det_cos();
                    weight * 2.0 * chord * chord * length(r * a.det_sin())
                })
                .sum();
            sum * step / 3.0
        }

        #[test]
        fn a_round_tube_corner_has_the_volume_of_its_walls_up_to_where_they_cross() {
            for (r, radius, corner, turn) in [(2.0, 20.0, 30.0, 60.0), (3.0, 12.0, 15.0, 80.0), (4.0, 30.0, 50.0, 40.0)] {
                let what = format!("r {r}, arc {radius}, {corner} deg, turn {turn}");
                let (plane, pieces, path) = kinked_tube(r, radius, corner, turn);
                let leads = [4.0 * r; 2];
                assert!(round_cuts(&path[..1], &path[1..], r, leads, [0.0; 2]).is_some(), "{what}: the cut is known");
                let body = sweep(&plane, &pieces, &path, false).unwrap();
                assert_eq!(body.face_count(), 4, "{what}");
                let volume = tube_volume(r, radius, corner, turn);
                let got = crate::measure(&body).unwrap().volume;
                assert!((got - volume).abs() < 1e-6 * volume, "{what}: {got} for {volume}");
            }
        }

        /// Where the walls of a shelled tube meet, the kernel can draw their curve with a kink the
        /// check refuses. The Shell draws it again within its tolerance, so the tube gets its wall:
        /// the tube less a thinner one along the same path.
        #[test]
        fn a_round_tube_shells_where_its_walls_meet_in_a_kinked_curve() {
            for (r, radius, corner, turn, wall) in [(6.0, 15.0, 30.0, 45.0, 1.8), (6.0, 30.0, 30.0, 87.43, 3.0)] {
                let what = format!("r {r}, arc {radius}, {corner} deg, turn {turn}, wall {wall}");
                let (_, pieces, [line, arc]) = kinked_tube(r, radius, corner, turn);
                let path = [arc.reversed(), line.reversed()];
                let (from, to) = (path[0].start(), path[1].end());
                let plane = Plane { origin: from, x: Vec3::Z.cross(path[0].tangents().unwrap().0), y: Vec3::Z };
                let body = sweep(&plane, &pieces, &path, false).unwrap();
                assert_eq!(body.face_count(), 4, "{what}");
                let shelled = crate::shell(&body, &[from, to], wall).unwrap_or_else(|e| panic!("{what}: {e}"));
                let volume = tube_volume(r, radius, corner, turn) - tube_volume(r - wall, radius, corner, turn);
                let got = crate::measure(&shelled).unwrap().volume;
                assert!((got - volume).abs() < 1e-6 * volume, "{what}: {got} for {volume}");
            }
        }

        #[test]
        fn a_stopped_round_tube_sweep_passes_the_stop_on() {
            let (plane, pieces, path) = kinked_tube(6.0, 15.0, 45.0, 45.0);
            let stop = solidcraft_smlib::stop::Stop::new();
            stop.stop();
            let stopped = stop.within(|| sweep(&plane, &pieces, &path, false));
            assert!(matches!(stopped, Err(KernelError::Stopped(_))), "{:?}", stopped.map(|b| b.face_count()));
        }
    }
}

/// The box of each knot span of a spline, from the control points that span uses (degree `p`
/// span `[u_k, u_k+1)` uses `P_(k-p) ..= P_k`), for the seed match of an extrusion's history
/// (T-7072: every seed was searched along every spline edge whose whole box held it, eight
/// samples a span). `None` for a curve that is not a spline, or a rational one with a weight
/// that is not positive, whose spans need not lie in their points' boxes.
fn span_boxes(c: &solidcore_record::brep::Curve) -> Option<Vec<solidcraft_geom::Aabb3>> {
    use solidcore_record::brep::Curve as RecordCurve;
    let (knots, points): (&[f64], Vec<Vec3>) = match c {
        RecordCurve::Spline { knots, points } => (knots, points.iter().map(|q| crate::body::v3(*q)).collect()),
        RecordCurve::RationalSpline { knots, homogeneous } if homogeneous.iter().all(|h| h[3] > 0.0) => {
            (knots, homogeneous.iter().map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect())
        }
        _ => return None,
    };
    let p = knots.len().checked_sub(points.len() + 1)?;
    let mut boxes = Vec::new();
    for k in p..points.len() {
        let (Some(&lo), Some(&hi)) = (knots.get(k), knots.get(k + 1)) else { return None };
        if hi <= lo {
            continue;
        }
        let mut b = solidcraft_geom::Aabb3::EMPTY;
        for q in points.get(k - p..=k)? {
            b.add(*q);
        }
        boxes.push(b);
    }
    Some(boxes)
}

/// Whether `at` may lie within `reach` of an edge with ends `ends` whose spans' boxes, each
/// grown by `reach`, are `spans` (`None`: not known, so it may). A point outside every grown box
/// and farther than `reach` from both ends is farther from every point of the edge than
/// `reach`, so no search along it can find it close enough to match: skipping it changes no
/// match.
fn spans_near(spans: Option<&[solidcraft_geom::Aabb3]>, [a, b]: [Vec3; 2], reach: f64, at: Vec3) -> bool {
    let Some(spans) = spans else { return true };
    at.dist(a) <= reach || at.dist(b) <= reach || spans.iter().any(|s| s.contains(at))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    /// The seed match's pre-filter skips only edges no search could find a point within reach
    /// on: for points around a 30-span spline (rational and not), wherever the span boxes say
    /// "not near", every point of the curve, sampled densely, is farther than `reach`, and so is
    /// the nearest-parameter search's answer; the curve's own points are always near.
    #[test]
    fn the_span_box_prefilter_skips_only_edges_out_of_reach() {
        use solidcore_ops::eval_curve::ExactCurve;
        use solidcore_record::Vec3;
        use solidcore_record::brep::Curve as RecordCurve;
        use solidcraft_geom::prelude::*;
        let spans = 30;
        let count = spans + 3;
        let mut knots = vec![0.0; 4];
        knots.extend((1..spans).map(|i| i as f64 / spans as f64));
        knots.extend([1.0; 4]);
        let points: Vec<[f64; 3]> = (0..count).map(|i| [i as f64, ((i * 7) % 5) as f64 - 2.0, (i % 3) as f64]).collect();
        let homogeneous: Vec<[f64; 4]> = points
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let w = 1.0 + (i % 4) as f64 * 0.25;
                [p[0] * w, p[1] * w, p[2] * w, w]
            })
            .collect();
        for c in
            [RecordCurve::Spline { knots: knots.clone(), points: points.clone() }, RecordCurve::RationalSpline { knots: knots.clone(), homogeneous }]
        {
            let exact = ExactCurve::read(&c).unwrap();
            let boxes = super::span_boxes(&c).expect("a spline's span boxes");
            assert_eq!(boxes.len(), spans);
            let ends = [exact.point(0.0).unwrap(), exact.point(1.0).unwrap()];
            let curve_points: Vec<Vec3> = (0..=6000).map(|k| exact.point(k as f64 / 6000.0).unwrap()).collect();
            for reach in [0.05, 0.4, 1.5] {
                let grown: Vec<_> = boxes.iter().map(|b| b.inflated(reach)).collect();
                let mut skipped = 0;
                for x in 0..70 {
                    for y in 0..14 {
                        for z in 0..6 {
                            let at = Vec3::new(-2.0 + x as f64 * 0.53, -4.0 + y as f64 * 0.61, -1.5 + z as f64 * 0.83);
                            if super::spans_near(Some(&grown), ends, reach, at) {
                                continue;
                            }
                            skipped += 1;
                            let closest = curve_points.iter().map(|q| q.dist(at)).fold(f64::INFINITY, f64::min);
                            assert!(closest > reach, "{at:?} skipped at reach {reach} but {closest} from the curve");
                            let searched = crate::surfaces::nearest_parameter_in(&exact, [0.0, 1.0], at, 8 * spans).map_or(f64::INFINITY, |(_, d)| d);
                            assert!(searched > reach, "{at:?}: the search found {searched}");
                        }
                    }
                }
                assert!(skipped > 0, "reach {reach}: nothing skipped, the filter is not exercised");
                for q in curve_points.iter().step_by(97) {
                    assert!(super::spans_near(Some(&grown), ends, reach, *q), "a point of the curve was skipped");
                }
            }
        }
    }

    /// The corner pieces of a sweep along a path are joined in a balanced tree (#14451): every join
    /// is of two neighbouring stretches, left first, and for 180 runs (a 181-point polyline) the
    /// joins take in 180 · 8 = 1440 pieces' worth of operands at most, where joining each piece onto
    /// the body so far takes in 2 + 3 + … + 180 = 16,289.
    #[test]
    fn corner_pieces_are_joined_neighbours_first_in_a_balanced_tree() {
        let mut load = 0;
        let mut joins = 0;
        let whole = super::union_tree((0..180).map(|i| i..i + 1).collect(), |a: std::ops::Range<usize>, b: std::ops::Range<usize>| {
            assert_eq!(a.end, b.start, "joined {a:?} with {b:?}, not its neighbour");
            load += a.len() + b.len();
            joins += 1;
            Ok(a.start..b.end)
        })
        .unwrap();
        assert_eq!(whole, Some(0..180));
        assert_eq!(joins, 179);
        assert!(load <= 180 * 8, "{load}");
        assert_eq!(super::union_tree(Vec::<usize>::new(), |a, _| Ok(a)).unwrap(), None);
        assert_eq!(super::union_tree(vec![7], |a, _| Ok(a)).unwrap(), Some(7));
    }
}
