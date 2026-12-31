//! `SmFilletSolver::CalcRationalSpineFilletGeom`: a rational spine's fillet geometry, stored into
//! the fillet session's pseudo-B-rep from the conic sections `rational` builds.

use crate::blend::fillet_exact::class::{lines_meet, BlendSpine, ExactBlend, QuadricKind};
use crate::blend::fillet_exact::rational::{
    conic_param, conic_point, conic_segment, ellipse_param_about_axis, nodal_quartic,
    plane_section_near, positive, rational_spine_parts, AnchoredSection, ConicKind, NodalArc,
    Segment, ANCHOR_RATIO, MAX_SPINE_SEGMENTS, OP,
};
use crate::blend::fillet_geom::p1::{FilletBrep, FilletGeomId};
use crate::blend::fillet_solver::p1::{FilletSolverOps, FilletSurfaceGeneratorType};
use crate::blend::fillet_solver::p2::{eval_offset, store_parts};
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, BlendInput, NodalArc as NodalArcReason, WeightStep};
use crate::error::{Result, SolidError};
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{max2, min2, Point3, EFF_ZERO_SQRT, PI};
use crate::surface::implicit::spine_on_offsets;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{edge, Brep};

/// `SmFilletSolver::CalcRationalSpineFilletGeom(crBlend, rTsectPnts, pFilletGeom)`: the
/// round of a conic, conic-pair or nodal-quartic class as the exact rational surface of the ball's arcs
/// (a chamfer's lines), from the ball's centre at the trace's first point to its last
/// (round the whole loop on a closed edge), extended at each end as the solver asks;
/// stored in `fillet_geom` (`None`: the solver's first) with its rails (the v = min and
/// v = max isoparameter curves) and the spine as its centre line. The round is checked
/// against the ball (its rails on their faces, every point at the radius from the spine)
/// before it is kept. Returns whether it is: a nodal quartic whose leader is not on both offsets is
/// not (not upstream), and the round is traced.
///
/// # Errors
///
/// Named [`BlendFailure`] causes with `SM_ERR` for unusable sections or nodal arcs,
/// an empty closest-point solve, unavailable rational weights or a round outside tolerance;
/// [`BlendFailure::Defect`] for violated nodal or evaluator invariants;
/// [`BlendFailure::InputMissing`] with `SM_ERR_NULL_POINTER` for absent caller inputs;
/// [`SolidError::InvalidInput`] for a class other than conic, conic pair or nodal quartic; those of `SetupOffsetValues`, the solves, evaluations and constructors.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)] // one fork routine
pub fn calc_rational_spine_fillet_geom(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    b: &Brep,
    pseudo: &mut FilletBrep,
    blend: &ExactBlend,
    tsects: &[TsectPnt],
    fillet_geom: Option<FilletGeomId>,
) -> Result<bool> {
    let (Some(first), Some(last)) = (tsects.first(), tsects.last()) else {
        return Err(SolidError::invalid_input(OP, "no points"));
    };
    let eu0 = ops.solver().edgeuse(0)?.ok_or_else(|| {
        SolidError::blend(
            OP,
            BlendFailure::InputMissing(BlendInput::SolverEdgeuse { rail: 0 }),
        )
    })?;
    let e = eu::edge(b, eu0)?.ok_or_else(|| {
        SolidError::blend(
            OP,
            BlendFailure::InputMissing(BlendInput::EdgeuseEdge { edgeuse: eu0 }),
        )
    })?;
    let curve: Curve = edge::curve(b, e)?.cloned().ok_or_else(|| {
        SolidError::blend(
            OP,
            BlendFailure::InputMissing(BlendInput::EdgeCurve { edge: e }),
        )
    })?;
    let ivl = edge::interval(b, e)?;
    let tol = b.tolerance();
    let arc = ops
        .solver()
        .fsg
        .as_ref()
        .ok_or_else(|| {
            SolidError::blend(OP, BlendFailure::InputMissing(BlendInput::SurfaceGenerator))
        })?
        .fillet_surface_generator_type()
        == FilletSurfaceGeneratorType::Circular;

    // the ball's centre at the trace's ends, and the edge's direction there
    ops.setup_offset_values(first, None)?;
    let start = eval_offset(k, ops.solver_mut(), 0, first.uv_pos(SrfIndex::First))?;
    ops.setup_offset_values(last, None)?;
    let end = eval_offset(k, ops.solver_mut(), 0, last.uv_pos(SrfIndex::First))?;
    let (start, end) = {
        let ends = [
            curve.evaluate_point(k, ivl.min())?,
            curve.evaluate_point(k, ivl.max())?,
        ];
        let fades = fade_points(blend, tol);
        let at_fade = |centre: Point3| {
            let Some(fades) = fades else {
                return centre;
            };
            // the edge ends where the faces touch, and the trace's end is near the fade:
            // within FADE_GATE tolerances (its error where the contacts merge), never as far
            // as a trace ending elsewhere on the edge; one already there to rounding keeps
            // its own numbers (FADE_KEPT)
            fades
                .into_iter()
                .find(|(touch, fade)| {
                    ends.iter().any(|e| touch.distance(*e) <= tol)
                        && centre.distance(*fade) <= FADE_GATE * tol
                        && centre.distance(*fade) > FADE_KEPT * tol
                })
                .map_or(centre, |(_, fade)| fade)
        };
        (at_fade(start), at_fade(end))
    };
    let closed = curve.is_closed(k, &ivl, 0.0)?;
    // the edge's middle, and its direction at the trace's first point (for a closed edge,
    // the way round the trace runs)
    let edge_mid = curve.evaluate_point(k, ivl.evaluate(0.5))?;
    let edge_dir = {
        let sols = curve.global_point_solve(
            k,
            &ivl,
            SolverOperation::Minimize,
            start,
            EFF_ZERO_SQRT,
            SolutionRequested::Single,
            &GlobalPointSolveOptions::<crate::topology::ObjectHandle>::default(),
        )?;
        let t = sols
            .get(0)
            .ok_or_else(|| {
                SolidError::blend(
                    OP,
                    BlendFailure::CurveProjectionEmpty {
                        x: start.x,
                        y: start.y,
                        z: start.z,
                    },
                )
            })?
            .start
            .param(0)?;
        let pv = curve.evaluate(k, t, 1, true, false)?;
        pv.get(1).copied().ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::Defect {
                    why: "the edge curve's evaluation succeeded but returned no first derivative, \
                          which the evaluator promises for the orders asked",
                },
            )
        })?
    };

    let s = ops.solver();
    let [o0, o1] = blend.offsets;
    let mut segs: Vec<Segment> = Vec::new();
    if matches!(blend.spine, BlendSpine::Conic | BlendSpine::ConicPair) {
        // the conic: the plane's section of the other quadric (either, for a pair)
        let (q, q_face) = if o0.kind == QuadricKind::Plane {
            (o1, blend.faces[1])
        } else {
            (o0, blend.faces[0])
        };
        let mid = (start + end) * 0.5;
        let mut kc = plane_section_near(blend.point, blend.dir, &q, mid)?;
        if kc.kind == ConicKind::Hyperbola && (start - kc.c).dot(kc.a1) < 0.0 {
            kc.branch = -1.0;
        }
        let mut t0 = conic_param(&kc, start);
        let t1 = conic_param(&kc, end);
        // from the first point to the last: round the loop the way the edge runs on a
        // closed edge, else the way along an ellipse that passes the edge's middle
        // (tangency-labs/smlib@dda3b5d), read round the quadric's axis (not the fork's)
        let mut span = t1 - t0;
        let mut dir = if span >= 0.0 { 1.0 } else { -1.0 };
        if kc.kind == ConicKind::Ellipse {
            if closed {
                let h = 1e-6;
                let tan = conic_point(&kc, t0 + h) - conic_point(&kc, t0 - h);
                dir = if tan.dot(edge_dir) >= 0.0 { 1.0 } else { -1.0 };
                span = dir * 2.0 * PI;
            } else {
                // the arc t0 -> t1 one way or the other, by where the edge's middle lies
                // round the quadric's axis
                let mid =
                    ellipse_param_about_axis(&kc, blend.point, blend.dir, &q, &q_face, edge_mid)?;
                let within = |a: f64, span: f64, t: f64| {
                    let mut d = (t - a) * if span >= 0.0 { 1.0 } else { -1.0 };
                    d -= 2.0 * PI * (d / (2.0 * PI)).floor();
                    d <= span.abs()
                };
                while span <= 0.0 {
                    span += 2.0 * PI;
                }
                while span > 2.0 * PI {
                    span -= 2.0 * PI;
                }
                // Not upstream (#23831): the edge's middle lies on the edge, the trace's ends
                // on the spine, a radius away: where the arc between those ends is narrower
                // than that shift (a plane all but along the quadric's axis, its section a
                // long ellipse), the middle falls outside the short arc it belongs to. The
                // edge's own arc, its ends read round the axis as its middle is, says which
                // arc it is by its length; only where both arcs are near that length does the
                // middle decide.
                let place = |t: f64| -> Result<f64> {
                    ellipse_param_about_axis(
                        &kc,
                        blend.point,
                        blend.dir,
                        &q,
                        &q_face,
                        curve.evaluate_point(k, ivl.evaluate(t))?,
                    )
                };
                // an end the axis cannot place leaves the choice to the middle
                let edge_arc = match (place(0.0), place(1.0)) {
                    (Ok(from), Ok(to)) => {
                        let mut ahead = to - from;
                        ahead -= 2.0 * PI * (ahead / (2.0 * PI)).floor();
                        Some(if within(from, ahead, mid) {
                            ahead
                        } else {
                            2.0 * PI - ahead
                        })
                    }
                    (Err(err), _) | (_, Err(err)) if err.is_unported_or_cancelled() => {
                        return Err(err)
                    }
                    _ => None,
                };
                // how far each way round from t0 to t1 is from the edge's own arc
                let clear = 0.25;
                let forward = match edge_arc {
                    Some(arc) if (arc - span).abs() + clear < (arc - (2.0 * PI - span)).abs() => {
                        true
                    }
                    Some(arc) if (arc - (2.0 * PI - span)).abs() + clear < (arc - span).abs() => {
                        false
                    }
                    _ => within(t0, span, mid),
                };
                if !forward {
                    span -= 2.0 * PI;
                }
                dir = if span >= 0.0 { 1.0 } else { -1.0 };
            }
        }
        // extensions
        if !closed {
            let mut ext = s.surface_extension_factor * span.abs();
            if kc.kind == ConicKind::Ellipse {
                ext = min2(ext, 0.25 * (2.0 * PI - span.abs()));
            }
            if s.extend_before {
                t0 -= dir * ext;
                span += dir * ext;
            }
            if s.extend_after {
                span += dir * ext;
            }
        }
        let dmax = if kc.kind == ConicKind::Ellipse {
            0.5 * PI
        } else {
            0.5
        };
        let nf = (span.abs() / dmax).ceil();
        if !nf.is_finite() || nf > MAX_SPINE_SEGMENTS {
            return Err(SolidError::blend(
                OP,
                BlendFailure::RationalWeightsUnavailable {
                    step: WeightStep::SegmentPartition,
                    observed: nf,
                    limit: MAX_SPINE_SEGMENTS,
                },
            ));
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let mut n = nf as usize;
        if kc.kind == ConicKind::Parabola {
            n = 4;
        }
        if n < 2 {
            n = 2;
        }
        // Not upstream (#28718): a central conic whose centre lies far from its spine (a plane
        // all but parallel to a cone's generator, the section's centre `B pn / L` away) rounds
        // its points at the centre's size, beyond what the exact check of the spine on the
        // faces' offsets allows at the spine's own size. Its segments are built from the
        // section written about the trace instead, between the same points: the same conic,
        // rounded at the spine's size. Every other conic keeps its segments as they were.
        let size = max2(
            (start - Point3::ZERO).length(),
            (end - Point3::ZERO).length(),
        );
        if kc.kind != ConicKind::Parabola && kc.construction_ratio(size) > ANCHOR_RATIO {
            let section = AnchoredSection::new(blend.point, blend.dir, &q, mid)?;
            let breaks: Vec<Point3> = (0..=n)
                .map(|i| conic_point(&kc, t0 + span * i as f64 / n as f64))
                .collect();
            segs = section.segments(&breaks)?;
        } else {
            for i in 0..n {
                segs.push(conic_segment(
                    &kc,
                    t0 + span * i as f64 / n as f64,
                    t0 + span * (i + 1) as f64 / n as f64,
                ));
            }
        }
    } else if blend.spine == BlendSpine::NodalQuartic {
        // tangency-labs/smlib@dda3b5d: from the node toward the trace's ends; an end at the
        // node (the round fading out there) leaves it along a branch's tangent
        let from_pt = start - blend.point;
        let to_pt = end - blend.point;
        let from_node = from_pt.length() <= tol;
        let to_node = to_pt.length() <= tol;
        if from_node && to_node {
            return Err(SolidError::blend(
                OP,
                BlendFailure::NodalArcUnavailable {
                    reason: NodalArcReason::BothEndsAtNode,
                    discriminant: None,
                    candidates: 0,
                },
            ));
        }
        let mut arc_q = nodal_quartic(&o0, &o1, blend.point, from_pt, to_pt, false)?;
        // the arc from start to end that keeps off the node: G (g1.v) is not zero inside
        // it, nor W
        let mut found = false;
        let mut cand = 0;
        let mut tried = 0;
        while cand < 4 && !found {
            let end_branch = cand / 2;
            let sign = if cand % 2 == 0 { 1.0 } else { -1.0 };
            cand += 1;
            let [branch0, branch1] = arc_q.branch;
            // cand < 4 makes end_branch 0 or 1.
            let eb = if end_branch == 0 { branch0 } else { branch1 };
            let from = if from_node { eb } else { from_pt } * sign;
            let to = if to_node { eb } else { to_pt };
            if !from_node && !to_node && end_branch == 1 {
                continue;
            }
            // the base ray: the branch no end leaves along
            let second_base = (from_node || to_node) && end_branch == 0;
            arc_q = nodal_quartic(&o0, &o1, blend.point, from, to, second_base)?;
            tried += 1;
            let mut ok = true;
            let (g, w) = arc_q.gw(0.5);
            let mut kk = 1;
            while kk < 64 && ok {
                let t = f64::from(kk) / 64.0;
                let (gt, wt) = arc_q.gw(t);
                if !positive(gt * g) || !positive(wt * w) {
                    ok = false;
                }
                kk += 1;
            }
            if !positive(arc_q.gw(0.0).1 * w) || !positive(arc_q.gw(1.0).1 * w) {
                ok = false;
            }
            // Not upstream (solidcore#3750): the node can lie between two of those points
            if !from_node && !to_node && node_within(&arc_q, 0.0, 1.0) {
                ok = false;
            }
            found = ok;
        }
        if !found {
            // The candidates run through the node or infinity, or fail the endpoint checks.
            return Err(SolidError::blend(
                OP,
                BlendFailure::NodalArcUnavailable {
                    reason: NodalArcReason::NoFiniteRegularArc,
                    discriminant: None,
                    candidates: tried,
                },
            ));
        }
        // s runs from the trace's first point to its last
        let mut s0 = 0.0;
        let mut s1 = 1.0;
        {
            // extend, as far as the node and the point at infinity allow
            let (g0, w0) = arc_q.gw(0.5);
            let clear = |sv: f64| {
                let (g, w) = arc_q.gw(sv);
                g * g0 > 0.0 && w * w0 > 0.0
            };
            let ext = s.surface_extension_factor;
            // Not upstream (solidcore#3750): nor through the node between two of the points.
            // From an end near it (a round that ends on a wall just before it fades out) both
            // crossings of the node lay within one step, and the round ran on round the whole loop
            let step = ext / 32.0;
            for kk in 1..=32 {
                let sv = -ext * f64::from(kk) / 32.0;
                if !s.extend_before
                    || !clear(sv - ext / 32.0)
                    || (!from_node && node_within(&arc_q, sv - step, sv + step))
                {
                    break;
                }
                s0 = sv;
            }
            for kk in 1..=32 {
                let sv = 1.0 + ext * f64::from(kk) / 32.0;
                if !s.extend_after
                    || !clear(sv + ext / 32.0)
                    || (!to_node && node_within(&arc_q, sv - step, sv + step))
                {
                    break;
                }
                s1 = sv;
            }
        }
        segs = arc_q.segments(s0, s1);
    } else {
        return Err(SolidError::invalid_input(OP, "not a rational spine"));
    }

    let parts = rational_spine_parts(k, blend, segs, arc, tol)?;
    // Not upstream (solidcore#3750): the class is read within the body's tolerance, and two offsets
    // that touch only within it, not to rounding (a round's face run on past its own end is on its
    // cylinder to 1e-13), have no node: the quartic lies on one and off the other, and is no exact
    // spine. Nothing is stored then, and the round is traced
    if blend.spine == BlendSpine::NodalQuartic {
        let leader = parts.center_line.as_ref().map(Curve::kind);
        let on = match leader {
            Some(CurveKind::BSpline(leader)) => {
                let offsets = [o0, o1].map(|o| (o.implicit(), o.implicit_term_sizes()));
                let [(q0, sizes0), (q1, sizes1)] = offsets;
                spine_on_offsets(leader, &[q0, q1], [sizes0, sizes1])?
            }
            _ => false,
        };
        if !on {
            return Ok(false);
        }
    }
    store_parts(ops.solver(), pseudo, fillet_geom, parts)?;
    Ok(true)
}

/// Whether the nodal quartic `arc` passes its node between the parameters `a` and `b`, where it is
/// on the same side at both: `G` ([`NodalArc::gw`]) is a quadratic there, zero at the node. With
/// `g0`, `2 g1` and `g2` its Bernstein coefficients on `[a, b]` (its ends, and `g1` from its middle)
/// and the ends alike, it has its two zeros inside where `g1` is of the other sign and
/// `g1^2 >= g0 g2`, and none otherwise. (Where the ends differ it passes the node too.)
fn node_within(arc: &NodalArc, a: f64, b: f64) -> bool {
    let [g0, middle, g2] = [a, 0.5 * (a + b), b].map(|t| arc.gw(t).0);
    let g1 = 2.0 * middle - 0.5 * (g0 + g2);
    g0 * g2 <= 0.0 || (g0 * g1 < 0.0 && g1 * g1 >= g0 * g2)
}

/// How far, in tolerances, a trace's end centre may lie from the point where its round fades
/// out ([`fade_points`]) to be taken there: its error where the contacts merge (#35160: 1.1
/// tolerances) well inside, a trace that ends elsewhere on its edge (a ball's radius or more
/// off: 1.4 for the 1.5 round over a mitre seam of
/// `sequential_fillet_over_acute_convex_mitre_seam`) well outside.
const FADE_GATE: f64 = 100.0;

/// How near, in tolerances, a trace's end centre lies to the fade ([`fade_points`]) for it to
/// keep its own numbers: rounding apart (1e-14 off in the rounds of
/// `sequential_fillet_over_acute_convex_mitre_seam` and the first piece of each crease of
/// #35160), it is the fade already, and the solver's rails and trims were found from it as it
/// is; moved those few units in the last place, the 30 degree wedge's round of 1.99 over its
/// mitre seam no longer passed the validity check.
const FADE_KEPT: f64 = 1e-6;

/// Not the fork (#35160): where the round of a conic pair of two cylinders fades out, as
/// `(touch, fade)` pairs: the cylinders' axes meet at `c` and their offsets, as wide as each
/// other, cross on the line through `c` square to both axes, at the points `fade` that line
/// meets them. There each offset's normal runs along that line, so the ball touches both faces
/// at the one point `touch` the line meets the faces: the ball's arc has no sweep and the round
/// ends in a pole. A trace whose edge ends at `touch` ends its round there, but its centre is
/// read from the trace's last section, which is ill-conditioned where its two contacts merge
/// (#35160: 1.1e-5 off, past the body's tolerance, so the round ended on a section a few
/// microns across, which the surface check refuses as a pole only approximated): the caller
/// takes `fade` for it instead, exactly. `None` for any other class or supports.
fn fade_points(blend: &ExactBlend, tol: f64) -> Option<[(Point3, Point3); 2]> {
    let [a, b] = blend.offsets;
    let [fa, fb] = blend.faces;
    if blend.spine != BlendSpine::ConicPair
        || [a.kind, b.kind, fa.kind, fb.kind]
            .iter()
            .any(|kind| *kind != QuadricKind::Cylinder)
    {
        return None;
    }
    let c = lines_meet(a.point, a.dir, b.point, b.dir, tol)?;
    let n = a.dir.cross(b.dir).unitize().ok()?;
    let (offset, face) = (0.5 * (a.radius + b.radius), 0.5 * (fa.radius + fb.radius));
    if !(offset.is_finite() && face.is_finite()) {
        return None;
    }
    Some([1.0, -1.0].map(|side| (c + n * (side * face), c + n * (side * offset))))
}

#[cfg(test)]
mod tests {
    use super::node_within;
    use crate::blend::fillet_exact::class::{BlendQuadric, QuadricKind};
    use crate::blend::fillet_exact::rational::nodal_quartic;
    use crate::math::{Point3, Vec3};

    /// Two cylinders inside the plane x = 0, touching it and each other at the origin: of radius 2
    /// about a line along z, of radius 1 about one at 45 degrees to it. Their curve through the
    /// origin, `x` from the plane: `y = sqrt(4 - (x + 2)^2)` on the first, and
    /// `y - z = sqrt(2) sqrt(1 - (x + 1)^2)` on the second.
    ///
    /// From an arc's end 0.01 from the plane the node is passed twice a little past that end, so
    /// near that the curve is on the same side again a 64th of the arc's parameter on.
    #[test]
    fn a_node_just_past_an_arc_s_end_is_found_between_two_points_on_one_side() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let cylinder = |x: f64, dir: Vec3, radius: f64| BlendQuadric {
            kind: QuadricKind::Cylinder,
            point: Point3::new(x, 0.0, 0.0),
            dir,
            radius,
            ..BlendQuadric::default()
        };
        let first = cylinder(-2.0, Vec3::new(0.0, 0.0, 1.0), 2.0);
        let second = cylinder(-1.0, Vec3::new(0.0, half, half), 1.0);
        let at = |x: f64| {
            let y = (4.0 - (x + 2.0) * (x + 2.0)).sqrt();
            let across = (1.0 - (x + 1.0) * (x + 1.0)).sqrt();
            Vec3::new(x, y, y - across / half)
        };
        let arc = |base| nodal_quartic(&first, &second, Point3::ZERO, at(-1.0), at(-0.01), base);
        for base in [false, true] {
            let arc = arc(base).unwrap();
            assert!(!node_within(&arc, 0.0, 1.0), "base {base}");
            assert!(node_within(&arc, 1.0, 1.0 + 1.0 / 32.0), "base {base}");
            let side = |t: f64| arc.gw(t).0 > 0.0;
            assert_eq!(side(1.0), side(1.5), "base {base}");
        }
        let arc = arc(true).unwrap();
        assert_eq!(arc.gw(1.0).0 > 0.0, arc.gw(1.0 + 1.0 / 64.0).0 > 0.0);
    }
}
