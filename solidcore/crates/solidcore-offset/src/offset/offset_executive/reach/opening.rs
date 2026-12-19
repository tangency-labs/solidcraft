//! Whether a shell wall's offset, run straight on past the edge where the wall runs smoothly
//! into an open face, crosses that face's surface on the open face's side of the edge.
//!
//! Not upstream. A shell copies its open faces where they are and offsets every other face.
//! Along an edge where a wall is tangent to an open face, the wall's offset is one wall
//! from the edge, and the step between the edge and its offset is bridged by a cap: the
//! wall ends square, one wall thick. That is the construction for a round beside a flat
//! open face, whether the round's offset turns away from the face's plane (a convex round)
//! or curls back through it (a concave one, moved into the material): a round is not
//! continued past its own tangent line.
//!
//! A wall that is straight across the edge is different: a plane, or a cone or cylinder
//! whose rulings cross the edge, continues as itself, and where the open face bends towards
//! the material (a cylinder running into an open half sphere, the flat side of a slot
//! running into its open round end) the wall's offset run on meets the open face a way in.
//! The wall then ends on the open face, as it does at an edge where the two meet at an
//! angle, and the open face keeps the zone between the edge and the crossing.
//!
//! The rule: bridge, unless the wall's offset is a plane, cone or cylinder whose straight
//! lines across the edge are certified here to cross the open face's surface, for every
//! point along the whole edge, more than the body's tolerance inside the open face's side,
//! and the open face's other boundary edges are clear of that crossing ([`holds`]). Anything
//! else, and anything undecided, keeps the bridge. The case is decided from the input's
//! geometry before anything is built: nothing is built, found refused and built again.
//!
//! The certificate is a line's meeting with a quadric ([`along_line`], [`plan_of`]), in
//! rounded interval arithmetic over pieces of the edge's parameters, never at samples. The
//! line through each edge point `p` lies on the wall's offset:
//!
//! - a plane's trace in the edge's normal section at `p` ([`plane_trace`]);
//! - a cone's or cylinder's ruling in the meridian half-plane of `p` ([`ruling`]);
//!
//! and it is met with the open face's surface, a cone, cylinder or sphere. A real root on
//! the quadric's own nappe, with a positive discriminant on the whole piece, is a
//! transverse crossing of that line with the open surface. The root must lie on the open
//! face's side: its displacement from `p` along `±(n × t)` (`n` the open surface's gradient
//! at `p`, `t` the edge's tangent, the sign the open face's own binormal at the edge's
//! middle) is certified larger than the tolerance. That direction is across the edge, so a
//! ruling that runs along the edge (a round's) certifies nothing. A flat open face (the
//! wall's offset is parallel to it or a round), a sphere's offset, a torus, a net and any
//! class [`exact_class`] does not name are not decided.
//!
//! ARGUED, not checked by a certificate: a ruling is built from the stored axis taken as a
//! unit vector, so the line lies on its cone only within the rounding of that axis; the
//! crossing it proves is of that line. And [`holds`] takes an edge of the open face that
//! starts on the tangent edge for a side of the strip between the edge and the crossing,
//! from where its other end lies, not from its whole course. The body the mated edge makes
//! is checked by the shell as any other.
//!
//! Bounds: no recursion; the pieces are halved by [`interval_maximum`] under its caps.

use std::collections::BTreeSet;

use super::{
    along_line, edge_nurbs, edge_pieces, euclidean, exact_class, interval_maximum, mean_value,
    plan_of, plane_trace, point_and_tangent, quadric, roots, round_up, sqrt, Di, Dv, Exact,
    Implicit, Ivl, PieceBound, Plan, Slack, Trace,
};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2, p3 as eu3};
use crate::topology::face::p2 as face2;
use crate::topology::{edge, loopuse, vertex, Brep, EdgeId, EdgeuseId, FaceId};

const OP: &str = "offset::offset_executive::reach::opening_crossing";

/// A line of the wall's offset through an edge point, from the point and the edge's tangent.
type Line<'a> = Box<dyn Fn(Dv, Dv) -> Option<Trace> + 'a>;

/// The ruling of the cone (a cylinder for `tan_angle = 0`) `cone` in the meridian half-plane
/// of `p`, on the nappe of positive radius: the line through
/// `y = origin + z a + (r + t z) e` along `a + t e`, with `z` the height of `p` along the
/// axis `a` and `e` the unit direction of `p` off the axis; as a [`Trace`], its point
/// nearest `p`. `None` for another kind, for `p` not certified off the axis or a radius not
/// certified positive there.
fn ruling(p: Dv, cone: &Implicit) -> Option<Trace> {
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = *cone
    else {
        return None;
    };
    let one = Di::constant(1.0);
    let a = Dv::constant(axis);
    let o = Dv::constant(origin);
    let v = p.sub(o);
    let z = v.dot(a);
    let off = v.sub(a.scale(z));
    let rho2 = off.dot(off);
    if rho2.v.lo <= 0.0 {
        return None;
    }
    let e = off.scale(one / rho2.sqrt());
    let t = Di::constant(tan_angle);
    let r = Di::constant(radius) + t * z;
    if r.v.lo <= 0.0 {
        return None;
    }
    let y = o.add(a.scale(z)).add(e.scale(r));
    let u = a.add(e.scale(t));
    let uu = u.dot(u);
    if uu.v.lo <= 0.0 {
        return None;
    }
    let x0 = y.add(u.scale(p.sub(y).dot(u) / uu));
    let foot = x0.sub(p);
    Some(Trace {
        x0,
        foot2: foot.dot(foot),
        u: u.scale(one / uu.sqrt()),
    })
}

/// A box holding edge `e`: its Bézier pieces' control points, each grown by the error it
/// may carry (the convex hull property); `None` for an edge whose curve has no such pieces
/// or a weight not certified positive.
fn edge_box(b: &Brep, e: EdgeId) -> Result<Option<([f64; 3], [f64; 3])>> {
    let Some(pieces) = edge_pieces(b, e)? else {
        return Ok(None);
    };
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for piece in &pieces {
        let Some(points) = euclidean(piece) else {
            return Ok(None);
        };
        for (p, err) in points {
            for ((l, h), c) in lo.iter_mut().zip(hi.iter_mut()).zip([p.x, p.y, p.z]) {
                *l = l.min(c - err);
                *h = h.max(c + err);
            }
        }
    }
    Ok(lo.iter().zip(&hi).all(|(l, h)| l <= h).then_some((lo, hi)))
}

/// The distance between two boxes: no two points, one in each, are nearer.
fn box_gap(a: &([f64; 3], [f64; 3]), b: &([f64; 3], [f64; 3])) -> f64 {
    let mut sum = 0.0;
    for (((al, ah), bl), bh) in a.0.iter().zip(&a.1).zip(&b.0).zip(&b.1) {
        let gap = (al - bh).max(bl - ah).max(0.0);
        sum += gap * gap;
    }
    sqrt(sum)
}

/// Whether the open face `face` holds the strip between its tangent edge `e` (the edge of
/// `open_use`) and the crossing found `reach` from it: every point of that strip is within
/// `reach` of the edge, so the strip is clear of every other edge of the face that stays
/// farther than `reach` and the tolerance from the edge's box. Decided on boxes of control
/// points, from below:
///
/// - the face's own seam (both its uses on the face) bounds nothing;
/// - an edge that shares no vertex with `e` must be clear of it as a whole (a dome cut off
///   below the crossing, or split there into a second face, is not: the wall's offset would
///   be mated to a surface whose face ends before the crossing; where the second face is open
///   too and on the same surface, the two are joined before, `open_splits`);
/// - an edge that starts on `e` is a side of the strip (a slot's round end between its two
///   flat faces): its other end must be clear.
///
/// `false` where an edge has no box, so the edge is bridged.
fn holds(
    b: &Brep,
    open_use: EdgeuseId,
    e: EdgeId,
    face: FaceId,
    reach: f64,
    tolerance: f64,
) -> Result<bool> {
    let (Some(of_e), Some(faceuse)) = (edge_box(b, e)?, eu::faceuse(b, open_use)?) else {
        return Ok(false);
    };
    let (e0, e1) = edge::start_end_vertices(b, e)?;
    let clear = reach + tolerance;
    for lu in eu::faceuse_loopuses(b, faceuse, false, None)? {
        for u in loopuse::edgeuses(b, lu, None, None)? {
            let Some(g) = eu::edge(b, u)? else {
                continue;
            };
            if g == e {
                continue;
            }
            if let Some(r) = eu::radial(b, u)? {
                if r != u && eu::face(b, r)? == Some(face) {
                    continue;
                }
            }
            let ends = edge::start_end_vertices(b, g)?;
            let on_e = |v: Option<crate::topology::VertexId>| v.is_some() && (v == e0 || v == e1);
            if on_e(ends.0) || on_e(ends.1) {
                for v in [ends.0, ends.1] {
                    if on_e(v) {
                        continue;
                    }
                    let Some(v) = v else {
                        return Ok(false);
                    };
                    let p = vertex::point(b, v)?;
                    let at = ([p.x, p.y, p.z], [p.x, p.y, p.z]);
                    if box_gap(&at, &of_e) <= clear {
                        return Ok(false);
                    }
                }
            } else {
                let Some(of_g) = edge_box(b, g)? else {
                    return Ok(false);
                };
                if box_gap(&of_g, &of_e) <= clear {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// One piece of the edge ([`opening_crossing`]): the line `trace` gives through each of its
/// points meets `target` at a root on the open face's side, `into` the direction into that
/// face across the edge (not unit). A value where a root is certified more than `tolerance`
/// inside that side for every parameter of the piece: the farthest such root's distance from
/// the edge point, by its mean-value form about the piece's middle. Apart where every root
/// is certified on the other side or off the nappe, or the line passes `target` by; unknown
/// otherwise.
fn piece(
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    trace: &dyn Fn(Dv, Dv) -> Option<Trace>,
    target: &Implicit,
    into: &dyn Fn(Dv, Dv) -> Option<Dv>,
    tolerance: f64,
) -> PieceBound {
    let at = |(p, t): (Dv, Dv)| {
        let line = trace(p, t)?;
        let q = along_line(target, &line)?;
        Some((line, q))
    };
    let (Some((line, q)), Some((mline, mq)), Some(w)) = (at(over), at(mid), into(over.0, over.1))
    else {
        return PieceBound::Unknown;
    };
    let q = q.centred(&mq, dt);
    let (positive, which) = match plan_of(&line, &q, target, tolerance) {
        Plan::Roots { positive, roots } => (positive, roots),
        Plan::Apart => return PieceBound::Apart,
        Plan::Touch | Plan::Cover | Plan::Unknown => return PieceBound::Unknown,
    };
    // the length of `into`, from above: the side is measured along its unit direction
    let scale = w.dot(w).v.hi.max(0.0);
    let scale = round_up(sqrt(scale));
    if !(scale.is_finite() && scale > 0.0) {
        return PieceBound::Unknown;
    }
    let (taus, mtaus) = (roots(&q, positive), roots(&mq, positive));
    let (unit, munit) = (line.u.dot(line.u), mline.u.dot(mline.u));
    let mut upper: Option<f64> = None;
    let mut lower = 0.0_f64;
    let mut undecided = which.len() < 2;
    for &i in &which {
        let (Some(tau), Some(mtau)) = (
            taus.get(i).copied().flatten(),
            mtaus.get(i).copied().flatten(),
        ) else {
            return PieceBound::Unknown;
        };
        let side = line.x0.add(line.u.scale(tau)).sub(over.0).dot(w).v;
        if side.hi <= 0.0 {
            // on the wall's own side of the edge: no crossing inside the open face
            continue;
        }
        if side.lo <= tolerance * scale {
            undecided = true;
            continue;
        }
        let far = mean_value(
            line.foot2 + tau * tau * unit,
            mline.foot2 + mtau * mtau * munit,
            dt,
        );
        if !far.hi.is_finite() {
            return PieceBound::Unknown;
        }
        let far = round_up(sqrt(far.hi.max(0.0)));
        upper = Some(upper.map_or(far, |u| u.max(far)));
        let near = (mline.foot2 + mtau * mtau * munit).v.lo.max(0.0);
        lower = lower.max(sqrt(near));
    }
    match upper {
        Some(upper) => PieceBound::Value {
            upper,
            lower: lower.min(upper),
            crosses: true,
        },
        None if undecided => PieceBound::Unknown,
        None => PieceBound::Apart,
    }
}

/// Whether the surface `moved`, the offset of the wall beside the open face of edge use
/// `open_use`, run straight on across the edge, crosses that face's surface on the open
/// face's side all along the edge (module docs): the certified largest distance from the
/// edge of the crossing, or `None` where the crossing is not certified ([`crossing`]) or the
/// open face does not hold the strip up to it ([`holds`]).
///
/// # Errors
///
/// Those of [`crossing`].
pub fn opening_crossing(
    k: &Kernel,
    b: &mut Brep,
    open_use: EdgeuseId,
    moved: &Surface,
) -> Result<Option<f64>> {
    Ok(crossing(k, b, open_use, moved)?
        .filter(|found| found.held)
        .map(|found| found.reach))
}

/// A certified crossing of a wall's offset with the surface of the open face beside it
/// ([`crossing`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::offset) struct Crossing {
    /// Its largest distance from the edge, certified from above.
    reach: f64,
    /// Whether the open face holds the strip up to it ([`holds`]).
    pub(in crate::offset) held: bool,
}

/// [`opening_crossing`], with a crossing certified on the open face's surface that the face
/// itself does not hold: the face ends before it, at an edge with another face. `None` where
/// the crossing is not certified: the wall's offset has no straight lines across the edge,
/// they never meet the open surface there or meet it only within the body's tolerance of the
/// edge, the surfaces are of classes not decided here, or a piece stayed undecided under the
/// caps.
///
/// # Errors
///
/// Those of the surfaces' exact classes ([`exact_class`]), of the edge use's binormal and
/// of the edge's enclosures; a cancel; [`crate::error::SolidError::NotFound`] for a
/// dangling id.
pub(in crate::offset) fn crossing(
    k: &Kernel,
    b: &mut Brep,
    open_use: EdgeuseId,
    moved: &Surface,
) -> Result<Option<Crossing>> {
    let tolerance = b.tolerance();
    let (Some(e), Some(face)) = (eu::edge(b, open_use)?, eu::face(b, open_use)?) else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let middle = interval.evaluate(0.5);
    // the open face's own side of the edge, at the edge's middle
    let binormal = eu3::evaluate_binormal(
        k,
        b,
        open_use,
        middle,
        false,
        &eu3::BinormalOptions::default(),
    )?
    .binormal;
    if !(binormal.x.is_finite() && binormal.y.is_finite() && binormal.z.is_finite()) {
        return Ok(None);
    }
    let Some(open) = face2::surface(b, face)? else {
        return Ok(None);
    };
    let (Some(open), Some(moved)) = (
        exact_class(k, open, tolerance)?,
        exact_class(k, moved, tolerance)?,
    ) else {
        return Ok(None);
    };
    let Some(cn) = edge_nurbs(b, e)? else {
        return Ok(None);
    };
    // a flat open face is met by no wall straight across the edge: its offset is parallel
    let Exact::Quadric(target) = open else {
        return Ok(None);
    };
    // the open surface's normal direction at an edge point (not unit, either way round)
    let normal = |p: Dv| quadric::gradient(&target, p);
    // which way round `n × t` points into the open face: decided once, at the middle
    let Some((pm, tm)) = point_and_tangent(&cn, Ivl::from(middle))? else {
        return Ok(None);
    };
    let Some(across) = normal(pm).map(|n| n.cross(tm)) else {
        return Ok(None);
    };
    let across =
        crate::geom::vector3d::Vec3::new(across.x.v.mid(), across.y.v.mid(), across.z.v.mid());
    let along = across.dot(binormal);
    // the binormal is across the edge in the open surface's tangent plane, as `n × t` is
    if !(along.is_finite() && along.abs() > 0.5 * across.length() * binormal.length()) {
        return Ok(None);
    }
    let sign = Di::constant(if along > 0.0 { 1.0 } else { -1.0 });
    let into = |p: Dv, t: Dv| normal(p).map(|n| n.cross(t).scale(sign));
    // the wall's offset, straight across the edge
    let trace: Line<'_> = match &moved {
        Exact::Plane(plane) => {
            let (point, raw) = (plane.point, plane.raw);
            Box::new(move |p, t| plane_trace(p, t, point, raw))
        }
        Exact::Quadric(cone @ Implicit::Cone { .. }) => Box::new(move |p, _| ruling(p, cone)),
        Exact::Quadric(_) | Exact::Net(_) | Exact::Torus(_) => return Ok(None),
    };
    let f = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
        k.check_cancelled(OP)?;
        Ok(piece(over, mid, dt, &*trace, &target, &into, tolerance))
    };
    let reach = match interval_maximum(&cn, interval, &f, tolerance, Slack::Tolerance)? {
        Some((reach, false, true)) if reach.is_finite() => reach,
        _ => return Ok(None),
    };
    Ok(Some(Crossing {
        reach,
        held: holds(b, open_use, e, face, reach, tolerance)?,
    }))
}

/// An edge where a wall of a shell runs smoothly into a face it keeps open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::offset) struct SmoothOpening {
    /// The open face's use of the edge.
    pub(in crate::offset) open_use: EdgeuseId,
    /// The edge.
    pub(in crate::offset) edge: EdgeId,
    /// The open face.
    pub(in crate::offset) open: FaceId,
    /// The wall.
    pub(in crate::offset) wall: FaceId,
}

/// The edges of `b` between a face of `open` and one outside it that is tangent to it there,
/// within `tangency` degrees: each edge once, in the order of `open`.
///
/// # Errors
///
/// Those of the tangency test; [`crate::error::SolidError::NotFound`] for a dangling id.
pub(in crate::offset) fn smooth_openings(
    k: &Kernel,
    b: &mut Brep,
    open: &[FaceId],
    tangency: f64,
) -> Result<Vec<SmoothOpening>> {
    let mut seen: BTreeSet<EdgeId> = BTreeSet::new();
    let mut found = Vec::new();
    for &face in open {
        let (primary, mate) = face2::faceuses(b, face)?;
        for faceuse in [primary, mate].into_iter().flatten() {
            for lu in eu::faceuse_loopuses(b, faceuse, false, None)? {
                for open_use in loopuse::edgeuses(b, lu, None, None)? {
                    let Some(e) = eu::edge(b, open_use)? else {
                        continue;
                    };
                    let wall = match eu::radial(b, open_use)? {
                        Some(r) if r != open_use => eu::face(b, r)?,
                        _ => None,
                    };
                    let Some(wall) = wall else {
                        continue;
                    };
                    if wall == face || open.contains(&wall) || !seen.insert(e) {
                        continue;
                    }
                    if eu2::is_tangent_sector(k, b, open_use, tangency, false, true)? {
                        found.push(SmoothOpening {
                            open_use,
                            edge: e,
                            open: face,
                            wall,
                        });
                    }
                }
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector3d::Vec3;

    fn mid(v: Dv) -> [f64; 3] {
        [v.x.v.mid(), v.y.v.mid(), v.z.v.mid()]
    }

    fn near(got: [f64; 3], want: [f64; 3]) -> bool {
        got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-12)
    }

    /// The ruling of the cylinder r 4 about z in the meridian half-plane of (5, 0, 10) is
    /// the line x = 4, y = 0: its foot (4, 0, 10) is 1 from the point, and it runs along z.
    #[test]
    fn a_cylinders_ruling_is_the_line_beside_the_point() {
        let cylinder = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 4.0,
            tan_angle: 0.0,
        };
        let line = ruling(Dv::constant(Vec3::new(5.0, 0.0, 10.0)), &cylinder).unwrap();
        assert!(near(mid(line.x0), [4.0, 0.0, 10.0]), "{:?}", mid(line.x0));
        assert!(near(mid(line.u), [0.0, 0.0, 1.0]), "{:?}", mid(line.u));
        assert!(line.foot2.v.lo <= 1.0 && 1.0 <= line.foot2.v.hi);
        // it meets the sphere r 5 about (0, 0, 10) at z = 7 and z = 13: tau = -3, 3
        let sphere = Implicit::Sphere {
            centre: Vec3::new(0.0, 0.0, 10.0),
            radius: 5.0,
        };
        let q = along_line(&sphere, &line).unwrap();
        let Plan::Roots {
            positive,
            roots: which,
        } = plan_of(&line, &q, &sphere, 1e-6)
        else {
            panic!("the ruling crosses the sphere");
        };
        let mut taus: Vec<f64> = roots(&q, positive)
            .into_iter()
            .flatten()
            .map(|t| t.v.mid())
            .collect();
        taus.sort_by(f64::total_cmp);
        assert_eq!(which.len(), 2);
        assert!(
            matches!(taus.as_slice(), [a, b] if (a + 3.0).abs() < 1e-12 && (b - 3.0).abs() < 1e-12),
            "{taus:?}"
        );
    }

    /// Two boxes 3 apart along x and 4 along z are 5 apart; boxes that overlap are 0 apart.
    #[test]
    fn the_gap_between_boxes_is_their_nearest_distance() {
        let a = ([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        let b = ([4.0, 0.5, 5.0], [6.0, 2.0, 7.0]);
        assert!((box_gap(&a, &b) - 5.0).abs() < 1e-15 && (box_gap(&b, &a) - 5.0).abs() < 1e-15);
        let c = ([0.5, 0.5, 0.5], [3.0, 3.0, 3.0]);
        assert!(box_gap(&a, &c).abs() < 1e-15);
    }

    /// A cone's ruling: the cone r 2 at z = 0 widening by 1 per unit of z, about z. Beside
    /// the point (3, 0, 0) its ruling runs through (2, 0, 0) along (1, 0, 1) / sqrt 2; the
    /// point's foot on it is (2.5, 0, 0.5), sqrt 0.5 away. No ruling on the axis, where the
    /// meridian is not defined, nor for a sphere.
    #[test]
    fn a_cones_ruling_runs_along_its_slope() {
        let cone = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 2.0,
            tan_angle: 1.0,
        };
        let line = ruling(Dv::constant(Vec3::new(3.0, 0.0, 0.0)), &cone).unwrap();
        assert!(near(mid(line.x0), [2.5, 0.0, 0.5]), "{:?}", mid(line.x0));
        let s = 0.5_f64.sqrt();
        assert!(near(mid(line.u), [s, 0.0, s]), "{:?}", mid(line.u));
        assert!((line.foot2.v.mid() - 0.5).abs() < 1e-12);
        assert!(ruling(Dv::constant(Vec3::new(0.0, 0.0, 1.0)), &cone).is_none());
        let sphere = Implicit::Sphere {
            centre: Vec3::new(0.0, 0.0, 0.0),
            radius: 1.0,
        };
        assert!(ruling(Dv::constant(Vec3::new(3.0, 0.0, 0.0)), &sphere).is_none());
    }
}
