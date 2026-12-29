//! The part of a face's B-spline surface the face does not use, unfolded (not upstream).
//!
//! A wall that is moved towards the side it bends to folds where it bends tighter than it moved.
//! Where such a strip is cut away, as beside an edge at which two walls overlap once moved, the
//! face itself is sound, but its surface still runs on past the face's edge to the corners of its
//! parameter box, folded there, and the check refuses the surface (`SmBSplineSurface` test #5).
//!
//! A control point shapes the surface only over its own `degree + 1` knot spans each way. One
//! whose spans the face nowhere enters is free: moving it changes no point of the face. The free
//! ones are laid out again on the straight continuation of the control points beside them that the
//! face does hold, as an extended surface is ruled on past its side.

use std::collections::BTreeSet;

use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3};
use crate::nurbs::b_spline_surface::p1::{BSplineSurface, SurfParamType};
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::srf_basic::Direction;
use crate::nurbs::srf_tool::p1::insert_knots;
use crate::query::face::p2::{point_classify, PointClassifyOptions};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::{p1 as face1, p2 as face2, p4 as face4};
use crate::topology::{Brep, FaceId};

/// How many times the spans are halved at most, for free control points nearer the face.
const HALVINGS: usize = 2;
/// How many times a trim curve's piece is halved at most to tell the spans it enters.
const TRIM_HALVINGS: usize = 14;
/// How many spans are looked at between two polls of the cancel token.
const SPANS_A_POLL: usize = 64;

const OP: &str = "topology::brep::local_operation::unfold::unfold_unused";

/// Unfolds what is unused of each face's surface that fails its check, and leaves every other
/// face, and one it does not cure, as it is. Returns how many faces it cured. No point of any
/// face moves.
///
/// # Errors
///
/// Those of the surfaces' checks, the trims' boxes and the classification.
pub(super) fn unfold_unused(k: &Kernel, b: &mut Brep) -> Result<usize> {
    let mut cured = 0;
    for f in bp1::faces(b, None)? {
        let Some(net) = failing_net(k, b, f)? else {
            continue;
        };
        if let Some(made) = unfolded(k, b, f, net)? {
            let this = b.owner_identity(EntityRef::Face(f));
            face1::set_surface_continued(k, b, f, this, made)?;
            cured += 1;
        }
    }
    Ok(cured)
}

/// The net of `f`'s surface where it is a bare B-spline surface that fails its own check.
fn failing_net(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<BSplineSurface>> {
    let Some(s) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::BSpline(net) = s.kind() else {
        return Ok(None);
    };
    Ok((!passes(k, s)?).then(|| net.clone_exact()))
}

fn passes(k: &Kernel, s: &Surface) -> Result<bool> {
    s.assert_valid(k, None, 2, crate::geom::assert_array::ObjectKey(1))
}

/// `net` with its free control points laid out again so that it passes its check, its spans halved
/// as often as that takes; `None` where nothing is free or it still fails.
fn unfolded(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    mut net: BSplineSurface,
) -> Result<Option<Surface>> {
    for halving in 0..=HALVINGS {
        if halving > 0 {
            for (direction, along) in [
                (SurfParamType::U, Direction::U),
                (SurfParamType::V, Direction::V),
            ] {
                let (knots, _) = net.knots(direction, None)?;
                let middles: Vec<f64> = knots
                    .windows(2)
                    .filter_map(|w| match *w {
                        [lo, hi] => {
                            let mid = lo + 0.5 * (hi - lo);
                            (lo < mid && mid < hi).then_some(mid)
                        }
                        _ => None,
                    })
                    .collect();
                // (every knot stays where it is: a net made anew takes close ones together)
                let Some(nurb) = net.gw_nurb() else {
                    return Ok(None);
                };
                net = BSplineSurface::keeping_knots(&insert_knots(nurb, &middles, along)?);
            }
        }
        let Some(spans) = Spans::of(k, b, f, &net)? else {
            return Ok(None);
        };
        for u_first in [true, false] {
            if let Some(made) = laid_out(&net, &spans, u_first)? {
                let made = Surface::from(made);
                if passes(k, &made)? {
                    return Ok(Some(made));
                }
            }
        }
    }
    Ok(None)
}

/// The knots of a net, each written as often as it is repeated, and which of its knot spans the
/// face enters.
struct Spans {
    knots: [Vec<f64>; 2],
    unique: [Vec<f64>; 2],
    /// By the span in u, then in v, of the unique knots.
    entered: BTreeSet<(usize, usize)>,
}

impl Spans {
    /// The spans of `net` that `f` enters: those a trim curve of it may run through, each curve
    /// boxed piece by piece, and those of the pieces the trims part the rest into that a point of
    /// it lies in. `None` where a trim has no certified box.
    fn of(k: &Kernel, b: &mut Brep, f: FaceId, net: &BSplineSurface) -> Result<Option<Self>> {
        let mut knots = [Vec::new(), Vec::new()];
        let mut unique = [Vec::new(), Vec::new()];
        for ((all, one), direction) in knots
            .iter_mut()
            .zip(&mut unique)
            .zip([SurfParamType::U, SurfParamType::V])
        {
            let (values, times) = net.knots(direction, None)?;
            for (&x, &n) in values.iter().zip(&times) {
                all.extend(std::iter::repeat_n(x, n));
            }
            *one = values;
        }
        let mut entered = BTreeSet::new();
        for lu in face4::upward_loopuses(b, f, false, None)? {
            for edgeuse in eu::loopuse_edgeuses(b, lu)? {
                let Some(trim) = eu::uv_trim_curve(b, edgeuse)?.0 else {
                    return Ok(None);
                };
                let all = trim.natural_interval();
                if !enter(k, trim, &all, &unique, TRIM_HALVINGS, &mut entered)? {
                    return Ok(None);
                }
            }
        }
        // what the trims leave falls into pieces wholly on the face or wholly off it
        let [us, vs] = &unique;
        let (nu, nv) = (us.len().saturating_sub(1), vs.len().saturating_sub(1));
        let mut seen = entered.clone();
        for start in (0..nu).flat_map(|i| (0..nv).map(move |j| (i, j))) {
            if !seen.insert(start) {
                continue;
            }
            let mut piece = vec![start];
            let mut at = 0;
            while let Some(&(i, j)) = piece.get(at) {
                // (a poll is a unit of an operation's work, a span far less)
                if at % SPANS_A_POLL == 0 {
                    k.check_cancelled(OP)?;
                }
                at += 1;
                for next in [
                    (i.wrapping_sub(1), j),
                    (i + 1, j),
                    (i, j.wrapping_sub(1)),
                    (i, j + 1),
                ] {
                    if next.0 < nu && next.1 < nv && seen.insert(next) {
                        piece.push(next);
                    }
                }
            }
            let middle = |list: &[f64], i: usize| {
                let (lo, hi) = (list.get(i).copied(), list.get(i + 1).copied());
                lo.zip(hi).map(|(lo, hi)| lo + 0.5 * (hi - lo))
            };
            let Some((u, v)) = middle(us, start.0).zip(middle(vs, start.1)) else {
                return Ok(None);
            };
            let mut pc = PointClassification::new(0.0);
            let options = PointClassifyOptions::default();
            point_classify(k, b, f, Point2::new(u, v), &mut pc, options)?;
            if pc.point_class() != PointClassType::Unknown {
                entered.extend(piece);
            }
        }
        Ok(Some(Self {
            knots,
            unique,
            entered,
        }))
    }

    /// Whether the control point `(i, j)` shapes no point of the face, for a net of degrees `p`
    /// and `q`.
    fn free(&self, (i, j): (usize, usize), (p, q): (usize, usize)) -> bool {
        let [us, vs] = &self.knots;
        let [uu, uv] = &self.unique;
        // the unique spans between the control point's first and last knot
        let within = |all: &[f64], one: &[f64], i: usize, degree: usize| {
            let (lo, hi) = (all.get(i).copied()?, all.get(i + degree + 1).copied()?);
            let from = one.iter().position(|&x| x >= lo)?;
            let to = one.iter().position(|&x| x >= hi)?;
            Some(from..to)
        };
        let Some((a, b)) = within(us, uu, i, p).zip(within(vs, uv, j, q)) else {
            return false;
        };
        !a.into_iter()
            .any(|i| b.clone().any(|j| self.entered.contains(&(i, j))))
    }
}

/// Marks the spans that `trim` may enter over `piece`; `false` where a box is not certified.
fn enter(
    k: &Kernel,
    trim: &Curve,
    piece: &Extent1d,
    unique: &[Vec<f64>; 2],
    halvings: usize,
    entered: &mut BTreeSet<(usize, usize)>,
) -> Result<bool> {
    k.check_cancelled(OP)?;
    let Some(bx) = trim.certified_bounding_box(k, piece)? else {
        return Ok(false);
    };
    let bx = Extent2d::from_extent3d(&bx);
    let [us, vs] = unique;
    // every span the box meets, its sides taken in, and one outside the knots to the last
    let met = |list: &[f64], lo: f64, hi: f64| {
        let last = list.len().saturating_sub(2);
        let from = list.iter().skip(1).filter(|&&x| x < lo).count().min(last);
        let to = list.iter().skip(1).filter(|&&x| x <= hi).count().min(last);
        (from, to)
    };
    let (a, b) = (
        met(us, bx.min().x, bx.max().x),
        met(vs, bx.min().y, bx.max().y),
    );
    if halvings > 0 && (a.1 > a.0 + 1 || b.1 > b.0 + 1) {
        let mid = piece.evaluate(0.5);
        return Ok([(piece.min(), mid), (mid, piece.max())]
            .into_iter()
            .map(|(lo, hi)| {
                let half = Extent1d::from_min_max(lo, hi);
                enter(k, trim, &half, unique, halvings - 1, entered)
            })
            .collect::<Result<Vec<bool>>>()?
            .into_iter()
            .all(|x| x));
    }
    entered.extend((a.0..=a.1).flat_map(|i| (b.0..=b.1).map(move |j| (i, j))));
    Ok(true)
}

/// `net` with its free control points on the straight continuation, line by line, of the last two
/// before them that are not, the lines along u first or those along v; `None` where none is free
/// or one is not reached.
fn laid_out(net: &BSplineSurface, spans: &Spans, u_first: bool) -> Result<Option<BSplineSurface>> {
    let (p, q) = (net.degree(SurfParamType::U), net.degree(SurfParamType::V));
    let (nu, nv, flat) = net.control_points()?;
    let mut points: Vec<Option<(Vec3, f64)>> = Vec::new();
    for (at, c) in flat.iter().enumerate() {
        #[allow(clippy::float_cmp)] // the mark of a point without weight
        let bare = c.w == NOW;
        let w = if bare { 1.0 } else { c.w };
        let (Some(i), Some(j)) = (at.checked_div(nv), at.checked_rem(nv)) else {
            return Ok(None);
        };
        let free = spans.free((i, j), (p, q));
        points.push((!free).then(|| (Vec3::new(c.x / w, c.y / w, c.z / w), c.w)));
    }
    if points.iter().all(Option::is_some) {
        return Ok(None);
    }
    let abscissae = |direction, n: usize| -> Result<Vec<f64>> {
        (0..n)
            .map(|i| net.greville_abscissa(direction, i))
            .collect()
    };
    let (along_u, along_v) = (
        abscissae(SurfParamType::U, nu)?,
        abscissae(SurfParamType::V, nv)?,
    );
    for u_lines in [u_first, !u_first] {
        let (lines, count, at) = if u_lines {
            (nv, nu, &along_u)
        } else {
            (nu, nv, &along_v)
        };
        let index = |line: usize, i: usize| {
            if u_lines {
                i * nv + line
            } else {
                line * nv + i
            }
        };
        for line in 0..lines {
            for up in [true, false] {
                let order = |i: usize| if up { i } else { count - 1 - i };
                let held = |points: &[Option<(Vec3, f64)>], i: usize| {
                    points.get(index(line, order(i))).copied().flatten()
                };
                // the last point held, and the free run from it to the line's end
                let Some(last) = (0..count).rev().find(|&i| held(&points, i).is_some()) else {
                    continue;
                };
                if last == 0 || last + 1 == count {
                    continue;
                }
                let (Some((a, _)), Some((b, w)), Some(&ta), Some(&tb)) = (
                    held(&points, last - 1),
                    held(&points, last),
                    at.get(order(last - 1)),
                    at.get(order(last)),
                ) else {
                    continue;
                };
                #[allow(clippy::float_cmp)] // two control points of one place
                if ta == tb {
                    continue;
                }
                for i in last + 1..count {
                    let (Some(&t), Some(point)) =
                        (at.get(order(i)), points.get_mut(index(line, order(i))))
                    else {
                        continue;
                    };
                    *point = Some((b + (b - a) * ((t - tb) / (tb - ta)), w));
                }
            }
        }
    }
    let Some(points) = points.into_iter().collect::<Option<Vec<_>>>() else {
        return Ok(None);
    };
    // (on the knots as they are: the points held shape the face over exactly those)
    let Some(nurb) = net.gw_nurb() else {
        return Ok(None);
    };
    let mut nurb = nurb.clone();
    for (at, (x, w)) in points.into_iter().enumerate() {
        let (Some(i), Some(j)) = (at.checked_div(nv), at.checked_rem(nv)) else {
            return Ok(None);
        };
        if !spans.free((i, j), (p, q)) {
            continue;
        }
        #[allow(clippy::float_cmp)] // the mark of a point without weight
        let by = if w == NOW { 1.0 } else { w };
        *nurb.cpt_mut(i, j)? = CPoint {
            x: x.x * by,
            y: x.y * by,
            z: x.z * by,
            w,
        };
    }
    Ok(Some(BSplineSurface::keeping_knots(&nurb)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::srf_basic::Surface as Nurb;
    use crate::primitive::api_primitives::create_box;
    use crate::topology::face::p3 as face3;

    /// The search for the spans a trim enters stops at a cancel.
    #[test]
    fn a_cancel_stops_the_search_for_the_spans_a_trim_enters() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, crate::math::Point3::ZERO, 4.0, 3.0, 2.0).unwrap();
        let f = bp1::faces(&b, None).unwrap()[0];
        face3::create_uv_trim_curves(&k, &mut b, f, false, None).unwrap();
        let lu = face4::upward_loopuses(&b, f, false, None).unwrap()[0];
        let edgeuse = eu::loopuse_edgeuses(&b, lu).unwrap()[0];
        let trim = eu::uv_trim_curve(&b, edgeuse).unwrap().0.unwrap();
        let spans = [vec![-100.0, 100.0], vec![-100.0, 100.0]];
        let marked = |k: &Kernel| {
            let mut entered = BTreeSet::new();
            let all = trim.natural_interval();
            enter(k, trim, &all, &spans, TRIM_HALVINGS, &mut entered).map(|_| entered)
        };
        assert_eq!(marked(&k).unwrap(), BTreeSet::from([(0, 0)]));
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        let stopped = marked(&k);
        assert!(matches!(
            stopped,
            Err(crate::error::SolidError::Cancelled { .. })
        ));
    }

    /// The top of a box on a net that is the top's plane over the face and doubles back past it is
    /// laid out flat there. What the face uses stays bit for bit, two knots nearer each other than
    /// a net made anew leaves them included, and the new surface is the face's own by the name
    /// the body gives it, also where that is not the one the Euler operators use.
    #[test]
    fn a_net_folded_past_its_face_is_unfolded_and_the_face_is_as_it_was() {
        for arena in [false, true] {
            let mut k = Kernel::default();
            let mut b = create_box(&mut k, crate::math::Point3::ZERO, 4.0, 3.0, 2.0).unwrap();
            if arena {
                b.use_arena_naming().unwrap();
            }
            let top = |b: &Brep, f: FaceId| {
                let uv = b.face(f).unwrap().uv_domain.evaluate(0.5, 0.5);
                let s = face2::surface(b, f).unwrap().unwrap();
                s.evaluate_point(&Kernel::default(), uv).unwrap().z
            };
            let faces = bp1::faces(&b, None).unwrap();
            let f = faces
                .into_iter()
                .find(|&f| (top(&b, f) - 2.0).abs() < 1e-9)
                .unwrap();
            face3::create_uv_trim_curves(&k, &mut b, f, false, None).unwrap();
            let plane = face2::surface(&b, f).unwrap().unwrap().clone();
            let on = b.face(f).unwrap().uv_domain;
            let (u0, w) = (on.u_min(), on.u_max() - on.u_min());
            let close = u0 + 0.5 * w;
            let u = [
                u0,
                u0,
                u0,
                close,
                close + 5e-9,
                u0 + 1.3 * w,
                u0 + 1.6 * w,
                u0 + 2.0 * w,
                u0 + 2.0 * w,
                u0 + 2.0 * w,
            ];
            let v = [on.v_min(), on.v_min(), on.v_max(), on.v_max()];
            let net: Vec<Vec<CPoint>> = (0..7)
                .map(|i| {
                    // (at its Greville abscissa a point is the plane's; the last lies far back)
                    let at = if i == 6 {
                        u0
                    } else {
                        0.5 * (u[i + 1] + u[i + 2])
                    };
                    [on.v_min(), on.v_max()]
                        .map(|v| {
                            let p = plane.evaluate_point(&k, Point2::new(at, v)).unwrap();
                            CPoint::new(p.x, p.y, p.z, NOW)
                        })
                        .to_vec()
                })
                .collect();
            let nurb = Nurb::new(net, 2, 1, u.to_vec(), v.to_vec()).unwrap();
            let folded = Surface::from(BSplineSurface::keeping_knots(&nurb));
            assert!(!passes(&k, &folded).unwrap(), "the net doubles back");
            let this = b.owner_identity(EntityRef::Face(f));
            face1::set_surface_continued(&k, &mut b, f, this, folded).unwrap();

            assert_eq!(unfold_unused(&k, &mut b).unwrap(), 1);
            assert_eq!(b.owner_identity(EntityRef::Face(f)), this);
            assert_eq!(b.geometry_owner_key(EntityRef::Face(f)), Some(this));
            let made = face2::surface(&b, f).unwrap().unwrap();
            assert_eq!(made.owner(), Some(this));
            assert!(passes(&k, made).unwrap());
            let SurfaceKind::BSpline(made) = made.kind() else {
                panic!("a net");
            };
            let made = made.gw_nurb().unwrap();
            // (no span had to be halved)
            assert_eq!(made.u_knots(), u);
            for i in 0..5 {
                for j in 0..2 {
                    assert_eq!(made.cpt(i, j).unwrap(), nurb.cpt(i, j).unwrap(), "{i}, {j}");
                }
            }
        }
    }
}
