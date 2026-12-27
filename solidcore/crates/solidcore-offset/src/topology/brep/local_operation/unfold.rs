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
use crate::query::face::p2::{point_classify, PointClassifyOptions};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::{p1 as face1, p2 as face2, p4 as face4};
use crate::topology::loopuse;
use crate::topology::{Brep, FaceId};

/// How many times the spans are halved at most, for free control points nearer the face.
const HALVINGS: usize = 2;
/// How many times a trim curve's piece is halved at most to tell the spans it enters.
const TRIM_HALVINGS: usize = 14;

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
            let this = loopuse::notify_ref(EntityRef::Face(f));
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
    Ok((!passes(k, s)?).then(|| net.clone()))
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
            for direction in [SurfParamType::U, SurfParamType::V] {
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
                net.insert_knots(direction, &middles)?;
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
    let mut points: Vec<Option<(Vec3, f64)>> = Vec::with_capacity(flat.len());
    for (at, c) in flat.iter().enumerate() {
        #[allow(clippy::float_cmp)] // the mark of a point without weight
        let bare = c.w == NOW;
        let w = if bare { 1.0 } else { c.w };
        let free = spans.free((at / nv, at % nv), (p, q));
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
    let rows: Vec<Vec<CPoint>> = points
        .chunks(nv)
        .zip(flat.chunks(nv))
        .enumerate()
        .map(|(i, (row, was))| {
            row.iter()
                .zip(was)
                .enumerate()
                .map(|(j, (&(x, w), &old))| {
                    if !spans.free((i, j), (p, q)) {
                        return old;
                    }
                    #[allow(clippy::float_cmp)] // the mark of a point without weight
                    let by = if w == NOW { 1.0 } else { w };
                    CPoint {
                        x: x.x * by,
                        y: x.y * by,
                        z: x.z * by,
                        w,
                    }
                })
                .collect()
        })
        .collect();
    let [us, vs] = &spans.knots;
    BSplineSurface::from_data(
        nu - 1,
        nv - 1,
        p,
        q,
        us.len() - 1,
        vs.len() - 1,
        &rows,
        us,
        vs,
    )
    .map(Some)
}
